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
use amplihack_utils::rotator_status::swap_record::{STOP_SLACK_SECS, SwapRecord};
use std::path::Path;

/// Issue #3277: the step cannot tell which login was in `~/.claude` when
/// its credentials were refused.
pub(super) const LIVE_UNKNOWN: &str = "live login unknown";

/// Issue #3277: which login a `$HOME/.claude` step's limit was met on, or
/// [`LIVE_UNKNOWN`].
///
/// The refusal is known only when the attempt ends, at `ended_at`, and the
/// login it refused is the one in `~/.claude` then. `start_key` is the live
/// login read before the attempt started, at `started_at`; `end_key` is the
/// same reading made again at `ended_at`; `swap` is the rotator's swap
/// record read at `ended_at`. The rules, in order:
///
/// 1. A swap at or after `ended_at - STOP_SLACK_SECS`: unknown. Both times
///    are whole seconds, so a swap that close cannot be ordered against the
///    refusal.
/// 2. A swap at or after `started_at`: the login the swap made live. The
///    record is written under the rotator's lock as the swap finishes, so it
///    is fresher than the ledger's `live`, which can lag it.
/// 3. Both keys from the same source with the same name: that login.
/// 4. Both keys from the same source with different names: `end_key`.
/// 5. Anything else, a missing key or keys from different sources (which
///    `Source` says must never be compared): unknown.
///
/// Every name goes through [`ProfileName::parse`]; one that fails is
/// unknown too. Pure: it reads no file and no clock.
pub fn refused_login(
    start_key: Option<&(Source, String)>,
    end_key: Option<&(Source, String)>,
    swap: Option<&SwapRecord>,
    started_at: i64,
    ended_at: i64,
) -> Result<ProfileName, &'static str> {
    let parse = |n: &str| ProfileName::parse(n).map_err(|_| LIVE_UNKNOWN);
    if let Some(s) = swap {
        if s.swapped_at >= ended_at.saturating_sub(STOP_SLACK_SECS) {
            return Err(LIVE_UNKNOWN);
        }
        if s.swapped_at >= started_at {
            return parse(&s.live_login);
        }
    }
    match (start_key, end_key) {
        (Some((sa, _)), Some((sb, b))) if sa == sb => parse(b),
        _ => Err(LIVE_UNKNOWN),
    }
}

/// Issue #3277: reports a limit a `$HOME/.claude` step met when
/// [`refused_login`] could not tell which login it was met on. `began` is
/// the login the attempt was launched on, named only so the line says which
/// step it was. Nothing is written. As [`note_limit_block`], a host with no
/// rotate ledger says nothing.
pub fn note_unattributed(root: &Path, began: &ProfileName, at: i64, kind: LimitKind) {
    let rs = RotateState::new(root);
    if !exists(&rs.ledger) {
        return;
    }
    let line = msg::step_limit_block_not_written(began, kind, LIVE_UNKNOWN);
    report(&rs, at, &line);
}
