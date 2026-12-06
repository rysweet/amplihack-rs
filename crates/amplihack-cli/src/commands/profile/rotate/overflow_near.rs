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
//! - Off a plan login, a move `decide` makes onto such a login gives way to
//!   the move onto a credit tier whenever that move can be made this cycle
//!   (no unknown plan login, no declined directory, the `--overflow-wait`
//!   gate far). A login at 100% is not moved onto one at 98% while a credit
//!   login is usable.
//! - On a credit tier, such a login is not a way off, so the rotator does not
//!   leave credits for a login it would leave again a cycle later. It is the
//!   way off a credit login that cannot spend (a spend block) when no other
//!   credit login can take the work, and the way off the API key when no
//!   credit login is usable: it still beats an ALERT, and it costs nothing.
//!
//! - Issue #3568: off a credit login that cannot spend, when no plan login is
//!   eligible at all and no credit login can take the work, the move is to
//!   the plan login that regains capacity first ([`first_to_regain`]). A
//!   login that declines every call is no better than one that regains
//!   capacity at a known time. With no known regain time, the ALERT stays.
//!
//! The rule reads the readings the decision already has and the settings;
//! it reads no clock and does no I/O.

use super::super::decide::{Decision, Measured, Reason, target};
use super::super::settings::Settings;

/// Whether any plan login, the live one included, is room for the overflow
/// rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Rooms {
    /// One is eligible (`target::fit`) and below `--session-at`
    /// (`target::room_below_at`): it holds every per-token tier.
    pub below_at: bool,
    /// One is eligible and at or above `--session-at`: it holds the API-key
    /// tier only.
    pub near: bool,
}

/// [`Rooms`] for the live login `live` and the plan candidates `plan`.
pub(super) fn rooms(s: &Settings, live: &Measured, plan: &[Measured]) -> Rooms {
    let all = || std::iter::once(live).chain(plan);
    let below_at = all().any(|c| below_thresholds(s, c));
    let eligible = all().any(|c| fits(s, c));
    Rooms {
        below_at,
        near: eligible && !below_at,
    }
}

pub(super) fn fits(s: &Settings, c: &Measured) -> bool {
    !c.windows.model_week_reached(s.week_at) && target::fit(c, s.target_week_max).is_ok()
}

pub(super) fn below_thresholds(s: &Settings, c: &Measured) -> bool {
    !c.windows.model_week_reached(s.week_at) && target::room_below_at(c, s)
}

/// Eligible plan targets below the session and per-model thresholds.
pub(super) fn room(s: &Settings, targets: &[Measured]) -> Vec<Measured> {
    targets
        .iter()
        .filter(|c| below_thresholds(s, c))
        .cloned()
        .collect()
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
/// eligible plan login, which is then at or above `--session-at`. `None`
/// when no plan login is eligible at all.
pub(super) fn last_way_off(s: &Settings, targets: &[Measured]) -> Option<Decision> {
    target::ranked(s, targets, 0)
        .first()
        .map(|(to, _)| Decision::Swap {
            to: (*to).clone(),
            reason: Reason::OverflowOut,
        })
}

/// Issue #3568: the way off a credit login that cannot spend when no credit
/// login can take the work: [`last_way_off`], else [`first_to_regain`].
pub(super) fn way_off_blocked(s: &Settings, targets: &[Measured]) -> Option<Decision> {
    last_way_off(s, targets).or_else(|| first_to_regain(s, targets))
}

/// Issue #3568: the way off a credit login that cannot spend when
/// [`last_way_off`] finds no eligible plan login: the plan login of `targets`
/// that regains capacity first (`capacity::regains`). Logins with no known
/// regain time, a blocked one included, are left out, and a tie goes to the
/// first in `targets`. `None` when no regain time is known.
pub(super) fn first_to_regain(s: &Settings, targets: &[Measured]) -> Option<Decision> {
    targets
        .iter()
        .filter_map(|c| super::capacity::regains(s, &c.reading, &c.windows).map(|t| (t, c)))
        .min_by_key(|(t, _)| *t)
        .map(|(_, c)| Decision::Swap {
            to: c.name.clone(),
            reason: Reason::OverflowOut,
        })
}

#[cfg(test)]
#[path = "tests_issue_3538_threshold.rs"]
mod tests_issue_3538_threshold;
