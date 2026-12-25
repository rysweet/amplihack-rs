//! Issue #4031: the peaks and the model figures that a decision leaves out
//! for a login whose allowance was reset in the middle of a window. The rule
//! is `reset_seen.rs`'s; this applies it to the readings of one cycle.

use super::super::super::cycle::Ctx;
use super::super::super::decide::Probed;
use super::super::super::decide::target_seen::Extra;
use super::super::super::ledger::RotateLedger;
use super::super::super::ledger::high_water::reset_seen::{self, Read};
use super::super::Measurement;
use super::Known;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_older::{Figure, above, beyond};
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeMap;

/// Issue #4031: when a login's model figures start to count, by login, for
/// those whose allowance was reset in mid-window.
pub(in crate::commands::profile::rotate) type Cuts = BTreeMap<ProfileName, i64>;

/// Issue #4125: a stored model week.
pub(in crate::commands::profile::rotate) struct StoredWeek {
    /// When it was read.
    pub(in crate::commands::profile::rotate) read: i64,
    used: Figure,
    /// The all-models week stored beside it: the one read with it, or that of
    /// a later answer that did not replace it (issue #4035).
    all: Option<Figure>,
}

impl StoredWeek {
    /// Whether it was read before the login's all-models week fell to `week`:
    /// the one beside it is above `week`, or lower than it can have been read
    /// with. `None` when no week is stored beside it.
    pub(in crate::commands::profile::rotate) fn before(&self, week: Figure) -> Option<bool> {
        let all = self.all?;
        Some(above(Some(all), Some(week)) || beyond(self.used, all))
    }
}

/// Issue #4125: from when a login's model figures count after a direct reading
/// made at `at` showed that its all-models week fell to `week`: from the first
/// of the stored model `weeks` read after the fall, else from `at`. One was,
/// when it is not from before it ([`StoredWeek::before`]) and is later than
/// the last higher week, read at `top_at` or with another model week.
pub(in crate::commands::profile::rotate) fn fallen_since(
    weeks: &[StoredWeek],
    top_at: Option<i64>,
    week: Option<Figure>,
    at: i64,
) -> i64 {
    let of = |before| move |w: &&StoredWeek| week.and_then(|week| w.before(week)) == Some(before);
    let high = weeks.iter().filter(of(true)).map(|w| w.read);
    let high = high.max().max(top_at);
    let after = weeks.iter().filter(of(false)).map(|w| w.read);
    let after = after.filter(|read| high.is_some_and(|high| high < *read));
    after.fold(at, i64::min)
}

impl Known {
    /// Issue #4125: its stored model weeks.
    pub(in crate::commands::profile::rotate) fn weeks(&self) -> Vec<StoredWeek> {
        let all = |w: &UsageWindow| self.all_models.get(&w.label).copied();
        let week = |w: &UsageWindow| {
            Some(StoredWeek {
                read: w.observed_at?,
                used: (w.used_percentage, w.resets_at),
                all: all(w),
            })
        };
        self.stored.iter().filter_map(week).collect()
    }
}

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
    let read = Read { at, extra };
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

/// Issue #4125: takes the model weeks from before `cut` out of `probe` itself: a
/// stored reading comes with the stored model weeks.
pub(super) fn drop_own(probe: &mut Probed, measured_at: i64, cut: Option<i64>) {
    let own = &probe.windows.week_models;
    let counted = since(own, probe.observed_at.unwrap_or(measured_at), cut);
    if counted.len() < own.len() {
        probe.set_model_weeks(counted);
    }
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
