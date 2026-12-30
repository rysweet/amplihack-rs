//! The one pure rule for choosing a swap target (issue #2910): room now,
//! eligibility, the room a move needs, the ranking, the hold on moves past
//! `--session-at`, the swap reason and why a cycle did not move. It reads no
//! clock and does no I/O; `decide` is built on it, and every pass (threshold,
//! plan room, upgrade, failed probe, projected and overflow-out) ranks with
//! [`ranked`]. See "Rotate target choice" in docs/reference/profile-command.md.
//!
//! - Kept out (issue #3997): a login with a limit event this cycle, or a call
//!   on it not accepted this cycle, is no target for this cycle, before any
//!   reading is looked at (`Extra::kept_out`). Nothing is stored: the next
//!   cycle decides on its own readings and events.
//! - Eligible ([`fit`]): no spend limit, a usable reading, both windows below
//!   100%, and a week at or below `--target-week-max`; above it only as the
//!   weekly room of issue #3860 (`overflow_near::above_room`). Issue #3538: for
//!   the overflow rule a login is room only below `--session-at` as well
//!   ([`room_below_at`]).
//! - Qualifying ([`relief_floor`], [`upgrade_floor`]): a live login with no
//!   room now takes any eligible login; one with room needs a login with
//!   `max(--margin, 1)` more room now; below both thresholds the upgrade
//!   rule applies.
//! - Session room (issue #1906, `decide::session_room`). Rule 1: every move
//!   onto a plan login, for any reason, overflow ways included, needs a
//!   session below `--session-at` and at or below `--session-at` minus
//!   `--margin`. Rule 2: a `threshold` or `projected` swap the live session
//!   makes due (at or above `--session-at`, a projection included, while
//!   the live login can run) also needs a session below the live login's,
//!   whatever either week; one the week alone makes due is exempt. With no
//!   target, the cycle stays ([`NoMove::NoSessionRoom`]) or overflow rules
//!   apply.
//! - Ranked ([`order`]): see its comment. Issue #4046: on one figure for the
//!   session, the all-models week and the weeks of the models this host's
//!   sessions use ([`model_room`]).

use super::super::settings::Settings;
use super::{Measured, Reading, Reason, needs_swap};
use crate::commands::profile::name::ProfileName;
use std::cmp::Ordering;

/// Points of room a login can use now, `floor(100 - max(session, week))`,
/// when both windows are from 0 up to below 100; `None` otherwise (a full
/// window, or a figure no probe produces: negative, NaN or infinite).
pub fn room_now(session: f64, week: f64) -> Option<u8> {
    let open = |v: f64| (0.0..100.0).contains(&v);
    if !(open(session) && open(week)) {
        return None;
    }
    // Both are in 0..100, so the result is in 0..=100 and the cast is exact.
    Some((100.0 - session.max(week)).floor() as u8)
}

/// Why a login is not eligible, in the order [`fit`] checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// Claude reported the organisation's spend limit for it.
    SpendLimit,
    /// No usable figures: a failed probe, or a figure that is negative, NaN
    /// or infinite.
    NoReading,
    /// A window at 100% or more.
    Full,
    /// Its week is above `--target-week-max`.
    AboveCeiling,
}

/// A figure that no probe produces: never ranked (S3).
fn unusable(v: f64) -> bool {
    !v.is_finite() || v < 0.0
}

/// The room now of an eligible login, or why it is not eligible (F1). The
/// ceiling is inclusive: a week of exactly `week_max` is eligible.
pub fn fit(m: &Measured, week_max: u8) -> Result<u8, Unfit> {
    if m.spend_limit {
        return Err(Unfit::SpendLimit);
    }
    let (session, week) = match m.reading {
        Reading::Failed => return Err(Unfit::NoReading),
        Reading::Exhausted { .. } => return Err(Unfit::Full),
        Reading::Measured { session, week } => (session, week),
    };
    if unusable(session) || unusable(week) {
        return Err(Unfit::NoReading);
    }
    if session >= 100.0 || week >= 100.0 {
        return Err(Unfit::Full);
    }
    if week > f64::from(week_max) {
        return Err(Unfit::AboveCeiling);
    }
    room_now(session, week).ok_or(Unfit::NoReading)
}

/// The live login's room now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRoom {
    /// A window at 100%, or a limit event this cycle (E11).
    NoRoom,
    /// The probe read nothing usable.
    Failed,
    /// Points of room now.
    Room(u8),
}

impl LiveRoom {
    /// Issue #3977: room now that cannot last to the next move at the
    /// measured rate (`short`, `Series::runs_out`) counts as none.
    pub fn unless_short(self, short: bool) -> Self {
        match self {
            Self::Room(_) if short => Self::NoRoom,
            room => room,
        }
    }
}

/// The live login's [`LiveRoom`]; `limited` is a limit event on it this
/// cycle (issue #3997).
pub fn live_room(live: &Reading, limited: bool) -> LiveRoom {
    if limited {
        return LiveRoom::NoRoom;
    }
    match *live {
        Reading::Failed => LiveRoom::Failed,
        Reading::Exhausted { .. } => LiveRoom::NoRoom,
        Reading::Measured { session, week } => match room_now(session, week) {
            Some(r) => LiveRoom::Room(r),
            None if unusable(session) || unusable(week) => LiveRoom::Failed,
            None => LiveRoom::NoRoom,
        },
    }
}

/// Whether a measured reading's week use is at or above `--week-at`. The
/// threshold test (`needs_swap`) and the crossing test (issue #3368) both
/// read it, so the two never disagree. An exhausted or failed reading is not
/// measured and gives false here.
pub fn week_reached(s: &Settings, live: &Reading) -> bool {
    matches!(live, Reading::Measured { week, .. } if *week >= f64::from(s.week_at))
}

/// The least room now a login needs to relieve a live login past a
/// threshold (F2): nothing with no room (D2), the margin after a failed
/// probe, and the live room plus `max(margin, 1)` otherwise (D1).
pub fn relief_floor(live: LiveRoom, margin: u8) -> u16 {
    match live {
        LiveRoom::NoRoom => 0,
        LiveRoom::Failed => u16::from(margin),
        LiveRoom::Room(r) => u16::from(r) + u16::from(margin.max(1)),
    }
}

/// The least room now an upgrade target needs: more than the live room, and
/// at least `upgrade_margin` more.
pub fn upgrade_floor(live_room: u8, upgrade_margin: u8) -> u16 {
    u16::from(live_room) + u16::from(upgrade_margin.max(1))
}

/// The session use of `m`, for the tier; `None` when it has no figures.
fn session_of(m: &Measured) -> Option<f64> {
    match m.reading {
        Reading::Measured { session, .. } => Some(session),
        Reading::Exhausted { .. } | Reading::Failed => None,
    }
}

/// Whether `m` is at or above `--session-at`: the second tier of [`order`],
/// and what the hold of D3 applies to. A login with no figures counts as
/// past it, which [`fit`] makes unreachable for a ranked login.
pub(super) fn past_at(m: &Measured, session_at: u8) -> bool {
    session_of(m).is_none_or(|v| v >= f64::from(session_at))
}

/// Issue #3538: whether `m` is room for the overflow rule: eligible ([`fit`])
/// and with its session below `--session-at`. A login at or above the
/// threshold is no room while an overflow profile can take the work
/// (`overflow_near`); it is ranked as before only when none can.
pub fn room_below_at(m: &Measured, s: &Settings) -> bool {
    fit(m, s.target_week_max).is_ok() && !past_at(m, s.session_at)
}

/// Issue #3538: the names of `logins` that are eligible ([`fit`]) and at or
/// above `--session-at`, in the order given.
pub fn near_names<'a>(
    s: &Settings,
    logins: impl Iterator<Item = &'a Measured>,
) -> Vec<ProfileName> {
    logins
        .filter(|m| fit(m, s.target_week_max).is_ok() && past_at(m, s.session_at))
        .map(|m| m.name.clone())
        .collect()
}

/// Whether the login `name` in `candidates` is [`past_at`] `--session-at`.
/// A name the list does not hold counts as past it; [`ranked`] names only
/// logins from the list it was given, so that too is unreachable.
pub fn past_session_at(s: &Settings, candidates: &[Measured], name: &ProfileName) -> bool {
    candidates
        .iter()
        .find(|c| &c.name == name)
        .is_none_or(|c| past_at(c, s.session_at))
}

fn week_of(m: &Measured) -> f64 {
    match m.reading {
        Reading::Measured { week, .. } => week,
        Reading::Exhausted { .. } | Reading::Failed => f64::INFINITY,
    }
}

/// Issue #4158: use the same hour for target choice and reset rechecks.
/// Check the reported instant before rounding so readings just before and
/// on the hour tie. Missing and elapsed ends sort last.
pub(in crate::commands::profile::rotate) fn future_week_hour(
    week: Option<super::Win>,
    now: i64,
) -> i64 {
    week.and_then(|w| w.resets_at)
        .filter(|&end| end > now)
        .map_or(i64::MAX, |end| end.saturating_add(1800).div_euclid(3600))
}

/// Only logins with ranking room compete on renewal.
pub(in crate::commands::profile::rotate) fn renewal_hour(
    s: &Settings,
    m: &Measured,
    now: i64,
) -> i64 {
    future_week_hour(m.windows.week.filter(|_| m.with_room(s)), now)
}

/// The ranking of two eligible logins with room now (F3): one that a read in
/// this cycle confirmed, once the gate can confirm no other (issue #4103,
/// [`Measured::confirmed_first`]); then one with room ([`Measured::with_room`])
/// live in no other rotator, then one live in another (#3157); then model room
/// (#3689, #4026, [`model_room::class`]), session below `--session-at`,
/// session still below it at the measured rate, earlier [renewal hour](renewal_hour)
/// for logins with room, more room (#4046: for a host that names its models,
/// [`model_room::room`]), lower
/// week, not live elsewhere, name in byte order.
pub fn order(s: &Settings, a: (&Measured, u8), b: (&Measured, u8), now: i64) -> Ordering {
    let class = |m: &Measured| model_room::class(s, m);
    let tier = |m: &Measured| past_at(m, s.session_at);
    let room = |(m, points): (&Measured, u8)| model_room::room(s, m).unwrap_or(points);
    let with = |m: &Measured| m.with_room(s);
    let group = |m: &Measured| (!with(m), with(m) && m.live_elsewhere);
    (b.0.confirmed_first.cmp(&a.0.confirmed_first))
        .then_with(|| group(a.0).cmp(&group(b.0)))
        .then_with(|| class(a.0).cmp(&class(b.0)))
        .then_with(|| tier(a.0).cmp(&tier(b.0)))
        .then_with(|| a.0.short_session.cmp(&b.0.short_session))
        .then_with(|| renewal_hour(s, a.0, now).cmp(&renewal_hour(s, b.0, now)))
        .then_with(|| room(b).cmp(&room(a)))
        .then_with(|| week_of(a.0).total_cmp(&week_of(b.0)))
        .then_with(|| a.0.live_elsewhere.cmp(&b.0.live_elsewhere))
        .then_with(|| {
            a.0.name
                .as_str()
                .as_bytes()
                .cmp(b.0.name.as_str().as_bytes())
        })
}

/// The eligible logins with at least `floor` room now, best first, with
/// their room now.
pub fn ranked<'a>(
    s: &Settings,
    candidates: &'a [Measured],
    floor: u16,
    now: i64,
) -> Vec<(&'a ProfileName, u8)> {
    let mut fit: Vec<(&Measured, u8)> = candidates
        .iter()
        .filter_map(|c| fit(c, s.target_week_max).ok().map(|r| (c, r)))
        .filter(|(_, r)| u16::from(*r) >= floor)
        .collect();
    fit.sort_by(|a, b| order(s, *a, *b, now));
    fit.into_iter().map(|(c, r)| (&c.name, r)).collect()
}

/// D3: whether a move to a login at or above `--session-at` away from a live
/// login that still has room waits, because the last swap, at `swapped_at`,
/// was less than `hold` seconds ago. A rotator swap and a `profile switch` both
/// write `swapped_at`; a login change made outside amplihack
/// writes none. `hold` 0 disables it, no `swapped_at` holds nothing, and a
/// swap time in the future (a clock change) is no evidence of a recent swap,
/// so it never holds (S11).
pub fn held_move(hold: u64, swapped_at: Option<i64>, now: i64) -> bool {
    swapped_at.is_some_and(|t| t <= now) && super::held(hold, swapped_at, now)
}

/// D15: `threshold` for a target below both thresholds, `plan-room` for one
/// with room that is at or above one of them.
pub fn swap_reason(s: &Settings, to: &Reading) -> Reason {
    match *to {
        Reading::Measured { session, week }
            if session < f64::from(s.session_at) && week < f64::from(s.week_at) =>
        {
            Reason::Threshold
        }
        _ => Reason::PlanRoom,
    }
}

// Issues #4026, #4046: the room for the models this host's sessions use.
#[path = "target_model_room.rs"]
pub(in crate::commands::profile::rotate) mod model_room;

// Why a cycle did not move ([`NoMove`], [`no_move`]), moved out for the line budget.
#[path = "target_no_move.rs"]
mod no_move_why;
pub use no_move_why::{NoMove, no_move};

#[cfg(test)]
#[path = "tests_issue_2910_rule.rs"]
mod tests_issue_2910_rule;
#[cfg(test)]
#[path = "tests_issue_3105.rs"]
mod tests_issue_3105;
