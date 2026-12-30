//! Issue #3728, point 7: the order a watch cycle's walk reads the
//! candidates in (`walk_read.rs`). It is the one the decision ranks targets
//! in, on the readings the watch kept (`Stored`):
//!
//! 1. plan logins whose kept reading states a window, per-model weeks
//!    included, that has reset since: their use has started again, so they
//!    are read first. The earliest future all-models renewal comes first,
//!    rounded to the nearest hour, with missing and elapsed ends last
//!    (#4158). Ties go by lower all-models use (0 if that week reset,
//!    last if unknown), then by name (#3977);
//! 2. plan logins whose kept reading still stands (`Stored::usable`, kept
//!    under the login's account) and shows room below the lines
//!    (`fresh::post::below`), by the same session projection, renewal hour and room ranking
//!    (`target::ranked`), name order breaking ties;
//! 3. plan logins with no such reading (never read by this watch, every read
//!    failed, or logged in again under another account), then those whose
//!    kept reading stands without room below the lines, in name order;
//! 4. credit logins by tier.
//!
//! Issue #3157: a plan login another rotator records as live
//! (`shared_live`) is read after every other plan login, those of (3)
//! without room included, in the same order among themselves. So a walk
//! that stops at its first confirmed candidate, when the move is not due,
//! takes a login live in another rotator only when no other plan login it
//! reads has room, as the decision ranks it (`target::order`).
//!
//! A plan login whose kept reading shows its session at or above
//! `--session-at`, or a week spent, until a stated reset is not in the order
//! (`spent_read`). One such login a cycle is read first (`walk_recheck`).
//!
//! Use rises within a window, so the first candidate of (2) whose read shows
//! room is the one a cycle that read every login would rank first, unless a
//! login of (3) ranks higher, a new reading changes the order, or an
//! allowance was reset since (issue #4031). A login the watch has never read is
//! read only when the walk reaches it, so a watch that has just started
//! takes the first login with room in name order, and `--dry-run`, which
//! reads every login, can name another target in that case.

use super::super::models_belong;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::{Measured, Probed, target};
use crate::commands::profile::rotate::fresh;
use crate::commands::profile::rotate::observe::Snap;
use std::collections::BTreeSet;

/// The candidate order of the module documentation, from the readings the
/// watch kept at `at`, with `elsewhere` the logins other rotators record as
/// live (issue #3157).
pub(super) fn order(
    ctx: &Ctx,
    snap: &Snap,
    to_read: Vec<ProfileName>,
    at: i64,
    elsewhere: &BTreeSet<ProfileName>,
) -> Vec<ProfileName> {
    let overflow = snap.decision_overflow();
    let tier = |n: &ProfileName| overflow.iter().find(|e| &e.name == n).map(|e| e.tier);
    let (mut credit, mut plan): (Vec<_>, Vec<_>) =
        to_read.into_iter().partition(|n| tier(n).is_some());
    credit.sort_by_key(|n| tier(n));
    plan.sort();
    let s = &ctx.settings;
    let rise = ctx.live_series.session_rise(snap.measured_live(), s);
    let (mut reset, mut room, mut unknown, mut without) = (vec![], vec![], vec![], vec![]);
    for name in plan {
        let same = snap.measured_account(&name).is_some_and(|a| {
            let kept = ctx.stored.accounts.get(&name);
            kept.is_some_and(|old| old.same(a))
        });
        let kept = ctx.stored.kept(&name).filter(|_| same);
        if let Some((_, p)) = kept.filter(|(_, p)| reset_since(&p.for_models(s.models), at)) {
            // A reset invalidates the old room estimate, but a session or
            // model reset can leave the all-models week end intact.
            let hour = target::future_week_hour(p.windows.week, at);
            reset.push((hour, week_known(p, at), name));
            continue;
        }
        let standing = kept.and_then(|_| ctx.stored.usable(&name, at, i64::MAX));
        match standing
            .as_ref()
            .filter(|p| models_belong(ctx, snap, &name, p))
            .map(|p| p.for_models(s.models))
        {
            Some(p) if fresh::post::below(s, &name, &p) => {
                room.push(
                    Measured::new(name, &p)
                        .elsewhere(elsewhere)
                        .with_rise(s, rise),
                );
            }
            Some(_) => without.push(name),
            None => unknown.push(name),
        }
    }
    let ranked = target::ranked(s, &room, 0, at)
        .into_iter()
        .map(|(n, _)| n.clone());
    let ranked: Vec<ProfileName> = ranked.collect();
    // `plan` is in name order and the sort is stable, so name breaks ties.
    reset.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let mut plan: Vec<ProfileName> = reset
        .into_iter()
        .map(|(_, _, n)| n)
        .chain(ranked)
        .chain(unknown)
        .chain(without)
        .collect();
    // A watch can stop at its first qualifying target. Read the known
    // longest-lived logins first even before it has kept usage readings.
    // Equal lifetimes keep the established traversal and capacity order.
    // Issue #3157: a login live in another rotator comes after all others.
    plan.sort_by_key(|n| {
        let end = crate::commands::profile::rotate::target_lifetime::ranked_end(snap, s, n, at);
        (elsewhere.contains(n), std::cmp::Reverse(end))
    });
    plan.extend(credit);
    plan
}

/// The all-models week the kept reading `p` showed, as group (1) orders
/// it: 0 when that week has reset by `at`, and above any reading when `p`
/// shows no week.
fn week_known(p: &Probed, at: i64) -> f64 {
    match &p.windows.week {
        Some(w) if w.resets_at.is_some_and(|r| r <= at) => 0.0,
        Some(w) => w.used,
        None => f64::INFINITY,
    }
}

/// Whether the kept reading `p` states a session, all-models or per-model
/// week window that has reset by `at`.
fn reset_since(p: &Probed, at: i64) -> bool {
    let w = &p.windows;
    let passed = |r: Option<i64>| r.is_some_and(|r| r <= at);
    let windows = [&w.session, &w.week].into_iter().flatten();
    windows.into_iter().any(|w| passed(w.resets_at))
        || w.week_models.iter().any(|m| passed(m.resets_at))
}

/// In a cycle woken by an event, the candidates of `order` whose kept
/// reading stands within `--interval` are taken from it (issue #2909); the
/// others are read. In order, each part.
pub(super) fn event_split(
    ctx: &Ctx,
    snap: &Snap,
    order: Vec<ProfileName>,
    at: i64,
) -> (Vec<ProfileName>, Vec<(ProfileName, Probed)>) {
    if !ctx.event {
        return (order, Vec::new());
    }
    let max_age = i64::try_from(ctx.settings.interval).unwrap_or(i64::MAX);
    let (mut to_read, mut stored) = ctx.stored.split(&order, at, max_age);
    stored.retain(|(name, p)| {
        let same = models_belong(ctx, snap, name, p);
        if !same {
            to_read.push(name.clone());
        }
        same
    });
    let to_read = order.into_iter().filter(|n| to_read.contains(n)).collect();
    (to_read, stored)
}
