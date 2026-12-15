//! Issue #3392: `amplihack profile note-limit <login>`, a hidden command the
//! `limit-resume` hook starts when an interactive session on `~/.claude`
//! stops at a usage limit on the rotator's live login.
//!
//! The stop text comes on standard input: the session's last message, or
//! the error details when it has none. It is read up to [`MAX_TEXT_BYTES`]
//! and dropped: it is never printed, logged or stored. Only its last
//! non-empty line is judged, as the step reader judges a model's output
//! ([`limit_patterns::positioned`]), because a line earlier in a message
//! may be the model quoting a limit. A recognised limit is recorded under
//! [`ledger_root`] by the writers recipe and agent steps use, by the same
//! rules: a limit on one model ([`limit_patterns::limit_model`]) writes no
//! block and is recorded for the login and that model ([`note_model_limit`],
//! or [`note_credit_model_limit`] on a credit login), as the step path does
//! (issue #3537); any other limit goes to [`note_limit_block`], where no
//! ledger writes nothing, a stop that states no reset writes no block, a
//! busy rotator is handed the block, and a standing block is not extended.
//! The rotator's watch wakes on the new block (issue #2909) and moves at
//! once.
//!
//! The hook starts this command and does not wait for it, so the command
//! records its own outcome. With no rotate ledger it writes nothing to any
//! rotate log (issue #3663) and says so on stderr only. Otherwise the
//! outcome is logged in the rotate log, beside the rotator's own lines: a
//! stop text with no limit message, an input it cannot read and a login
//! that is not a profile name each give one fixed line, and a recognised
//! limit gives the line its writer gives, including those the step path
//! gives on stderr only ([`every_outcome_logged`]). The model writer gives
//! no line in two cases, as on the step path: a record that already stands
//! for the login and model is kept as it is, and a ledger removed between
//! the first check and the write records nothing. The exit status says
//! which case it met ([`amplihack_utils::rotator_status::note_limit`]).
//!
//! [`note_limit_block`]: super::rotate::step_block::note_limit_block
//! [`note_model_limit`]: super::rotate::step_block::note_model_limit
//! [`note_credit_model_limit`]: super::rotate::step_block::note_credit_model_limit
//! [`every_outcome_logged`]: super::rotate::step_block::every_outcome_logged
//! [`ledger_root`]: super::rotate::step_block::ledger_root

use super::auto_switch::fsx::exists;
use super::name::ProfileName;
use super::rotate::ledger::RotateState;
use super::rotate::step_block::{self as sb, ledger_root, note_limit_block, report};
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
    // The model-output position: the last non-empty line only.
    let Some(message) = limit_patterns::limit_message(b"", &stop, now) else {
        report(&rs, now, UNRECOGNISED_LINE);
        return Ok(NOTE_LIMIT_UNRECOGNISED);
    };
    let (at, until) = (now, message.reset);
    sb::every_outcome_logged(|| match limit_patterns::limit_model(b"", &stop) {
        Some(model) if sb::started_on_credit_login(&root, &login) => {
            sb::note_credit_model_limit(&root, &login, at, until, model);
        }
        Some(model) => sb::note_model_limit(&root, &login, at, until, model),
        None => note_limit_block(&root, &login, at, until, message.kind),
    });
    Ok(0)
}
