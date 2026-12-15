//! Issue #3538: a plan login at or above `--session-at` is no room for a
//! credit tier.
//!
//! The one target rule (`decide::target`) still ranks such a login, after
//! every login below the threshold, so a fleet with no usable credit login
//! keeps using what room is left. The overflow rule reads it as follows:
//!
//! - It does not hold the move onto a credit tier, and a live plan login at
//!   or above the threshold does not either. It still holds the API-key
//!   tier, as any plan login with room does (issue #1804).
//! - Issue #3765: nor does a plan login below `--session-at` but above
//!   `--session-at` minus `--margin`. It has no session room a swap target
//!   needs (`session_room::has_session_room`), so no swap could take it
//!   ([`plan_room`]). It too holds only the API-key tier.
//! - Off a plan login, a move `decide` makes onto such a login gives way to
//!   the move onto a credit tier whenever that move can be made this cycle
//!   (no unknown plan login, no declined directory, the `--overflow-wait`
//!   gate far). A login at 100% is not moved onto one at 98% while a credit
//!   login is usable.
//! - On a credit tier, such a login is not a way off, so the rotator does not
//!   leave credits for a login it would leave again a cycle later. Issue
//!   #1906, rule 1: every way off a working overflow login onto a plan
//!   login (`overflow-out`, and `last` off the API key without a block)
//!   takes only a login with session room (`session_room::with_room`): its
//!   session below `--session-at` and at or below `--session-at` minus
//!   `--margin`. With `--session-at 95 --margin 3` a login at 93% or 98% is
//!   never taken; the per-token tiers, a stay or the ALERT apply instead.
//!
//! - Issues #3538, #3568 and #3758: off a live login that cannot serve (a
//!   credit login that cannot spend, or the API key while blocked), when no
//!   credit login or API key can take the work, the way off is
//!   [`serve_way`]: a plan login with session room; else, rule 1 set aside,
//!   the best eligible plan login below 100% of both windows
//!   ([`last_way_off`]); else the plan login that regains capacity first
//!   (`capacity::first_to_regain`), such as one whose session is full. With no known
//!   regain time the ALERT stays. On these two ways a plan login rule 1
//!   holds back still holds the API key, as before #1906.
//!
//! - Issue #3860: a plan login above `--target-week-max` with session room
//!   is weekly room ([`above_room`]): it holds every per-token tier after
//!   the plan room and model rules, and is a way off overflow after every
//!   login under the ceiling ([`way_off`]). See `overflow_above.rs`.
//!
//! - Issue #3689: the models `--overflow-ignores-model-week` names. Unset,
//!   overflow is entered and left as before, with every per-model week
//!   counted. When every spent model week of a login is a named model
//!   (`Windows::ignored_model`), its way onto and off overflow is judged on
//!   its session and all-models week alone ([`aggregate`]). A live plan login
//!   that passes, eligible and below `--session-at`, is never moved onto a
//!   per-token profile for that week ([`model_only`]); it moves only to a
//!   plan login that passes the gate's `plan_capacity` and has room for its
//!   models. When a move is due and no plan login is room, a plan target
//!   whose session and all-models week pass `plan_capacity` is taken ahead
//!   of overflow ([`model_way`]). Off overflow, a plan login that passes is a
//!   way off ([`room`]), so entering and leaving use the same test.
//!
//! The rule reads the readings the decision already has and the settings;
//! it reads no clock and does no I/O.

use super::super::decide::{
    Decision, Measured, Probed, Reading, Reason, needs_swap, session_room, target,
};
use super::super::settings::Settings;
use super::verdict::{Fallback, ServeWay, Unserving};
use crate::commands::profile::name::ProfileName;

#[path = "overflow_above.rs"]
mod above;
pub(in crate::commands::profile::rotate) use above::{above_room, named_apart};
pub(super) use above::{way_off, weekly_room};

/// Whether any plan login, the live one included, is room for the overflow
/// rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rooms {
    /// A plan login with session room ([`plan_room`]), or the live login
    /// eligible (`target::fit`) and below `--session-at`
    /// ([`below_thresholds`]): it holds every per-token tier. Issue #3765: a
    /// plan login short of the margin is not room, so it holds nothing but
    /// the API-key tier.
    pub below_at: bool,
    /// None is room, and one is eligible: it holds the API-key tier only.
    /// The live login is eligible on its session and all-models week when
    /// every spent model week of it is a named model (issue #3885).
    pub near: bool,
    /// Issue #3860: a plan login is weekly room above the ceiling
    /// ([`above_room`]), or the live login is above the ceiling and below
    /// `--session-at` with both windows below 100%. It holds every per-token
    /// tier once the plan room and model rules made no move.
    pub above: bool,
    /// Issue #3860: the live login alone is that room above the ceiling.
    pub live_above: bool,
}

/// [`Rooms`] for the live login `live` and the plan candidates `plan`.
pub(super) fn rooms(s: &Settings, live: &Measured, plan: &[Measured]) -> Rooms {
    let below_at = below_thresholds(s, live) || plan.iter().any(|c| plan_room(s, c));
    // Issue #3885: the live login's eligibility on the reading the live
    // test of #3860 uses (`above::named_apart`), so a named model's week
    // never makes the API key or a credit login past `--session-at` usable
    // where its session and all-models week alone would hold them.
    let apart = above::named_apart(s, live);
    let eligible = std::iter::once(&apart).chain(plan).any(|c| fits(s, c));
    let live_above = above::live(s, live);
    Rooms {
        below_at,
        near: eligible && !below_at,
        above: live_above || plan.iter().any(|c| above_room(s, c)),
        live_above,
    }
}

/// Review round 6 item 2: the move `d` the overflow rule returns off a live
/// plan login that holds the per-token tiers (`tiers`: a credit login or the
/// API key, not blocked, in any organisation pool). When the hold is the live
/// login's own weekly room above the ceiling (`Rooms::live_above`), `d` can
/// only be a move onto a login at or above `--session-at` or with a model
/// week at or above `--week-at` ([`onto_near`]): the live login stays.
/// Without this the two would swap back and forth, each due on its own
/// reading, where before issue #3860 the move went onto credits.
pub(super) fn keep_live(rooms: Rooms, d: Decision, tiers: bool) -> Decision {
    if tiers && rooms.live_above && matches!(d, Decision::Swap { .. }) {
        return Decision::Stay;
    }
    d
}

/// Issue #3860: whether the live plan login `live` is itself room for the
/// overflow rule ([`below_thresholds`], or above the ceiling with room, the
/// live half of `Rooms::above`), so it holds every per-token tier on its own
/// account. When it is not and the gate still holds a tier through
/// `Rooms::above`, a plan login above the ceiling holds it, and the decision
/// takes that login (`affinity::above_ceiling`).
pub(in crate::commands::profile::rotate) fn live_is_room(s: &Settings, live: &Measured) -> bool {
    below_thresholds(s, live) || above::live(s, live)
}

pub(super) fn fits(s: &Settings, c: &Measured) -> bool {
    !c.windows.model_week_reached(s.week_at) && target::fit(c, s.target_week_max).is_ok()
}

/// Whether the live login `c` is eligible and below `--session-at`, with no
/// per-model week at or above `--week-at`: the test that keeps a live plan
/// login off overflow ([`rooms`]). A plan target needs more: [`plan_room`],
/// which `capacity::passed` also uses for the stale readings of #3558.
pub(super) fn below_thresholds(s: &Settings, c: &Measured) -> bool {
    !c.windows.model_week_reached(s.week_at) && target::room_below_at(c, s)
}

/// Issue #3765: whether the plan login `c` is room for the overflow rule: a
/// usable target now, eligible ([`fits`]) and with the session room a swap
/// target needs (`session_room::has_session_room`: rule 1 of #1906, with no
/// live bound). It is the one test the overflow gate ([`rooms`], [`room`],
/// `capacity::holders`) and the target choice share, so a login that holds
/// the move onto overflow is one the decision can take.
pub(in crate::commands::profile::rotate) fn plan_room(s: &Settings, c: &Measured) -> bool {
    fits(s, c) && session_room::has_session_room(s, c)
}

/// The plan targets that are a way off overflow: those [`weekly_room`]
/// (issue #3860: above the ceiling too; [`way_off`] ranks them last).
/// Issue #3689: a target whose every spent model week is a named model
/// (`Windows::ignored_model`) is judged on its [`aggregate`] reading,
/// eligible and with session room ([`plan_room`] without the per-model
/// weeks). The per-model weeks stay on its
/// windows, so the one ranking still puts a login with model room first.
pub(super) fn room(s: &Settings, targets: &[Measured]) -> Vec<Measured> {
    let named = s.overflow_ignores_model_week;
    targets
        .iter()
        .filter_map(|c| match c.windows.ignored_model(s.week_at, named) {
            Some(_) => Some(aggregate(c)).filter(|a| {
                target::fit(a, s.target_week_max).is_ok() && session_room::has_session_room(s, a)
            }),
            None => weekly_room(s, c).then(|| c.clone()),
        })
        .collect()
}

/// Issue #3689: `c` with its reading taken from its session and all-models
/// week alone.
fn aggregate(c: &Measured) -> Measured {
    Measured {
        reading: c.windows.aggregate_reading(c.reading),
        ..c.clone()
    }
}

/// Whether `c`'s [`aggregate`] reading passes the gate's `plan_capacity`
/// (below `--session-at` and `--week-at`) with no spend limit.
fn plan_capacity(s: &Settings, c: &Measured) -> bool {
    let c = aggregate(c);
    !c.spend_limit
        && matches!(c.reading, Reading::Measured { session, week }
            if super::gate(s).plan_capacity(session, week))
}

/// Issue #3689: the decision for a live plan login whose every per-model
/// week at or above `--week-at` is a named model, while its session and
/// all-models week need no swap (`needs_swap` on its aggregate reading,
/// the test `live_model_week::judge` uses, issue #3885) or its [`aggregate`]
/// reading is eligible and below `--session-at` (`room_below_at`); `None`
/// for any other live login (always when no model is named), so only a
/// reading that fails both tests may enter overflow, and then only where
/// `above::live`, which reads the same aggregate, finds no weekly room
/// above the ceiling (issues #3860, #3885). Such a login never enters
/// overflow. `d` stands when it is a stay, or a swap to a plan login
/// that passes [`plan_capacity`] and has no model week at or above
/// `--week-at`; otherwise the login stays. The label is the spent model's
/// when the rule changed `d` or `d` would have given way to overflow
/// (`onto_near`), for the log.
pub(super) fn model_only(
    s: &Settings,
    live: &Probed,
    targets: &[Measured],
    d: &Decision,
    onto_near: bool,
) -> Option<(Decision, Option<String>)> {
    let model = live
        .windows
        .ignored_model(s.week_at, s.overflow_ignores_model_week)?;
    let name = ProfileName::parse("live").expect("a fixed valid profile name");
    let room = target::room_below_at(&aggregate(&Measured::new(name, live)), s);
    if live.reading == Reading::Failed || (needs_swap(s, &live.aggregate_reading()) && !room) {
        return None;
    }
    let kept = match d {
        Decision::Stay => d.clone(),
        Decision::Swap { to, .. }
            if targets.iter().any(|c| {
                &c.name == to && !c.windows.model_week_reached(s.week_at) && plan_capacity(s, c)
            }) =>
        {
            d.clone()
        }
        _ => Decision::Stay,
    };
    let declined = (kept != *d || onto_near).then(|| model.to_string());
    Some((kept, declined))
}

/// Issue #3689: the plan target a due move takes ahead of overflow when no
/// plan login is room: a measured login whose every per-model week at or
/// above `--week-at` is a named model (`Windows::ignored_model`) and whose
/// [`aggregate`] reading passes [`plan_capacity`]. One no other rotator
/// records as live wins (issue #3157), then the lowest all-models week, then
/// the lower session, then the name. The swap keeps `d`'s reason, a threshold move when `d` is an
/// ALERT. Issue #1906: only a target with session room off the live login
/// (`live`, and whether it cannot run) is taken
/// ([`session_room::targets`]), so a login at or above `--session-at` minus
/// `--margin` is never the way. With it, the target and the label of its
/// spent model, for the swap line. `None` when no target has session and
/// all-models room.
pub(super) fn model_way(
    s: &Settings,
    (live, not_run): (&Probed, bool),
    targets: &[Measured],
    d: &Decision,
) -> Option<(Decision, (ProfileName, String))> {
    let targets = session_room::targets(s, live, not_run, targets);
    let reason = match d {
        Decision::Swap { reason, .. } => *reason,
        _ => Reason::Threshold,
    };
    let figures = |c: &Measured| match aggregate(c).reading {
        Reading::Measured { session, week } => (week, session),
        _ => (f64::INFINITY, f64::INFINITY),
    };
    targets
        .iter()
        .filter(|c| !c.unknown && c.reading != Reading::Failed && plan_capacity(s, c))
        .filter_map(|c| {
            Some((
                c,
                c.windows
                    .ignored_model(s.week_at, s.overflow_ignores_model_week)?,
            ))
        })
        .min_by(|(a, _), (b, _)| {
            let (fa, fb) = (figures(a), figures(b));
            // Issue #3157: every target here has room, so one live in
            // another rotator ranks after all the others.
            (a.live_elsewhere.cmp(&b.live_elsewhere))
                .then_with(|| fa.0.total_cmp(&fb.0))
                .then_with(|| fa.1.total_cmp(&fb.1))
                .then_with(|| a.name.as_str().cmp(b.name.as_str()))
        })
        .map(|(c, model)| {
            let to = c.name.clone();
            let swap = Decision::Swap {
                to: to.clone(),
                reason,
            };
            (swap, (to, model.to_string()))
        })
}

/// Issue #3736: the session use of a live plan login that can still run,
/// which a move off it must not fall below when its target is at or above
/// `--session-at` ([`past_live`]). It can still run when its probe read it,
/// it has no standing block (`blocked` false) and its session and
/// all-models week are below 100%; a spent per-model week does not stop it.
/// The session is the one the decision reads: a measured reading's, which
/// is the projected or substituted figure on an outlook (#2211), else the
/// session window's. `None` for any other live login, or one with no
/// session reading.
fn run_line(live: &Probed, blocked: bool) -> Option<f64> {
    let session = match live.reading {
        Reading::Measured { session, .. } => Some(session),
        _ => live.windows.session.map(|w| w.used),
    }?;
    let week_open = live.windows.week.is_none_or(|w| w.used < 100.0);
    (!blocked && live.reading != Reading::Failed && session < 100.0 && week_open).then_some(session)
}

/// Issue #3736: the plan candidates `plan` without those [`past_live`] for
/// the live login `live` (`blocked` when it is a credit login or blocked),
/// and the names of the eligible ones ([`fits`]) it left out, for the
/// no-move line. Only the targets are guarded: a login left out still
/// counts in [`rooms`], so it holds the API-key tier as any eligible login
/// at the line does.
pub(super) fn guard(
    s: &Settings,
    live: &Probed,
    blocked: bool,
    plan: &[Measured],
) -> (Vec<Measured>, Vec<ProfileName>) {
    let line = run_line(live, blocked);
    let (held, kept): (Vec<&Measured>, Vec<&Measured>) =
        plan.iter().partition(|c| past_live(s, line, c));
    let names = held.into_iter().filter(|c| fits(s, c));
    let names = names.map(|c| c.name.clone()).collect();
    (kept.into_iter().cloned().collect(), names)
}

/// Issue #3736: whether the plan target `c` is at or above `--session-at`
/// with more session use than the live login's `line` ([`run_line`]).
fn past_live(s: &Settings, line: Option<f64>, c: &Measured) -> bool {
    let at = f64::from(s.session_at);
    line.zip(super::credit::session(c))
        .is_some_and(|(live, used)| used >= at && used > live)
}

/// Whether a plan move may give way to overflow entry.
pub(super) fn onto_near(s: &Settings, d: &Decision, targets: &[Measured]) -> bool {
    let Decision::Swap { to, reason } = d else {
        return false;
    };
    target::past_session_at(s, targets, to)
        || (*reason == Reason::Threshold
            && targets
                .iter()
                .any(|c| &c.name == to && c.windows.model_week_reached(s.week_at)))
}

/// The way off the API key, or off a credit login that cannot spend, when no
/// plan login is room and no credit login can take the work: the best
/// eligible plan login of `targets` (`target::ranked`, below 100% of both
/// windows, `--target-week-max`). `None` when none is eligible.
pub(super) fn last_way_off(s: &Settings, targets: &[Measured]) -> Option<Decision> {
    target::ranked(s, targets, 0)
        .first()
        .map(|(to, _)| Decision::Swap {
            to: (*to).clone(),
            reason: Reason::OverflowOut,
        })
}

/// Issue #3758: the way off a live login that cannot serve (`live`: a
/// credit login that cannot spend, or the blocked API key) when no plan
/// login is room and no credit login or API key takes the work. First the
/// best eligible login of `ways`, the plan logins with session room
/// (`session_room::with_room`). Else rule 1 is set aside, since the live
/// login already declines every call: the best eligible login of the
/// unguarded `targets` ([`Fallback::BelowFull`]), else the one of them that
/// regains first (`capacity::first_to_regain`, [`Fallback::RegainsFirst`]),
/// `kept` first while it is among them (issue #3860). The [`ServeWay`] is
/// set only for a fallback, for the swap line. `None` when no way is known,
/// and the ALERT stays.
pub(super) fn serve_way(
    s: &Settings,
    (ways, targets): (&[Measured], &[Measured]),
    (live, kept): (Unserving, Option<&ProfileName>),
) -> Option<(Decision, Option<ServeWay>)> {
    if let Some(d) = last_way_off(s, ways) {
        return Some((d, None));
    }
    let (d, fallback) = last_way_off(s, targets)
        .map(|d| (d, Fallback::BelowFull))
        .or_else(|| {
            let d = super::capacity::first_to_regain(s, targets, kept);
            d.map(|d| (d, Fallback::RegainsFirst))
        })?;
    let Decision::Swap { to, .. } = &d else {
        return Some((d, None));
    };
    let to = to.clone();
    Some((d, Some(ServeWay { to, live, fallback })))
}

#[cfg(test)]
#[path = "tests_issue_3157_near.rs"]
mod tests_issue_3157_near;
#[cfg(test)]
#[path = "tests_issue_3538_threshold.rs"]
mod tests_issue_3538_threshold;
