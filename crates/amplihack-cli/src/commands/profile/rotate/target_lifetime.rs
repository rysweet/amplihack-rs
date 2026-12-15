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

/// Whether `candidates` mark `name` as live in another rotator (#3157).
fn elsewhere(candidates: &[Measured], name: &ProfileName) -> bool {
    candidates
        .iter()
        .any(|c| &c.name == name && c.live_elsewhere)
}

/// Keep only the best lifetime among already qualifying targets, after
/// leaving out those live in another rotator while any other qualifies
/// (#3157). With no known future end, all fallback targets retain their
/// existing ranking.
fn prefer(snap: &Snap, candidates: &[Measured], names: &mut Vec<ProfileName>, now: i64) {
    if names.iter().any(|n| !elsewhere(candidates, n)) {
        names.retain(|n| !elsewhere(candidates, n));
    }
    if let Some(best) = names.iter().filter_map(|n| end(snap, n, now)).max() {
        names.retain(|n| end(snap, n, now) == Some(best));
    }
}

/// Apply lifetime to the plan targets in the selected organisation pool.
/// `allowed` already passed each target's capacity, session, hold and block
/// rules. First decide on the whole pool so billing and overflow precedence
/// remain intact; preference applies only when that decision moves to plan.
pub(super) fn decide(snap: &Snap, input: &OverflowInput<'_>, allowed: &[ProfileName]) -> Verdict {
    let verdict = decide_restricted(input, Some(allowed));
    let paid = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
    if !matches!(&verdict.decision, Decision::Swap { to, .. } if !paid(to)) {
        return verdict;
    }
    let mut plan: Vec<ProfileName> = allowed.iter().filter(|n| !paid(n)).cloned().collect();
    prefer(snap, input.candidates, &mut plan, input.now);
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
    ranked.sort_by_key(|(n, _)| {
        (
            elsewhere(candidates, n),
            std::cmp::Reverse(end(snap, n, now)),
        )
    });
    ranked
}
