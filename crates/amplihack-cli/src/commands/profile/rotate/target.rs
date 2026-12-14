//! The one pure rule for choosing a swap target (issue #2910): room now,
//! eligibility, the room a move needs, the ranking, the hold on moves past
//! `--session-at`, the swap reason and why a cycle did not move. It reads no
//! clock and does no I/O; `decide` is built on it, and every pass (threshold,
//! plan room, upgrade, failed probe, projected and overflow-out) ranks with
//! [`ranked`]. See "Rotate target choice" in docs/reference/profile-command.md.
//!
//! - Blocked ([`fit_blocked`], issue #3105): a login with a standing block in
//!   the ledger (`overflow_blocked`) is ruled out until the block's recorded
//!   end, before any reading is looked at, however much room a reading shows.
//!   [`standing_block`] is the one test of whether a block stands:
//!   `observe_decide::decide_with` uses it to leave such a login out of every
//!   pass, the overflow rule to treat it as having no room, and
//!   `target_seen::build` to record why for the cycle's lines.
//! - Eligible ([`fit`]): no spend limit, a usable reading, both windows below
//!   100%, and a week at or below `--target-week-max`. Issue #3538: for the
//!   overflow rule a login is room only below `--session-at` as well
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
//! - Ranked ([`order`]): room in every per-model week first (issue #3689),
//!   then session below `--session-at`, then the larger room now, then the
//!   lower week, then the name in byte order.

use super::super::ledger::OverflowBlock;
use super::super::settings::Settings;
use super::super::spend_blocks::kind_label;
use super::{Measured, Reading, Reason, needs_swap};
use crate::commands::profile::name::ProfileName;
use std::cmp::Ordering;
use std::collections::BTreeMap;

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

/// A standing block on a login: when it ends, and its fixed kind label
/// (`spend_blocks::kind_label`), never a stored text.
pub type Block = (i64, &'static str);

/// The block standing on `name` at `now` in the ledger's `overflow_blocked`
/// map, if any: one whose recorded end is still ahead (`now < until`), so a
/// block ends exactly at its recorded time. The one test of a standing block
/// for every pass of the decision (issue #3105).
pub fn standing_block(
    blocks: &BTreeMap<String, OverflowBlock>,
    name: &ProfileName,
    now: i64,
) -> Option<Block> {
    blocks
        .get(name.as_str())
        .filter(|b| now < b.until)
        .map(|b| (b.until, kind_label(b.limit())))
}

/// Why a login is not eligible, in the order [`fit_blocked`] checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unfit {
    /// A standing block in the ledger, until `until` (issue #3105).
    Blocked { until: i64, kind: &'static str },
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

/// [`fit`] with the login's standing block, if any, checked first: a block
/// rules the login out whatever its reading says (issue #3105).
pub fn fit_blocked(m: &Measured, block: Option<Block>, week_max: u8) -> Result<u8, Unfit> {
    match block {
        Some((until, kind)) => Err(Unfit::Blocked { until, kind }),
        None => fit(m, week_max),
    }
}

/// The live login's room now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveRoom {
    /// A window at 100%, or an active recorded block (E11).
    NoRoom,
    /// The probe read nothing usable.
    Failed,
    /// Points of room now.
    Room(u8),
}

/// The live login's [`LiveRoom`]; `blocked` is an active recorded block on it.
pub fn live_room(live: &Reading, blocked: bool) -> LiveRoom {
    if blocked {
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
fn past_at(m: &Measured, session_at: u8) -> bool {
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

/// The ranking of two eligible logins with room now `ra` and `rb` (F3): room in
/// every per-model week first (#3689: no model week at or above `--week-at`),
/// then session below `--session-at`, then more room, then the lower week, then
/// one no other rotator records as live (#3157), then the name in byte order. A
/// login without model room stays ranked, behind every login with it.
pub fn order(s: &Settings, a: (&Measured, u8), b: (&Measured, u8)) -> Ordering {
    let model_full = |m: &Measured| m.windows.model_week_reached(s.week_at);
    let tier = |m: &Measured| past_at(m, s.session_at);
    model_full(a.0)
        .cmp(&model_full(b.0))
        .then_with(|| tier(a.0).cmp(&tier(b.0)))
        .then_with(|| b.1.cmp(&a.1))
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
) -> Vec<(&'a ProfileName, u8)> {
    let mut fit: Vec<(&Measured, u8)> = candidates
        .iter()
        .filter_map(|c| fit(c, s.target_week_max).ok().map(|r| (c, r)))
        .filter(|(_, r)| u16::from(*r) >= floor)
        .collect();
    fit.sort_by(|a, b| order(s, *a, *b));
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

/// Why a cycle that had to consider a move did not make one.
#[derive(Debug, Clone, PartialEq)]
pub enum NoMove {
    /// No login is eligible.
    NoTarget,
    /// Logins are eligible, but none has the room a move needs (D1). `most`
    /// is the most room of a login the rotator may move to, `None` when only
    /// a login in another organisation has room (S1). `room` is the live
    /// login's room, `None` when its probe read nothing usable. `needs` is
    /// what a move needs.
    LessRoom {
        most: Option<u8>,
        room: Option<u8>,
        needs: u16,
    },
    /// The best qualifying login is at or above `--session-at`, and the hold
    /// after the last swap `since` seconds ago applies (D3).
    Held {
        to: ProfileName,
        session: f64,
        since: u64,
    },
    /// Every qualifying login was rejected at confirmation, at least one of
    /// them because its reading was unknown or superseded (D10).
    Unconfirmed,
    /// Issue #1906: a swap was due off a live login that can still run, and
    /// every login with the room a move needs was held back for its session:
    /// none is below `--session-at` by `--margin`. `next_reset` is the
    /// earliest session reset after the cycle's clock across the live login
    /// and the plan logins, `None` when none is known.
    NoSessionRoom { next_reset: Option<i64> },
}

impl NoMove {
    /// The note after a rejection at confirmation left a stay (D10): no
    /// candidate was confirmed, unless a login that qualifies on a known
    /// reading is held, or held back for its session (issue #1906), which
    /// says why the cycle did not move and when it may.
    pub fn after_rejection(prior: Option<NoMove>) -> NoMove {
        match prior {
            Some(why @ (NoMove::Held { .. } | NoMove::NoSessionRoom { .. })) => why,
            _ => NoMove::Unconfirmed,
        }
    }
}

/// Why `decide` made no move on these readings. `candidates` are the logins
/// the rotator may move to (plan logins, with a blocked one carrying no
/// room), so a login another organisation holds is left out by the caller.
pub fn no_move(
    s: &Settings,
    live: &Reading,
    candidates: &[Measured],
    swapped_at: Option<i64>,
    now: i64,
) -> NoMove {
    let lr = live_room(live, false);
    let Some(most) = candidates
        .iter()
        .filter_map(|c| fit(c, s.target_week_max).ok())
        .max()
    else {
        return NoMove::NoTarget;
    };
    let room = match lr {
        LiveRoom::Room(r) => Some(r),
        LiveRoom::NoRoom => Some(0),
        LiveRoom::Failed => None,
    };
    let needs = match lr {
        LiveRoom::Room(r) if !needs_swap(s, live) => upgrade_floor(r, s.upgrade_margin),
        _ => relief_floor(lr, s.margin),
    };
    let less = NoMove::LessRoom {
        most: Some(most),
        room,
        needs,
    };
    let Some((to, _)) = ranked(s, candidates, needs).into_iter().next() else {
        return less;
    };
    // The hold of `decide`, with the target's own session figure, which a
    // login `ranked` names always has: `fit` accepts only a measured reading.
    if matches!(lr, LiveRoom::Room(_))
        && held_move(s.hold, swapped_at, now)
        && past_session_at(s, candidates, to)
        && let Some(session) = candidates
            .iter()
            .find(|c| &c.name == to)
            .and_then(session_of)
    {
        let since = swapped_at.map_or(0, |t| u64::try_from(now.saturating_sub(t)).unwrap_or(0));
        return NoMove::Held {
            to: to.clone(),
            session,
            since,
        };
    }
    less
}

#[cfg(test)]
#[path = "tests_issue_2910_rule.rs"]
mod tests_issue_2910_rule;
#[cfg(test)]
#[path = "tests_issue_3105.rs"]
mod tests_issue_3105;
