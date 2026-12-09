//! Issue #2820's recovery needs the target's per-model weeks: whether they
//! are known for its current week (issue #3347), and whether one reaches
//! `--week-at`. Split from `fresh_reread.rs`.

use super::super::super::cycle::Ctx;
use super::super::super::decide::last_good::LastGood;
use super::super::super::decide::{Probed, Reading};
use super::super::super::observe::Measurement;
use super::super::super::observe::model_evidence;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;

/// What the per-model weeks known for a target say about issue #2820's
/// recovery: whether they are known for its current week, and whether one
/// reaches `--week-at`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) struct ModelWeeks {
    /// The target's per-model weeks of its current week are known (issue
    /// #3347): one is in its stored reading, or in its probe with a reset
    /// still to come and not observed after `now`. Issue #3707: or its probe
    /// is a reading the rotator made that reported none, so none is spent.
    /// Issue #3724: or its probe read nothing in this cycle, and the reading
    /// the watch kept of it is a reading the rotator made that reported
    /// none, taken no earlier than the reading the decision used.
    pub known: bool,
    /// A per-model week in its probe or stored reading reaches `--week-at`.
    pub full: bool,
    /// Issue #3724: the reading the decision used for the target shows more
    /// session or week use than the live login's reading
    /// ([`above_live`]). Always false from [`model_weeks`]; set by
    /// `super::unread_weeks`.
    pub above_live: bool,
}

impl ModelWeeks {
    /// Whether these weeks let the target be taken without a fresh reading:
    /// they are known, none reaches `--week-at`, and the reading shows no
    /// more use than the live login's.
    pub fn allow_unread(&self) -> bool {
        self.known && !self.full && !self.above_live
    }
}

/// The per-model weeks from the probe and the cycle's verified stored reading.
/// Recovery after a failed probe (#2820) uses the stored windows because the
/// probe has none. An applicable stored week must still be open.
///
/// Issue #3724: a probe that read nothing has no windows, so the #3707 rule
/// cannot apply to it. For such a probe, the weeks are also known when the
/// reading the watch kept of the target (`Ctx::stored`) is one the rotator
/// made, with figures and no per-model week, taken no later than `now` and
/// no earlier than `used_at`, the time of the reading the decision used
/// ([`super::taken_at`]). When a newer reading of the target is held, no
/// last good reading is substituted for it (issue #3105), so in practice
/// the kept reading qualifies only when it is the reading the decision
/// used. A login at 0% of its week reports no per-model week, and nothing
/// is stored for it, so without this rule its recent reading never stood
/// for it. `full` is
/// unchanged: a stored per-model week or a model-limit record at or above
/// `--week-at` still rejects the target. The one-shot `rotate` keeps no
/// reading.
pub(in crate::commands::profile::rotate) fn model_weeks(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    p: &Probed,
    used_at: Option<i64>,
    now: i64,
) -> ModelWeeks {
    let threshold = f64::from(ctx.settings.week_at);
    let current = |w: &UsageWindow| {
        w.resets_at.is_some_and(|r| r > now) && w.observed_at.is_none_or(|at| at <= now)
    };
    let unread = p.reading == Reading::Failed || p.unknown || p.still_running;
    // Issue #3707: a reading the rotator made, not the status line's stored
    // one, which may predate per-model weeks (#3347), and that reported none.
    let none = !unread && !p.passive && p.windows.model_account.is_none();
    let stored;
    let models: &[UsageWindow] = if unread {
        stored = model_evidence::stored_for(ctx, m, to);
        &stored
    } else {
        &p.windows.week_models
    };
    let kept_none = unread && kept_none(ctx, to, used_at, now);
    ModelWeeks {
        known: ((none || kept_none) && models.is_empty()) || models.iter().any(current),
        full: models.iter().any(|w| {
            (current(w) || (!unread && w.resets_at.is_none())) && w.used_percentage >= threshold
        }),
        above_live: false,
    }
}

/// Issue #3724: the reading the watch kept of `to` is one the rotator made
/// (not the status line's), with figures and no per-model week (the #3707
/// rule), taken no later than `now` and no earlier than `used_at`.
fn kept_none(ctx: &Ctx, to: &ProfileName, used_at: Option<i64>, now: i64) -> bool {
    let Some((at, p)) = ctx.stored.kept(to) else {
        return false;
    };
    let w = &p.windows;
    let figures = w.session.is_some() || w.week.is_some();
    let none = w.model_account.is_none() && w.week_models.is_empty();
    let dated = at <= now && used_at.is_some_and(|used| used <= at);
    !p.passive && !p.carried && figures && none && dated
}

/// Issue #3724: whether the reading the decision used for the target (its
/// last good reading `sub` standing in for a failed probe, else its probe
/// `p`) shows more session or week use than the live login's reading
/// `live`. An unconfirmed swap never takes such a target: the decision is
/// made again without it, and the cycle stays when no target is lower.
///
/// The live login's figures are its probe's when that measured it. When the
/// live read failed too, they are the live login's last good reading
/// (`Extra::live_last_good`: the watch's held reading or its usage-history
/// point, at most `LAST_GOOD_MAX_AGE_SECS` old). A failed live reading
/// under a substituted outlook gives a due `projected` swap
/// (`live_outlook::map_reason`), so this case is reached when every reading
/// of the cycle fails.
///
/// The comparison applies only while the live login can run: it has no
/// standing recorded block (`Seen::live_blocked`). A blocked or exhausted
/// live login has no room to keep, and a live login with neither a measured
/// reading nor a last good one gives nothing to compare.
pub(super) fn above_live(
    m: &Measurement,
    live: &Probed,
    sub: Option<&LastGood>,
    p: &Probed,
) -> bool {
    // Issue #3728: nor while it is a blocked credit login. Issue #3736: a
    // credit login at a threshold can still run, so it is compared.
    if m.seen.live_blocked.is_some() || m.seen.live_spent {
        return false;
    }
    let live_reading = match live.reading {
        Reading::Measured { .. } => live.reading,
        Reading::Exhausted { .. } => return false,
        Reading::Failed => match &m.seen.extra.live_last_good {
            Some(lg) => lg.reading,
            None => return false,
        },
    };
    let Reading::Measured {
        session: ls,
        week: lw,
    } = live_reading
    else {
        return false;
    };
    match sub.map_or(&p.reading, |lg| &lg.reading) {
        Reading::Measured { session, week } => *session > ls || *week > lw,
        Reading::Exhausted { .. } => true,
        Reading::Failed => false,
    }
}
