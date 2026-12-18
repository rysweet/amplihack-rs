//! Sign-in lifetime preference after the existing target rules qualify a
//! login. Unknown ends remain fallback candidates; elapsed ends are excluded
//! before ranking. A known future end is preferred, with later ends first.
//! Equal preferences retain
//! the existing capacity ranking and deterministic name order.

use super::decide::{Decision, Measured, target};
use super::observe::Snap;
use super::overflow::{OverflowInput, Verdict, decide_restricted};
use super::settings::Settings;
use crate::commands::profile::name::ProfileName;

/// The usable end of this login, never an elapsed reported end.
pub(super) fn end(snap: &Snap, name: &ProfileName, now: i64) -> Option<i64> {
    snap.sign_in_ends
        .get(name.as_str())
        .copied()
        .filter(|e| *e > now)
}

/// The end the lifetime preference ranks by (issue #3977). A known end
/// beyond `--sign-in-end-alert-days` is no concern yet, so every such end
/// counts as the same, and room decides between those logins. Only an end
/// inside the alert days ranks a login below one that lasts longer.
///
/// `--sign-in-end-alert-days 0` turns off only the ALERT the setting sets,
/// so it leaves the ranking as it was before this cap: a later known end
/// first, whatever its distance. Capping at `now` would make every known
/// end tie.
pub(super) fn ranked_end(snap: &Snap, s: &Settings, name: &ProfileName, now: i64) -> Option<i64> {
    const DAY: i64 = 86_400;
    let known = end(snap, name, now);
    if s.sign_in_end_alert_days == 0 {
        return known;
    }
    let days = i64::try_from(s.sign_in_end_alert_days).unwrap_or(i64::MAX);
    let far = now.saturating_add(days.saturating_mul(DAY));
    known.map(|e| e.min(far))
}

/// Whether `candidates` mark `name` as live in another rotator (#3157).
fn elsewhere(candidates: &[Measured], name: &ProfileName) -> bool {
    candidates
        .iter()
        .any(|c| &c.name == name && c.live_elsewhere)
}

/// Whether a login of `names` that no other rotator records as live has
/// room in the ranking's meaning (`Measured::with_room`, #3157). Only then do
/// the logins live elsewhere go after the others; with none, they keep
/// their place, as `target::order` gives them.
fn free_with_room<'a>(
    s: &Settings,
    candidates: &[Measured],
    mut names: impl Iterator<Item = &'a ProfileName>,
) -> bool {
    names.any(|n| {
        candidates
            .iter()
            .any(|c| &c.name == n && !c.live_elsewhere && c.with_room(s))
    })
}

/// Keep only the best lifetime among already qualifying targets, after
/// leaving out those live in another rotator while a login live in none
/// has room (#3157). With no known future end, all fallback targets retain
/// their existing ranking.
fn prefer(
    s: &Settings,
    candidates: &[Measured],
    names: &mut Vec<ProfileName>,
    end: impl Fn(&ProfileName) -> Option<i64>,
) {
    if free_with_room(s, candidates, names.iter()) {
        names.retain(|n| !elsewhere(candidates, n));
    }
    if let Some(best) = names.iter().filter_map(&end).max() {
        names.retain(|n| end(n) == Some(best));
    }
}

/// Apply lifetime to the plan targets in the selected organisation pool.
/// `allowed` already passed each target's capacity, session, hold and block
/// rules. First decide on the whole pool so billing and overflow precedence
/// remain intact; preference applies only when that decision moves to plan.
pub(super) fn decide(snap: &Snap, input: &OverflowInput<'_>, allowed: &[ProfileName]) -> Verdict {
    let verdict = decide_restricted(input, Some(allowed));
    let paid = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
    // Issue #3860: a move onto a login above the ceiling takes the one with
    // the most room, so no lifetime preference applies to it.
    if !matches!(&verdict.decision, Decision::Swap { to, .. } if !paid(to))
        || verdict.above_ceiling.is_some()
    {
        return verdict;
    }
    let mut plan: Vec<ProfileName> = allowed.iter().filter(|n| !paid(n)).cloned().collect();
    let end_of = |n: &ProfileName| ranked_end(snap, input.settings, n, input.now);
    prefer(input.settings, input.candidates, &mut plan, end_of);
    let preferred = decide_restricted(input, Some(&plan));
    // Restricting a pool must never turn a plan preference into an ALERT or
    // a billed move. Keep the original verdict if a shared rule prevents it.
    if matches!(&preferred.decision, Decision::Swap { to, .. } if !paid(to)) {
        preferred
    } else {
        verdict
    }
}

/// Rank the already eligible plan pool for a proactive sign-in-end move.
/// The capacity floor still applies before lifetime preference.
pub(super) fn ranked<'a>(
    snap: &Snap,
    s: &Settings,
    candidates: &'a [Measured],
    floor: u16,
    now: i64,
) -> Vec<(&'a ProfileName, u8)> {
    let mut ranked = target::ranked(s, candidates, floor);
    by_lifetime(s, candidates, &mut ranked, |n| ranked_end(snap, s, n, now));
    ranked
}

/// The lifetime order of [`ranked`]: a login live in another rotator after
/// the others while a login live in none has room (#3157), then the later
/// known end first; a stable sort keeps `target::ranked`'s order otherwise.
fn by_lifetime(
    s: &Settings,
    candidates: &[Measured],
    ranked: &mut [(&ProfileName, u8)],
    end: impl Fn(&ProfileName) -> Option<i64>,
) {
    let demote = free_with_room(s, candidates, ranked.iter().map(|(n, _)| *n));
    ranked.sort_by_key(|(n, _)| {
        (
            demote && elsewhere(candidates, n),
            std::cmp::Reverse(end(n)),
        )
    });
}

#[cfg(test)]
#[path = "tests_issue_3157_lifetime.rs"]
mod tests_issue_3157_lifetime;
