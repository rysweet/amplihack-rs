//! Issue #3768: a move onto a credit login passes over one whose record
//! names a model a step is waiting on, when another credit login has none.
//!
//! A step that met a limit on one model on a credit login waits, and the
//! login's record (`model_limit`, with `credit` set) says it has no room for
//! that model until the stated reset. When the cycle's decision is a move
//! onto a credit login holding a standing record for a model that a running
//! step is waiting on (`model_wait::waited`), the cycle decides once more,
//! on the same readings, with every credit login holding such a record in
//! `Extra::model_avoided`, which the decision counts as it counts
//! `Extra::declined`. When that decision is a move onto a credit login, the
//! cycle takes it, and the set stays in its `Extra`, so the revalidation
//! under the lock decides the same way. Otherwise the first decision stands,
//! as it did before: when every usable credit login holds a record, the
//! target is chosen as before.
//!
//! This runs just before `credit_entry::check`, so the login chosen still
//! gets its accepted-call check. Only the choice of credit target changes;
//! when to move, plan logins and messages that name no model are as before.

use super::super::cycle::Ctx;
use super::super::decide::Decision;
use super::super::fresh::{self, Reread};
use super::super::observe::{Measurement, Snap, decide_with};
use super::model_check;
use super::model_wait;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use std::collections::BTreeSet;

/// The credit login `m` moves to: an entry of `snap`'s decision order whose
/// tier is not the API key's, as `decide_with` counts it.
pub(in crate::commands::profile::rotate) fn credit_move<'a>(
    snap: &Snap,
    m: &'a Measurement,
) -> Option<&'a ProfileName> {
    let Decision::Swap { to, .. } = &m.decision else {
        return None;
    };
    credit_logins(snap).contains(to).then_some(to)
}

fn credit_logins(snap: &Snap) -> BTreeSet<ProfileName> {
    snap.decision_overflow()
        .into_iter()
        .filter(|e| e.tier != PLATFORM_TIER)
        .map(|e| e.name)
        .collect()
}

/// The credit logins of `snap` holding a standing record of a limit on a
/// model a running step waits on, read from the ledger the decision reads.
/// Empty when no step waits or the ledger cannot be read.
fn held(ctx: &Ctx, snap: &Snap, m: &Measurement) -> BTreeSet<ProfileName> {
    let waited = model_wait::waited(&ctx.rs);
    if waited.is_empty() {
        return BTreeSet::new();
    }
    let Ok(Some(l)) = model_check::load(ctx, &m.seen.extra.model_accepted) else {
        return BTreeSet::new();
    };
    let now = (ctx.now)();
    credit_logins(snap)
        .into_iter()
        .filter(|n| {
            waited.iter().any(|&model| {
                l.model_limits
                    .get(n.as_str(), model)
                    .is_some_and(|r| r.stands(model, now, &[]))
            })
        })
        .collect()
}

/// The decision `m`, or, when it moves onto a credit login holding a record
/// for a waited model, the decision without every such login if that one
/// still moves onto a credit login.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    snap: &Snap,
    m: Measurement,
) -> Result<Measurement, ProfileError> {
    let Some(to) = credit_move(snap, &m) else {
        return Ok(m);
    };
    let Some((probe, probes)) = m.probed.clone() else {
        return Ok(m);
    };
    let avoided = held(ctx, snap, &m);
    if !avoided.contains(to) {
        return Ok(m);
    }
    let mut extra = m.seen.extra.clone();
    extra.model_avoided = avoided;
    let again = decide_with(ctx, snap, probe, probes, m.measured_at, &extra)?;
    let mut again = fresh::gate(ctx, snap, again, Reread::Allowed)?;
    if credit_move(snap, &again).is_none() {
        // Issue #3734: a read the discarded pass had refused stays refused.
        let mut m = m;
        let refused: Vec<_> = again
            .seen
            .extra
            .refusals()
            .map(|(n, l)| (n.clone(), l))
            .collect();
        m.seen.extra.labels.extend(refused);
        return Ok(m);
    }
    again.fresh_lines.splice(0..0, m.fresh_lines);
    Ok(again)
}
