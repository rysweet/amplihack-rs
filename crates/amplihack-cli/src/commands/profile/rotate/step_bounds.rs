//! The end of a block a step writes, and the token it states its kind with
//! (moved from `step_block.rs` for its line budget).

use super::super::ledger::{OverflowBlock, SPEND_LIMIT, spend_reset};
use super::super::spend_blocks::{CREDIT_LIMIT, SESSION_LIMIT, WEEK_LIMIT, valid_span};
use super::{ALREADY_PASSED, OUT_OF_RANGE};
use crate::commands::profile::limit_wait::plan::window;
use crate::commands::recipe::run::limit_patterns::LimitKind;

/// The end of the block to write, or `None` when none can be known.
///
/// A spend limit that states no reset falls back to [`spend_reset`], the
/// month boundary the rotator already assumes for one; that is the only
/// assumption made anywhere here. Every other kind writes nothing rather
/// than invent an end, because a block that outlives the limit keeps a
/// healthy login out of rotation.
pub(super) fn resolved_until(until: Option<i64>, at: i64, kind: LimitKind) -> Option<i64> {
    match (until, kind) {
        (Some(u), _) => Some(u),
        (None, LimitKind::Spend) => Some(spend_reset(at)),
        (None, _) => None,
    }
}

/// Step 2: the end of the block to store, or one of the fixed reasons
/// above.
///
/// The loader's span rule is applied to the reset as stated, before the
/// kind's window shortens it, so a reset the loader would refuse is still
/// reported as out of range. The window then gives the end that is stored:
/// the stated reset or the kind's [`window`] from `at`, whichever comes
/// first. The usage-limit wait holds a stated reset to the same windows.
pub(super) fn bounded(at: i64, until: i64, kind: LimitKind) -> Result<i64, &'static str> {
    // A reset the clock has already gone past is named separately:
    // `valid_span` refuses it for the same reason it refuses a reset beyond
    // its 62 days, but the two read nothing alike to whoever finds the
    // ALERT, so the lapsed one is taken first and `OUT_OF_RANGE` keeps the
    // rest.
    if until <= at {
        return Err(ALREADY_PASSED);
    }
    if !valid_span(&OverflowBlock::spend_limit_until(at, until)) {
        return Err(OUT_OF_RANGE);
    }
    Ok(match window(kind) {
        Some(window) => until.min(at.saturating_add(window)),
        None => until,
    })
}

/// The token the record states its limit with (issue #3505): the kinds
/// `spend_blocks` already names.
pub(super) fn kind_token(kind: LimitKind) -> &'static str {
    match kind {
        LimitKind::Session => SESSION_LIMIT,
        LimitKind::Weekly => WEEK_LIMIT,
        LimitKind::Spend => SPEND_LIMIT,
        LimitKind::Credits => CREDIT_LIMIT,
    }
}
