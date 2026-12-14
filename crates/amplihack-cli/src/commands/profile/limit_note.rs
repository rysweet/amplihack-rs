//! Issue #3392: `amplihack profile note-limit <login>`, a hidden command the
//! `limit-resume` hook starts when an interactive session on `~/.claude`
//! stops at a usage limit on the rotator's live login.
//!
//! The stop text comes on standard input. It is read up to
//! [`MAX_TEXT_BYTES`], matched by [`limit_patterns::limit_message`] and
//! dropped: it is never printed, logged or stored. A recognised limit is
//! handed to [`note_limit_block`], the writer recipe and agent steps use,
//! under [`ledger_root`], so every rule of that writer holds: no ledger
//! writes nothing, a stop that states no reset writes no block, a busy
//! rotator is handed the block, and a standing block is not extended. The
//! rotator's watch wakes on the new block (issue #2909) and moves at once.
//!
//! The hook starts this command and does not wait for it, so the command
//! records its own outcome. With no rotate ledger it writes nothing to any
//! rotate log (issue #3663) and says so on stderr only. Otherwise a stop
//! text with no limit message, an input it cannot read and a login that is
//! not a profile name each give one fixed line in the rotate log, beside
//! the rotator's own lines; a recognised limit gives the writer's own
//! lines. The exit status says which case it met
//! ([`amplihack_utils::rotator_status::note_limit`]).
//!
//! [`note_limit_block`]: super::rotate::step_block::note_limit_block
//! [`ledger_root`]: super::rotate::step_block::ledger_root

use super::auto_switch::fsx::exists;
use super::name::ProfileName;
use super::rotate::ledger::RotateState;
use super::rotate::step_block::{ledger_root, note_limit_block, report};
use crate::commands::recipe::run::limit_patterns;
use amplihack_utils::rotator_status::note_limit::{NOTE_LIMIT_NO_LEDGER, NOTE_LIMIT_UNRECOGNISED};
use std::io::Read;
use std::path::Path;

/// The most stop text read from standard input.
pub(super) const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// The rotate log line for a stop text with no usage-limit message.
const UNRECOGNISED_LINE: &str =
    "note-limit: no usage-limit message in the stop text; nothing recorded";
/// The rotate log line for a login that is not a profile name.
const BAD_LOGIN_LINE: &str = "note-limit: the login given is not a profile name; nothing recorded";
/// The rotate log line for a stop text that could not be read.
const UNREAD_LINE: &str = "note-limit: the stop text could not be read; nothing recorded";

/// The command: records the limit stop on standard input `stdin` for
/// `login` under `root`. Returns the exit status: `0` when the limit was
/// handed to the writer, [`NOTE_LIMIT_UNRECOGNISED`] or
/// [`NOTE_LIMIT_NO_LEDGER`]. A bad login or unreadable input is an error
/// after its line is logged.
pub(super) fn run(root: &Path, login: &str, stdin: impl Read) -> anyhow::Result<i32> {
    let root = ledger_root(root);
    let rs = RotateState::new(&root);
    if !exists(&rs.ledger) {
        eprintln!(
            "amplihack: note-limit: no rotate ledger under the profile root; nothing recorded"
        );
        return Ok(NOTE_LIMIT_NO_LEDGER);
    }
    let now = super::auto_switch::fsx::now();
    let login = ProfileName::parse(login).inspect_err(|_| report(&rs, now, BAD_LOGIN_LINE))?;
    let mut stop = Vec::new();
    stdin
        .take(MAX_TEXT_BYTES)
        .read_to_end(&mut stop)
        .inspect_err(|_| report(&rs, now, UNREAD_LINE))?;
    let Some(message) = limit_patterns::limit_message(&stop, b"", now) else {
        report(&rs, now, UNRECOGNISED_LINE);
        return Ok(NOTE_LIMIT_UNRECOGNISED);
    };
    note_limit_block(&root, &login, now, message.reset, message.kind);
    Ok(0)
}
