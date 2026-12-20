//! Issue #3277: which login a `$HOME/.claude` step's limit was met on, and
//! the line written when that cannot be told. Wired from `step_block.rs`,
//! which is at its 400-line budget.

use super::super::ledger::RotateState;
use super::super::log::msg;
use super::report;
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::limit_wait::fingerprint::Source;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

/// Issue #3783: whether the host login moved while the attempt ran.
#[path = "step_moved.rs"]
mod moved;
pub(crate) use moved::login_moved;

/// Issue #3277: the step cannot tell which login was in `~/.claude` when
/// the attempt started.
pub(super) const LIVE_UNKNOWN: &str = "live login unknown";

/// Issues #3277 and #3627: which login a `$HOME/.claude` step's limit was
/// met on, or [`LIVE_UNKNOWN`].
///
/// It is the login the attempt started on: `start_key`, the live login read
/// in `~/.claude` before the attempt was launched. This function does not
/// look for a swap made while the attempt ran; the caller checks that with
/// `login_moved` and hands on no event on a move (issue #3783). A missing key,
/// or a name that fails [`ProfileName::parse`], is unknown. Pure: it reads
/// no file and no clock.
pub fn refused_login(start_key: Option<&(Source, String)>) -> Result<ProfileName, &'static str> {
    let (_, name) = start_key.ok_or(LIVE_UNKNOWN)?;
    ProfileName::parse(name).map_err(|_| LIVE_UNKNOWN)
}

/// Issue #3627: whether `login`, the login a step's attempt started on
/// ([`refused_login`]), is a credit login under `root`: an entry of the
/// `overflow=` order that is not an API-key profile. It decides whether a
/// limit naming a model is recorded as a credit login's model record
/// (issue #3768). When the settings or the profile kinds cannot be read it
/// is false.
pub fn started_on_credit_login(root: &Path, login: &ProfileName) -> bool {
    let home = crate::commands::profile::usage_cmd::home_dir();
    super::credit::is_credit_login(root, home.as_deref(), login)
}

/// Issue #3277: reports a limit a `$HOME/.claude` step met when
/// [`refused_login`] could not tell which login it was met on. `began` is
/// the login the attempt was launched on, named only so the line says which
/// step it was. Nothing is handed on. As [`super::note_limit`], a host with
/// no rotate ledger writes no rotate log; issue #3755: its stderr says so.
pub fn note_unattributed(root: &Path, began: &ProfileName, at: i64, kind: LimitKind) {
    let rs = RotateState::new(root);
    let line = msg::limit_not_noted(began, super::kind_token(kind), LIVE_UNKNOWN);
    if !exists(&rs.ledger) {
        return super::no_login::stderr_line(&line);
    }
    report(&rs, at, &line);
}

/// Issue #3663: on the step's own stderr only, a limit met on a host with no
/// rotate ledger under the root the step resolved or the rotator's recorded
/// root. Nothing is handed on, and no path is named.
pub(super) fn no_ledger_line(login: &ProfileName, kind: LimitKind) -> String {
    format!(
        "amplihack: login {login} {} not handed to the rotator (no rotate ledger)",
        kind.noun()
    )
}

/// Issue #3663: on the step's own stderr only, a limit a step met with no
/// profile root to record it under, as for a `$CLAUDE_CONFIG_DIR` step.
pub fn no_store_line(kind: LimitKind) -> String {
    format!(
        "amplihack: {} not handed to the rotator for any login (no profile root)",
        kind.noun()
    )
}
