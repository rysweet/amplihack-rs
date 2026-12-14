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
//! [`note_limit_block`]: super::rotate::step_block::note_limit_block
//! [`ledger_root`]: super::rotate::step_block::ledger_root

use super::name::ProfileName;
use super::rotate::step_block::{ledger_root, note_limit_block};
use crate::commands::recipe::run::limit_patterns;
use std::io::Read;
use std::path::Path;

/// The most stop text read from standard input.
pub(super) const MAX_TEXT_BYTES: u64 = 64 * 1024;

/// Records the limit stop in `stop` for `login` under `root` at `now`.
/// Returns whether the text held a limit message; the writer's own result
/// is its lines on stderr and in the rotate log.
pub(super) fn note(root: &Path, login: &ProfileName, stop: &[u8], now: i64) -> bool {
    let Some(message) = limit_patterns::limit_message(stop, b"", now) else {
        return false;
    };
    note_limit_block(&ledger_root(root), login, now, message.reset, message.kind);
    true
}

/// The command: parses `login`, reads the stop text from `stdin` and
/// records it. A text with no limit message writes nothing and exits 0.
pub(super) fn run(root: &Path, login: &str, stdin: impl Read) -> anyhow::Result<()> {
    let login = ProfileName::parse(login)?;
    let mut stop = Vec::new();
    stdin.take(MAX_TEXT_BYTES).read_to_end(&mut stop)?;
    if !note(root, &login, &stop, super::auto_switch::fsx::now()) {
        eprintln!(
            "amplihack: note-limit: no usage-limit message in the stop text; nothing recorded"
        );
    }
    Ok(())
}
