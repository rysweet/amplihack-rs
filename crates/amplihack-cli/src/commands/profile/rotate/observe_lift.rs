//! The recorded blocks that this cycle's readings or accepted calls end
//! before any rule of the decision reads the blocks (moved from
//! `observe_decide.rs` for the line budget). The ledger is changed in memory
//! only; the cycle removes the same blocks under the lock
//! (`window_reset::lift_locked`).
//!
//! Issue #3994: a step's block that states a model leaves a record of a
//! limit on that model when it ends (`block_model`), and the record is
//! presented in that login's probe at once, so this cycle decides on it.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::ledger::RotateLedger;
use crate::commands::profile::rotate::ledger::model_limit;
use crate::commands::profile::rotate::observe::Snap;
use crate::commands::profile::rotate::settings::HostModels;
use crate::commands::profile::rotate::spend_blocks::block_model;
use crate::commands::profile::rotate::spend_blocks::call_check::lift_accepted;
use crate::commands::profile::rotate::spend_blocks::window_reset::{
    credit_logins, lift, lift_contradicted, lift_plan, readings,
};
use std::collections::BTreeMap;

/// Ends, in `l`, each block that a reading of this cycle (`probe` for the
/// live login, `probes` for the others, taken at `measured_at`) or a call
/// accepted this cycle (`accepted`) shows has ended, at `t`. Issue #3994:
/// a record an ended block leaves is presented in its login's probe, as the
/// host's `models` count it (#3818).
pub(super) fn lift_ended(
    l: &mut RotateLedger,
    snap: &Snap,
    (probe, probes): (&mut Probed, &mut [(ProfileName, Probed)]),
    accepted: &BTreeMap<ProfileName, i64>,
    (measured_at, t, models): (i64, i64, HostModels),
) {
    let before = l.overflow_blocked.clone();
    lift_read(l, snap, (probe, probes), (measured_at, t));
    let left = block_model::convert(l, &before, t);
    let counted = l.model_limits.counted(models);
    let live = snap.measured_live();
    for (name, _, _) in &left {
        let p = match live == Some(name) {
            true => Some(&mut *probe),
            false => probes.iter_mut().find(|(n, _)| n == name).map(|(_, p)| p),
        };
        if let Some(p) = p {
            model_limit::apply(p, &counted, name, t);
        }
    }
    // Issue #3568: a step's block on a credit login whose call was accepted.
    let credit = credit_logins(snap);
    lift_accepted(&mut l.overflow_blocked, accepted, &credit, t);
}

/// The blocks this cycle's readings end (issues #3505, #3277, #3537).
fn lift_read(
    l: &mut RotateLedger,
    snap: &Snap,
    (probe, probes): (&Probed, &[(ProfileName, Probed)]),
    (measured_at, t): (i64, i64),
) {
    let live = snap.measured_live();
    // Issue #3505: a session or week block that a reading shows has reset.
    lift(
        &mut l.overflow_blocked,
        readings(live, probe, probes),
        measured_at,
        t,
    );
    // Issue #3277: a step's spend or credit block on a credit login that a
    // reading of this cycle shows has room in both windows.
    let credit = credit_logins(snap);
    let on = l.live.clone().zip(l.since);
    let on = on.as_ref().map(|(n, at)| (n.as_str(), *at));
    let read = readings(live, probe, probes);
    lift_contradicted(&mut l.overflow_blocked, read, &credit, on, measured_at, t);
    // Issue #3537: a step's block on a plan login with room in both.
    let read = readings(live, probe, probes);
    let blocks = (&mut l.overflow_blocked, &l.model_limits);
    lift_plan(blocks, read, &credit, measured_at, t);
}
