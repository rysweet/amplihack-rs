//! Issue #3627: the end of a credit login's spend-limit wait that an
//! accepted call makes.
//!
//! A step whose attempt started on a credit login and met a spend limit
//! waits for the login to change (`plan::credit_login_wait`). Its limit
//! writes a block on that login, and the rotator lifts the block when a
//! later call on the login is accepted (`rotate::spend_blocks::
//! call_check`). When the rotator cannot move off the login, as on a host
//! whose only logins are credit logins, the login never changes, so without
//! this the step would go on waiting although its login answers calls
//! again. A step under an inherited profile has no login change to wait
//! for at all, because the rotator swaps no folder but `$HOME/.claude`, so
//! for such a step this is the one end of the wait, and the step takes the
//! wait only while the block stands ([`stands`]).
//!
//! So the wait also reads the rotate ledger's block on that login after
//! each write to the ledger ([`CreditBlock::lifted`]). The first standing
//! block it reads is its baseline. The wait ends when a later reading shows
//! that block ended before its own `until`: an accepted call lifted it, or
//! a person ran `amplihack profile overflow clear`. It does not end when the
//! block reaches its `until`, which is the date the limit message stated,
//! because no step waits for that date (the owner's rule on #3627). A newer
//! standing block on the login, written by a later spend limit, becomes the
//! baseline. Nothing here ends a wait that never read a standing block, and
//! a ledger that is missing or cannot be read is no reading, so the check
//! fails closed: a missed lift costs the step the wait it was making
//! anyway.
//!
//! Every time here is the real clock, which the ledger is written in; the
//! wait's own clock may be a test's.

use crate::commands::profile::fsx;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateState};
use amplihack_utils::rotator_status::swap_record::rotate_dir;
use std::path::{Path, PathBuf};

/// The rotate ledger's file name, in the rotate directory.
const LEDGER_FILE: &str = "ledger.json";

/// Whether the rotate ledger under `root` holds a block on `login` that
/// stands now, which a wait for its lift reads as its baseline. A ledger
/// that is missing or cannot be read holds none.
pub(super) fn stands(root: &Path, login: &ProfileName) -> bool {
    let Ok(Some(l)) = RotateState::new(root).load_ledger() else {
        return false;
    };
    let now = fsx::now();
    l.overflow_blocked
        .get(login.as_str())
        .is_some_and(|b| now < b.until)
}

/// The standing block a wait read as its baseline: when it was written, and
/// when it was due to end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    at: i64,
    until: i64,
}

/// The block on the credit login a wait is for, as the wait has read it.
pub(super) struct CreditBlock {
    root: PathBuf,
    login: ProfileName,
    seen: Option<Seen>,
}

impl CreditBlock {
    /// The block on `login` in the rotate ledger under `root`, not yet read.
    pub(super) fn new(root: PathBuf, login: ProfileName) -> Self {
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

    /// Reads the rotate ledger now, and whether the block on the login has
    /// ended before its own `until` since the wait first read it standing.
    pub(super) fn lifted(&mut self) -> bool {
        let Ok(Some(l)) = RotateState::new(&self.root).load_ledger() else {
            return false;
        };
        self.read(l.overflow_blocked.get(self.login.as_str()), fsx::now())
    }

    /// One reading of the login's block, `block`, taken at `now`.
    fn read(&mut self, block: Option<&OverflowBlock>, now: i64) -> bool {
        let standing = block.filter(|b| now < b.until).map(|b| Seen {
            at: b.at,
            until: b.until,
        });
        match (standing, self.seen) {
            // The baseline, or a newer block that replaced it.
            (Some(s), _) => {
                self.seen = Some(s);
                false
            }
            // The block ended. Before its `until` it was lifted; at or after
            // it, it ran out, and that ends no wait.
            (None, Some(seen)) => now < seen.until,
            (None, None) => false,
        }
    }
}

#[cfg(test)]
#[path = "tests_credit_block.rs"]
mod tests_credit_block;
