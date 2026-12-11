//! Issue #3277: which login a `$HOME/.claude` step's limit was met on, and
//! the line written when that cannot be told. Wired from `step_block.rs`,
//! which is at its 400-line budget.

use super::super::ledger::RotateState;
use super::super::log::msg;
use super::report;
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::limit_wait::fingerprint::Source;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};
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
/// `login_moved` and books no block on a move (issue #3783). A missing key,
/// or a name that fails [`ProfileName::parse`], is unknown. Pure: it reads
/// no file and no clock.
pub fn refused_login(start_key: Option<&(Source, String)>) -> Result<ProfileName, &'static str> {
    let (_, name) = start_key.ok_or(LIVE_UNKNOWN)?;
    ProfileName::parse(name).map_err(|_| LIVE_UNKNOWN)
}

/// Issue #3627: whether `login`, the login a step's attempt started on
/// ([`refused_login`]), is a credit login under `root`: an entry of the
/// `overflow=` order that is not an API-key profile. It decides only which
/// wait a spend limit earns a step (`limit_wait::plan::credit_login_wait`),
/// on `$HOME/.claude` or under an inherited profile. When the settings or
/// the profile kinds cannot be read it is false, and the step takes the
/// wait a plan login takes.
pub fn started_on_credit_login(root: &Path, login: &ProfileName) -> bool {
    let home = crate::commands::profile::usage_cmd::home_dir();
    super::credit::is_credit_login(root, home.as_deref(), login)
}

/// Issue #3627: whether a limit of `kind` met at `at`, stating `until` (or
/// no reset) and naming `model` (or no model), is one a step writes a block
/// for, read from the message alone by the rules the write itself applies.
///
/// A limit naming one model writes none (`note_model_limit`). Otherwise the
/// reset resolves (`resolved_until`: a spend limit stating none takes the
/// month's end) and must pass `bounded`: after `at`, so a stated reset
/// already reached writes none, and within the span the loader accepts
/// (`MAX_BLOCK_SECS`, 62 days), so a reset further away writes none. Only
/// the distance from `at` to `until` counts, so the wait's clock gives the
/// same answer the real clock gives the write.
///
/// It decides whether a credit login's spend limit earns the wait that a
/// block on the login ends (`limit_wait::plan::credit_login_wait`): with no
/// block, nothing would end that wait. It reads no file: what the ledger
/// then does with the block (the lock, the cap, a failed save) is not asked,
/// and a block this step has written is never read here.
pub fn writes_block(
    at: i64,
    until: Option<i64>,
    kind: LimitKind,
    model: Option<LimitModel>,
) -> bool {
    model.is_none()
        && super::resolved_until(until, at, kind)
            .is_some_and(|until| super::bounded(at, until, kind).is_ok())
}

/// Issue #3277: reports a limit a `$HOME/.claude` step met when
/// [`refused_login`] could not tell which login it was met on. `began` is
/// the login the attempt was launched on, named only so the line says which
/// step it was. Nothing is written. As [`note_limit_block`], a host with no
/// rotate ledger writes no rotate log; issue #3755: its stderr says so.
pub fn note_unattributed(root: &Path, began: &ProfileName, at: i64, kind: LimitKind) {
    let rs = RotateState::new(root);
    let line = msg::step_limit_block_not_written(began, kind, LIVE_UNKNOWN);
    if !exists(&rs.ledger) {
        return super::no_login::stderr_line(&line);
    }
    report(&rs, at, &line);
}

/// Issue #3663: on the step's own stderr only, a limit met on a host with no
/// rotate ledger under the root the step resolved or the rotator's recorded
/// root. No block is written, and no path is named.
pub(super) fn no_ledger_line(login: &ProfileName, kind: LimitKind) -> String {
    format!(
        "amplihack: login {login} {} not blocked (no rotate ledger)",
        kind.noun()
    )
}

/// Issue #3663: on the step's own stderr only, a limit a step met with no
/// profile root to record it under, as for a `$CLAUDE_CONFIG_DIR` step.
pub fn no_store_line(kind: LimitKind) -> String {
    format!(
        "amplihack: {} not blocked on any login (no profile root)",
        kind.noun()
    )
}
