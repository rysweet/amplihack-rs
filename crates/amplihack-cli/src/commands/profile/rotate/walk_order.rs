//! Issue #3728, point 7: the order a watch cycle's walk reads the
//! candidates in (`walk_read.rs`). It is the one the decision ranks targets
//! in, on the readings the watch kept (`Stored`):
//!
//! 1. plan logins whose kept reading states a window, per-model weeks
//!    included, that has reset since, in name order: their use has started
//!    again, so they are read first;
//! 2. plan logins whose kept reading still stands (`Stored::usable`, kept
//!    under the login's account) and shows room below the lines
//!    (`fresh::post::below`), most room first by the one ranking
//!    (`target::ranked`), name order breaking ties;
//! 3. plan logins with no such reading (never read by this watch, every read
//!    failed, or logged in again under another account), then those whose
//!    kept reading stands without room below the lines, in name order;
//! 4. credit logins by tier.
//!
//! Issue #3157: within (1), (3) and the logins of (3) without room, "name
//! order" puts a login another rotator records as live (`shared_live`)
//! after every other login of that part, and (2) ranks it with that record,
//! as the decision does. So a walk that stops at its first confirmed
//! candidate, when the move is not due, reads an equal login live nowhere
//! else first and takes it.
//!
//! A plan login whose kept reading shows its session at or above
//! `--session-at`, or a week spent, until a stated reset is not read at all
//! (`spent_read`): until that reset no read can show it below the lines.
//!
//! Within one window use only rises, so the first candidate of (2) whose
//! read shows room is the one a cycle that read every login would rank
//! first, unless a login of (3) has more, or a login's room fell below
//! another's since its kept reading. A login the watch has never read is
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
    let (mut reset, mut room, mut unknown, mut without) = (vec![], vec![], vec![], vec![]);
    for name in plan {
        let same = snap.measured_account(&name).is_some_and(|a| {
            let kept = ctx.stored.accounts.get(&name);
            kept.is_some_and(|old| old.same(a))
        });
        let kept = ctx.stored.kept(&name).filter(|_| same);
        if kept.is_some_and(|(_, p)| reset_since(p, at)) {
            reset.push(name);
            continue;
        }
        let standing = kept.and_then(|_| ctx.stored.usable(&name, at, i64::MAX));
        match standing.filter(|p| models_belong(ctx, snap, &name, p)) {
            Some(p) if fresh::post::below(s, &name, &p) => {
                room.push(Measured::new(name, &p).elsewhere(elsewhere));
            }
            Some(_) => without.push(name),
            None => unknown.push(name),
        }
    }
    let ranked = target::ranked(s, &room, 0)
        .into_iter()
        .map(|(n, _)| n.clone());
    let ranked: Vec<ProfileName> = ranked.collect();
    let (reset, unknown, without) = (
        last_elsewhere(reset, elsewhere),
        last_elsewhere(unknown, elsewhere),
        last_elsewhere(without, elsewhere),
    );
    let mut plan: Vec<ProfileName> = reset
        .into_iter()
        .chain(ranked)
        .chain(unknown)
        .chain(without)
        .collect();
    // A watch can stop at its first qualifying target. Read the known
    // longest-lived logins first even before it has kept usage readings.
    // Equal lifetimes keep the established traversal and capacity order.
    plan.sort_by_key(|n| {
        std::cmp::Reverse(crate::commands::profile::rotate::target_lifetime::end(
            snap, n, at,
        ))
    });
    plan.extend(credit);
    plan
}

/// `names`, in their order, with those in `elsewhere` moved after the rest.
fn last_elsewhere(names: Vec<ProfileName>, elsewhere: &BTreeSet<ProfileName>) -> Vec<ProfileName> {
    let (later, first): (Vec<_>, Vec<_>) = names.into_iter().partition(|n| elsewhere.contains(n));
    first.into_iter().chain(later).collect()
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
