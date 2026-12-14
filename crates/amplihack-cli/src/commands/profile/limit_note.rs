//! Issue #3392: `amplihack profile note-limit <login>`, a hidden command the
//! `limit-resume` hook runs when an interactive session on `~/.claude`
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
//! The hook decides a limit stop from the error code alone, and this command
//! from the text, so the two can disagree. The command says which case it
//! met by its exit status ([`amplihack_utils::rotator_status::note_limit`]):
//! `0` when the limit was handed to the writer, whose own result is in the
//! rotate log or on stderr; [`NOTE_LIMIT_UNRECOGNISED`] when the text held
//! no limit message; [`NOTE_LIMIT_NO_LEDGER`] when there is no ledger. The
//! hook logs the last two, so a hand-off that recorded nothing is visible.
//!
//! [`note_limit_block`]: super::rotate::step_block::note_limit_block
//! [`ledger_root`]: super::rotate::step_block::ledger_root

use super::auto_switch::fsx::exists;
use super::name::ProfileName;
use super::rotate::ledger::RotateState;
use super::rotate::step_block::{ledger_root, note_limit_block};
use crate::commands::recipe::run::limit_patterns;
use amplihack_utils::rotator_status::note_limit::{NOTE_LIMIT_NO_LEDGER, NOTE_LIMIT_UNRECOGNISED};
use std::io::Read;
use std::path::Path;

/// The most stop text read from standard input.
pub(super) const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// What [`note`] did with one stop text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Noted {
    /// The limit was handed to [`note_limit_block`].
    Handed,
    /// The text held no usage-limit message; nothing was written.
    Unrecognised,
    /// No rotate ledger under the root; nothing was written.
    NoLedger,
}

impl Noted {
    /// The command's exit status for this outcome.
    pub(super) fn exit_status(self) -> i32 {
        match self {
            Self::Handed => 0,
            Self::Unrecognised => NOTE_LIMIT_UNRECOGNISED,
            Self::NoLedger => NOTE_LIMIT_NO_LEDGER,
        }
    }
}

/// Records the limit stop in `stop` for `login` under `root` at `now`.
/// The writer's own result is its lines on stderr and in the rotate log.
pub(super) fn note(root: &Path, login: &ProfileName, stop: &[u8], now: i64) -> Noted {
    let Some(message) = limit_patterns::limit_message(stop, b"", now) else {
        return Noted::Unrecognised;
    };
    let root = ledger_root(root);
    // The writer's own first check, made here as well so that the hook can
    // tell this case apart: the writer says it only on stderr.
    if !exists(&RotateState::new(&root).ledger) {
        return Noted::NoLedger;
    }
    note_limit_block(&root, login, now, message.reset, message.kind);
    Noted::Handed
}

/// The command: parses `login`, reads the stop text from `stdin` and
/// records it. Returns the exit status, [`Noted::exit_status`].
pub(super) fn run(root: &Path, login: &str, stdin: impl Read) -> anyhow::Result<i32> {
    let login = ProfileName::parse(login)?;
    let mut stop = Vec::new();
    stdin.take(MAX_TEXT_BYTES).read_to_end(&mut stop)?;
    let noted = note(root, &login, &stop, super::auto_switch::fsx::now());
    match noted {
        Noted::Handed => {}
        Noted::Unrecognised => eprintln!(
            "amplihack: note-limit: no usage-limit message in the stop text; nothing recorded"
        ),
        Noted::NoLedger => eprintln!(
            "amplihack: note-limit: no rotate ledger under the profile root; nothing recorded"
        ),
    }
    Ok(noted.exit_status())
}
