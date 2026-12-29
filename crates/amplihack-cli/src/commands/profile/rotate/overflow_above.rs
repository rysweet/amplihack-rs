//! Issue #3860: weekly room above `--target-week-max` for the overflow rule.
//!
//! Credits are the fallback only when all weekly plan capacity is used. A
//! plan login above the ceiling that still has session room, both windows
//! below 100% and no per-model week at or above `--week-at` is weekly
//! capacity ([`above_room`]). The overflow rule reads it as follows:
//!
//! - It holds every per-token tier, as does a live plan login above the
//!   ceiling that is below `--session-at` with both windows below 100%
//!   ([`live`]). It does so only after the plan room and model rules made no
//!   move (`Rooms::above`), so it never stops a move those make. Without the
//!   live hold the rotator would leave such a login for credits and leave
//!   credits for it again on the next cycle.
//! - Off overflow it is a way off after every login under the ceiling
//!   ([`way_off`]), and only when no plan login under the ceiling is room in
//!   any organisation, so a login under the ceiling elsewhere still comes
//!   first.
//! - Off a live plan login the decision takes it after every other pass
//!   (`affinity::above_ceiling`) whenever this hold is what keeps the work
//!   off overflow: the live login is spent, or it is past `--session-at` or
//!   `--week-at` and is not itself room (`live_is_room`). So the login that
//!   holds the move onto overflow is one the decision can take this cycle
//!   (issue #3765), within the organisation pool: one in another
//!   organisation holds it as a login under the ceiling there does, and is
//!   taken once the live login is spent. A live login that is itself room
//!   holds the tiers on its own account and stays.

use super::super::super::decide::{Decision, Measured, Reading, Reason, session_room, target};
use super::super::super::settings::Settings;
use super::{Rooms, plan_room};
use crate::commands::profile::name::ProfileName;

/// `s` with no week ceiling below 100%.
fn relaxed(s: &Settings) -> Settings {
    Settings {
        target_week_max: 100,
        ..*s
    }
}

/// Whether `c`, with no per-model week at or above `--week-at`, is ruled
/// out by `--target-week-max` alone and is eligible at 100% (`target::fit`).
fn above_ceiling(s: &Settings, c: &Measured) -> bool {
    !c.windows.model_week_reached(s.week_at)
        && target::fit(c, s.target_week_max) == Err(target::Unfit::AboveCeiling)
        && target::fit(c, 100).is_ok()
}

/// Issue #3860: whether the plan login `c` is weekly room above the
/// ceiling: [`plan_room`] with the ceiling set aside, both windows below
/// 100%, and the session room a swap target needs. Such a login holds the
/// move onto overflow, and the decision can take it: off a live plan login
/// that is spent or past a threshold and not itself room
/// (`affinity::above_ceiling`), or off overflow ([`way_off`]).
pub(in crate::commands::profile::rotate) fn above_room(s: &Settings, c: &Measured) -> bool {
    above_ceiling(s, c) && session_room::has_session_room(s, c)
}

/// Issue #3860: [`plan_room`] or [`above_room`]: room for the overflow rule
/// under the ceiling or above it.
pub(in crate::commands::profile::rotate) fn weekly_room(s: &Settings, c: &Measured) -> bool {
    plan_room(s, c) || above_room(s, c)
}

/// The way off overflow onto a plan login of `room` (`overflow_near::room`): the first
/// in the one ranking under the ceiling (`target::ranked`). Issue #3860:
/// else, when no login of `plan` (every plan login, in any organisation) is
/// [`plan_room`], the first [`above_room`] login in the ranking
/// (`target::order`), with its name for the swap line.
pub(in crate::commands::profile::rotate) fn way_off(
    s: &Settings,
    room: &[Measured],
    plan: &[Measured],
    now: i64,
) -> Option<(Decision, Option<ProfileName>)> {
    let swap = |to: &ProfileName| Decision::Swap {
        to: to.clone(),
        reason: Reason::OverflowOut,
    };
    if let Some((to, _)) = target::ranked(s, room, 0, now).first() {
        return Some((swap(to), None));
    }
    if plan.iter().any(|c| plan_room(s, c)) {
        return None;
    }
    let mut above: Vec<(&Measured, u8)> = room
        .iter()
        .filter(|c| above_room(s, c))
        .filter_map(|c| target::fit(c, 100).ok().map(|r| (c, r)))
        .collect();
    above.sort_by(|a, b| target::order(s, *a, *b, now));
    let to = &above.first()?.0.name;
    Some((swap(to), Some(to.clone())))
}

/// Whether the live plan login `live` is above the ceiling and still has
/// room: both windows below 100% and its session below `--session-at`
/// (`target::room_below_at` with no ceiling), with no per-model week at or
/// above `--week-at`. It holds every per-token tier.
///
/// Issues #3689 and #3885: when every per-model week of `live` at or above
/// `--week-at` is a model `--overflow-ignores-model-week` names, the test
/// reads its session and all-models week alone ([`named_apart`]), whether
/// or not a step limit record or `--models` counts that week for the move.
/// A named model's week never sends the host onto a per-token tier where
/// its aggregate reading alone would not.
pub(super) fn live(s: &Settings, live: &Measured) -> bool {
    let live = named_apart(s, live);
    above_ceiling(s, &live) && target::room_below_at(&live, &relaxed(s))
}

/// `c` with its reading taken from its session and all-models week, and its
/// per-model weeks at or above `--week-at` left out, when each of those is
/// a named model (`Windows::ignored_model`); else `c` as it is. A reading
/// whose aggregate is `Failed` is left as it is.
pub(in crate::commands::profile::rotate) fn named_apart(s: &Settings, c: &Measured) -> Measured {
    let named = s.overflow_ignores_model_week;
    let aggregate = c.windows.aggregate_reading(c.reading);
    if c.windows.ignored_model(s.week_at, named).is_none() || aggregate == Reading::Failed {
        return c.clone();
    }
    let mut c = Measured {
        reading: aggregate,
        ..c.clone()
    };
    let at = f64::from(s.week_at);
    c.windows.week_models.retain(|w| w.used_percentage < at);
    c
}

/// Review round 6 item 2: the move `d` the overflow rule returns off a live
/// plan login that holds the per-token tiers (`tiers`: a credit login or the
/// API key, not limited, in any organisation pool). When the hold is the live
/// login's own weekly room above the ceiling (`Rooms::live_above`), `d` can
/// only be a move onto a login at or above `--session-at` or with a model
/// week at or above `--week-at` (`overflow_near::onto_near`): the live login
/// stays.
/// Without this the two would swap back and forth, each due on its own
/// reading, where before issue #3860 the move went onto credits.
pub(in super::super) fn keep_live(rooms: Rooms, d: Decision, tiers: bool) -> Decision {
    if tiers && rooms.live_above && matches!(d, Decision::Swap { .. }) {
        return Decision::Stay;
    }
    d
}
