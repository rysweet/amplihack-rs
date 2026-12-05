//! Issue #3627: the end of a credit login's spend-limit wait that the block
//! on that login makes.
//!
//! A step whose attempt started on a credit login and met a spend limit
//! that writes a block on that login waits for the login to change
//! (`plan::credit_login_wait`). The block is the reason it may: a spend
//! limit that writes none (one naming a model, a stated reset already
//! reached or more than 62 days away) never takes this wait, so no wait
//! here can depend on a block that is never written. Whether the limit
//! writes one is read from the message by the rules the write applies
//! (`rotate::step_block::writes_block`). The rotator calls the login on each
//! cycle while the block stands and lifts the block when a call is accepted
//! (`rotate::spend_blocks::call_check`). When the rotator cannot move off
//! the login, as on a host whose only logins are credit logins, the login
//! never changes, so without this the step would go on waiting although its
//! login answers calls again. A step under an inherited profile has no login
//! change to wait for at all, because the rotator swaps no folder but
//! `$HOME/.claude`, so for such a step the block is the one end of the wait.
//!
//! Every end here is read from the state the rotator acts on, never from a
//! record the step has just written. A step under an inherited profile
//! takes the wait only while a rotator will make the calls that lift a block
//! ([`rotator_lifts`]): one is running for the profile root, the settings
//! file does not leave it idle, and its rotate ledger exists. Without one,
//! the step takes the wait a plan login takes.
//!
//! The wait reads the rotate ledger's block on the login after each write
//! to the ledger ([`CreditBlock::ended`]), together with a block the step
//! handed to a busy rotator that the rotator has not yet applied
//! (`rotate::step_block::handoff::waiting_for`). The first standing block it
//! reads is its baseline, so a hand-off that a cycle applies and lifts
//! before the wait next reads still ends the wait. The wait ends when a
//! later reading shows the baseline no longer stands, by the rule every
//! block reader uses (`now < until`):
//!
//! - before its own `until`, it was lifted ([`BlockEnd::Lifted`]): an
//!   accepted call lifted it, or a person ran `amplihack profile overflow
//!   clear`;
//! - at or after its own `until`, it ended by the rotator's own rule
//!   ([`BlockEnd::Ended`]). The rotator calls a login only while its block
//!   stands, so it makes no more calls for this one, and the wait does not
//!   outlive it. The rotator's next save removes the block and wakes the
//!   wait; nothing here sets a timer.
//!
//! A newer standing block on the login, written by a later limit, becomes
//! the baseline. A hand-off the rotator drops rather than applies, as when
//! the ledger already holds as many blocks as it may, also stops standing,
//! and the retry meets the limit again if it still holds. Nothing here ends
//! a wait that never read a standing block, and a ledger that is missing or
//! cannot be read is no reading. A limit whose message writes no block never
//! starts such a wait (above); what is left is a write the ledger itself
//! refuses (it cannot be read or saved, or already holds its 256 blocks),
//! which `rotate::step_block` reports on stderr and in the rotate log.
//!
//! Every time here is the real clock, which the ledger is written in; the
//! wait's own clock may be a test's.

use super::wait::BlockEnd;
use crate::commands::profile::auto_switch::config::{self, EnvToggle, Source};
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::fsx;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::daemon::running;
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateState};
use crate::commands::profile::rotate::step_block::handoff::waiting_for;
use amplihack_utils::rotator_status::swap_record::rotate_dir;
use std::path::{Path, PathBuf};

/// The rotate ledger's file name, in the rotate directory.
const LEDGER_FILE: &str = "ledger.json";

/// Whether a rotator will make the calls that lift a block on a credit login
/// under `root`, read from the rotator's own state and not from any block:
/// a rotator is running for `root` (`rotate::daemon::running`), the
/// auto-switch settings file does not turn rotation off, which leaves a
/// running rotator idle, and the rotate ledger exists, so a step's limit
/// writes its block or hands it on. The file is read without the step's own
/// `AMPLIHACK_CLAUDE_AUTO_SWITCH`, which says whether this step moves to
/// another profile, not whether the rotator runs its cycles.
pub(crate) fn rotator_lifts(root: &Path) -> bool {
    let file = config::effective_from(EnvToggle::Unset, &config::read(root));
    let idle = !file.on && file.source != Source::Default;
    !idle && exists(&RotateState::new(root).ledger) && running(root)
}

/// The standing block a wait read as its baseline: when it was written, and
/// when it was due to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    at: i64,
    until: i64,
}

/// The block on the credit login a wait is for, as the wait has read it.
pub(crate) struct CreditBlock {
    root: PathBuf,
    login: ProfileName,
    seen: Option<Seen>,
}

impl CreditBlock {
    /// The block on `login` in the rotate ledger under `root`, not yet read.
    pub(crate) fn new(root: PathBuf, login: ProfileName) -> Self {
        Self {
            root,
            login,
            seen: None,
        }
    }

    /// The rotate ledger this block is read from, as `(directory, name)`,
    /// for the wait to watch.
    pub(super) fn ledger_file(&self) -> (PathBuf, &'static str) {
        (rotate_dir(&self.root), LEDGER_FILE)
    }

    /// Reads the rotate ledger and the waiting hand-offs now, and how the
    /// block on the login has stopped standing since the wait first read it
    /// standing, if it has. Of the ledger's block and a waiting hand-off,
    /// the standing one that ends last is the reading.
    pub(crate) fn ended(&mut self) -> Option<BlockEnd> {
        let rs = RotateState::new(&self.root);
        let Ok(Some(l)) = rs.load_ledger() else {
            return None;
        };
        let handed =
            waiting_for(&rs, &self.login).map(|(at, u)| OverflowBlock::spend_limit_until(at, u));
        let now = fsx::now();
        let block = [l.overflow_blocked.get(self.login.as_str()), handed.as_ref()]
            .into_iter()
            .flatten()
            .filter(|b| now < b.until)
            .max_by_key(|b| b.until);
        self.read(block, now)
    }

    /// One reading of the login's block, `block`, taken at `now`.
    fn read(&mut self, block: Option<&OverflowBlock>, now: i64) -> Option<BlockEnd> {
        let standing = block.filter(|b| now < b.until).map(|b| Seen {
            at: b.at,
            until: b.until,
        });
        match (standing, self.seen) {
            // The baseline, or a newer block that replaced it.
            (Some(s), _) => {
                self.seen = Some(s);
                None
            }
            // The block no longer stands: lifted before its `until`, ended
            // by the rotator's rule at or after it.
            (None, Some(seen)) if now < seen.until => Some(BlockEnd::Lifted),
            (None, Some(_)) => Some(BlockEnd::Ended),
            (None, None) => None,
        }
    }
}

#[cfg(test)]
#[path = "tests_credit_block.rs"]
mod tests_credit_block;
