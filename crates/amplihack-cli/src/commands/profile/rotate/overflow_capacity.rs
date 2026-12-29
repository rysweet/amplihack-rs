//! The plan-capacity gate of the overflow policy, split from
//! [`super`]: when a plan login regains capacity, and the shared [`Gate`]
//! built from the rotator's settings (which auto-switch also reads).
//!
//! Issue #3558: a stored reset at or before the cycle's clock is not a time
//! the login regains capacity. The reading was taken in a window that has
//! since ended, so it says nothing about the login's room now. Such a login
//! ([`passed`]) is unknown to the decision, and its reset is left out of the
//! earliest plan reset. The cycle reads it again before it settles its
//! decision (`fresh_reread::passed`). [`Gate::far`] itself is unchanged.
//!
//! Issue #3765: a plan login is room only with the session room a swap
//! target needs (`session_room::session_fits`: below `--session-at` and at
//! or below `--session-at` minus `--margin`). The time it regains room is
//! measured by the same rule, so with `--session-at 95 --margin 3` a login
//! at 94% regains room at its session reset, as one at 96% does: it holds
//! overflow when that reset is within `--overflow-wait`, and a passed
//! session reset makes it unknown and read again.
use super::super::decide::session_room;
use super::super::decide::{Decision, Measured, Reading, Reason, Windows};
use super::super::settings::Settings;
use super::{Hold, near};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::Gate;

/// When a plan login without capacity has it again: the reset of the window
/// at its threshold, or the last reset when several windows are at their
/// thresholds. A blocking window with no known reset leaves the time unknown.
/// The session is at its threshold when it has no session room by rule 1 of
/// #1906 ([`session_room::session_fits`]), so `--margin` counts here as it
/// does for a target now (issue #3765); the weeks use `--week-at`.
pub fn regains(s: &Settings, r: &Reading, w: &Windows) -> Option<i64> {
    let (session_used, mut week_used) = match r {
        Reading::Failed => return None,
        Reading::Measured { session, week } => (Some(*session), Some(*week)),
        Reading::Exhausted { .. } => (w.session.map(|x| x.used), w.week.map(|x| x.used)),
    };
    if !w.week_models.is_empty() {
        // The decision figure may come from a model with its own reset.
        // The aggregate window can also be at its threshold.
        week_used = w.week.map(|all| all.used);
    }
    let g = gate(s);
    let session_hit = session_used.is_some_and(|u| !session_room::session_fits(s, u));
    let week_hit = week_used.is_some_and(|u| g.at_threshold(0.0, u).1);
    let session_reset = w.session.and_then(|x| x.resets_at);
    let week_reset = w.week.and_then(|x| x.resets_at);
    let aggregate = [(session_hit, session_reset), (week_hit, week_reset)]
        .into_iter()
        .filter_map(|(hit, reset)| hit.then_some(reset));
    let models = w
        .week_models
        .iter()
        .filter(|w| s.models.counts_week(&w.label) && g.at_threshold(0.0, w.used_percentage).1)
        .map(|w| w.resets_at);
    let mut latest = None;
    for reset in aggregate.chain(models) {
        latest = latest.max(Some(reset?));
    }
    latest
}

/// Issue #3558: whether the reset at which a login regains capacity
/// ([`regains`]) is at or before `now`.
pub fn reset_passed(s: &Settings, r: &Reading, w: &Windows, now: i64) -> bool {
    regains(s, r, w).is_some_and(|t| t <= now)
}

/// Issue #3558: the plan logins of `plan` with a reading, not room now
/// (`near::weekly_room`, which needs the session room of issue #3765, under
/// the ceiling or, issue #3860, above it), whose
/// stored reset has passed ([`reset_passed`]), in the order given. The
/// decision counts each as unknown. Issue #3885: the reset is read on the
/// login's copy in `apart` (`near::named_apart`, in the order of `plan`), so
/// a named model's later reset does not hide a session reset that passed.
pub fn passed(
    s: &Settings,
    (plan, apart): (&[Measured], &[Measured]),
    now: i64,
) -> Vec<ProfileName> {
    plan.iter()
        .zip(apart)
        .filter(|(c, _)| !c.unknown && c.reading != Reading::Failed)
        .filter(|(c, _)| !near::weekly_room(s, c))
        .filter(|(_, a)| reset_passed(s, &a.reading, &a.windows, now))
        .map(|(c, _)| c.name.clone())
        .collect()
}

/// Issue #3568: the way off a login that cannot serve when
/// `near::last_way_off` finds no eligible plan login: the plan login of
/// `targets` that regains capacity first ([`regains`]). Logins with no known
/// regain time, a limited one included, are left out, and a tie goes to one
/// not live in another rotator (issue #3157: none here has room, so the
/// record decides only a tie), then to the first in `targets`. `None` when
/// no regain time is known.
///
/// Issue #3860: `kept` is the login the cycle's confirming read kept as the
/// one that regains first (`fresh_regain::kept`). The cycle's first reads
/// fixed that order, so it is taken while it is among `targets` with a known
/// regain time, whatever a later read says of the others' reset times.
/// `targets` is the organisation pool the decision built now (`affinity`),
/// so a kept login outside that pool is not taken, and the order is made
/// again from `targets`.
pub(super) fn first_to_regain(
    s: &Settings,
    targets: &[Measured],
    kept: Option<&ProfileName>,
) -> Option<Decision> {
    let known: Vec<(i64, &Measured)> = targets
        .iter()
        .filter_map(|c| regains(s, &c.reading, &c.windows).map(|t| (t, c)))
        .collect();
    let (_, c) = known
        .iter()
        .find(|(_, c)| kept == Some(&c.name))
        .or_else(|| known.iter().min_by_key(|(t, c)| (*t, c.live_elsewhere)))?;
    Some(Decision::Swap {
        to: c.name.clone(),
        reason: Reason::OverflowOut,
    })
}

/// The earliest known time any of `pool` regains capacity after `now`.
/// Unknown resets are left out, so they never shorten the wait, and so are
/// resets at or before `now` (issue #3558): those readings are out of date.
/// `None` when no such reset in `pool` is known, which [`Gate::far`] treats
/// as far only by opt-in.
pub fn earliest_plan_reset<'a>(
    s: &Settings,
    pool: impl IntoIterator<Item = (&'a Reading, &'a Windows)>,
    now: i64,
) -> Option<i64> {
    pool.into_iter()
        .filter_map(|(r, w)| regains(s, r, w))
        .filter(|t| *t > now)
        .min()
}

/// The rotator's [`Gate`]: `--overflow-wait`, `--overflow-unknown-reset`,
/// `--session-at` and `--week-at`. The running rotator records it for
/// auto-switch (`gate_record`).
pub fn gate(s: &Settings) -> Gate {
    Gate {
        wait: s.overflow_wait,
        unknown_reset: s.overflow_unknown_reset,
        session_at: s.session_at,
        week_at: s.week_at,
    }
}

/// The plan logins that keep a usable marked overflow profile unused: a
/// usable target now (`near::weekly_room`: eligible, with the session room a
/// swap target needs; issues #3538 and #3765; issue #3860: above the ceiling
/// too, below 100%), one that regains capacity
/// within `--overflow-wait` ([`regains`], which counts the margin band as
/// without room), or one whose state is unknown. A login with a limit event
/// is not room and holds nothing by itself. Issue #3765: nor is one short of
/// `--session-at` minus `--margin`, which no swap can take. An eligible login
/// without session room holds only the API key: it is a usable target when `key_only`, the API key
/// being the one usable overflow profile. Issue #3558: a reset at or before
/// `now` is never within the wait; a login with one is in `unknown`. Issue
/// #3885: the regain time is read on the login's copy in `apart`, as the
/// wait itself reads it, so the ALERT names the login the cycle waits for.
pub fn holders(
    s: &Settings,
    (plan, apart): (&[Measured], &[Measured]),
    unknown: &[ProfileName],
    now: i64,
    key_only: bool,
) -> Vec<(ProfileName, Hold)> {
    let wait = i64::try_from(s.overflow_wait).unwrap_or(i64::MAX);
    let soon = |c: &Measured| {
        regains(s, &c.reading, &c.windows).is_some_and(|t| t > now && t.saturating_sub(now) <= wait)
    };
    let mut held: Vec<(ProfileName, Hold)> = plan
        .iter()
        .zip(apart)
        .filter(|(c, _)| !c.unknown && c.reading != Reading::Failed)
        .filter(|(c, _)| !unknown.contains(&c.name))
        .filter_map(|(c, a)| {
            let near_target = key_only && near::fits(s, c);
            if near_target || near::plan_room(s, c) {
                Some((c.name.clone(), Hold::Target))
            } else if near::above_room(s, c) {
                Some((c.name.clone(), Hold::AboveCeiling)) // Issue #3860.
            } else {
                soon(a).then(|| (c.name.clone(), Hold::ResetsInWait))
            }
        })
        .collect();
    held.extend(unknown.iter().map(|n| (n.clone(), Hold::NotMeasured)));
    held
}

#[cfg(test)]
#[path = "tests_issue_3558.rs"]
mod tests_issue_3558;
#[cfg(test)]
#[path = "tests_issue_3558_cycle.rs"]
mod tests_issue_3558_cycle;
#[cfg(test)]
#[path = "tests_issue_3765.rs"]
mod tests_issue_3765;
#[cfg(test)]
#[path = "tests_issue_3860_holders.rs"]
mod tests_issue_3860_holders;
