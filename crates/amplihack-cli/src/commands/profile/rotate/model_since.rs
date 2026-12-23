//! Issue #4031: the peaks and the model figures that a decision leaves out
//! for a login whose allowance was reset in the middle of a window. The rule
//! is `reset_seen.rs`'s; this applies it to the readings of one cycle.

use super::super::super::cycle::Ctx;
use super::super::super::decide::Probed;
use super::super::super::decide::target_seen::Extra;
use super::super::super::ledger::RotateLedger;
use super::super::super::ledger::high_water::reset_seen::{self, Read};
use super::super::super::ledger::model_limit::ModelLimits;
use super::super::Measurement;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeMap;

/// Issue #4031: when a login's model figures start to count, by login, for
/// those whose allowance was reset in mid-window.
pub(in crate::commands::profile::rotate) type Cuts = BTreeMap<ProfileName, i64>;

/// Issue #4031: takes the peaks that a reset ended out of `ledger`, the copy
/// a decision made at `t` on `probes` reads ([`reset_seen::lift`]).
pub(in crate::commands::profile::rotate) fn lift<'a>(
    ctx: &Ctx,
    ledger: &mut Option<RotateLedger>,
    probes: impl Iterator<Item = (&'a ProfileName, &'a Probed)>,
    (at, extra): (i64, &Extra),
    t: i64,
) -> Cuts {
    let Some(l) = ledger else {
        return Cuts::new();
    };
    let rechecked = extra.rechecked.as_ref();
    let read = Read { at, rechecked };
    let mut cut = |n, p| reset_seen::lift(&ctx.stored.lows, l, (n, p), read, t);
    probes
        .filter_map(|(n, p)| Some((n.clone(), cut(n, p)?)))
        .collect()
}

/// `windows` without those observed before `cut`; `at` dates an undated one.
pub(super) fn since(windows: &[UsageWindow], at: i64, cut: Option<i64>) -> Vec<UsageWindow> {
    let counts = |w: &&UsageWindow| cut.is_none_or(|cut| w.observed_at.unwrap_or(at) >= cut);
    windows.iter().filter(counts).cloned().collect()
}

/// Issue #4031: [`lift`] for one reading of the cycle `m`.
pub(super) fn cut_of(
    ctx: &Ctx,
    ledger: &mut Result<Option<RotateLedger>, ProfileError>,
    named: (&ProfileName, &Probed),
    m: &Measurement,
    now: i64,
) -> Option<i64> {
    let ledger = ledger.as_mut().ok()?;
    let cycle = (m.measured_at, &m.seen.extra);
    lift(ctx, ledger, std::iter::once(named), cycle, now).remove(named.0)
}

/// The records of a ledger load; none when it is missing or unreadable.
pub(super) fn limits_of(ledger: &Result<Option<RotateLedger>, ProfileError>) -> ModelLimits {
    match ledger {
        Ok(Some(l)) => l.model_limits.clone(),
        _ => ModelLimits::default(),
    }
}
