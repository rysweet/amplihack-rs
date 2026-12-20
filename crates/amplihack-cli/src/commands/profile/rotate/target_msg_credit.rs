//! Credit context on target-choice lines (issue #3601). A credit login with
//! a running session is not a target, and these lines show which credit
//! logins a session kept out. Credit availability on a fallback comes from
//! the overflow decision, including eligibility and the logins with no room
//! this cycle.

use super::super::Reason;
use super::{KEY_CREDIT_SESSION, Line, NO_CAPACITY, ProfileName, Seen, Settings, Snap, counts};

/// `; credit logins unavailable (link not possible): <profiles>`, or nothing
/// when no session runs on a credit login.
pub(super) fn suffix(snap: &Snap) -> String {
    let occupied = snap.credit_sessions();
    if occupied.is_empty() {
        return String::new();
    }
    format!("; credit logins unavailable (link not possible): {occupied}")
}

/// The ALERT written in place of the no-target line when a session runs on
/// a credit login; `None` when none does.
pub(super) fn session_alert(snap: &Snap, name: &str, seen: &Seen) -> Option<Line> {
    let occupied = snap.credit_sessions();
    if occupied.is_empty() {
        return None;
    }
    let (counts, _) = counts(seen);
    Some(Line {
        kind: NO_CAPACITY,
        key_kind: KEY_CREDIT_SESSION,
        text: format!(
            "ALERT: credit logins unavailable (link not possible): {occupied}; staying on {name} (candidates: {counts})"
        ),
        stay: false,
    })
}

/// The ending of a swap onto a plan login at or above `--session-at`, off a
/// live login with a limit event this cycle or out of overflow: whether a credit
/// login was usable, then [`suffix`]. Issue #3728,
/// point 12: a move onto a credit login at or above `--session-at` says that
/// no login below it had room. Nothing for any other swap.
pub(super) fn fallback(
    (seen, snap, settings): (&Seen, &Snap, &Settings),
    to: &ProfileName,
    session: Option<f64>,
    reason: Reason,
) -> String {
    let past = session.is_some_and(|v| v >= f64::from(settings.session_at));
    let plan = seen.logins.contains_key(to);
    if past && !plan && matches!(reason, Reason::OverflowIn | Reason::OverflowOut) {
        return "; no login below --session-at had room; credit target at or above --session-at"
            .to_string();
    }
    let near = plan && past && (seen.live_limited.is_some() || reason == Reason::OverflowOut);
    if !near {
        return String::new();
    }
    let cause = if seen.credit_available {
        "credit move deferred by overflow policy"
    } else {
        "no credit login was usable"
    };
    format!("; {cause}; plan target at or above --session-at") + &suffix(snap)
}
