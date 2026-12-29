//! Issue #2211: the figures that stand in for the live reading in the
//! decision, and how they reach it. Pure functions of their arguments: no
//! file, process or clock. The live step (`step` in `live_fresh.rs`) builds
//! the [`Outlook`]; `observe::decide_with` decides on it under
//! organisation affinity (`observe::affinity::outlook`) and puts that
//! through [`with_outlook`]. See "Rotate live reading freshness" in
//! docs/reference/profile-command.md.

use super::super::super::damp::high_use::Evidence;
use super::super::super::decide::{Decision, Probed, Reading, Reason, needs_swap};
use super::super::super::overflow::Verdict;
use super::super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;

/// `session + rate * ahead`, limited to `[0, 100]`. `ahead` is the
/// look-ahead in seconds (`Series::ahead`).
pub fn projected(session: f64, rate: f64, ahead: u64) -> f64 {
    (session + rate * ahead as f64).clamp(0.0, 100.0)
}

/// Whether a last known session figure `last` is near `--session-at`:
/// within `--margin` of it, or, with a rate, reaching it `ahead` seconds
/// on, the look-ahead [`projected`] uses (`Series::ahead`, issue #3962).
///
/// A rate only widens the margin band, never narrows it. The rate comes from
/// the series, and when the reading is frozen the series holds the frozen
/// points: identical figures whose observation time keeps moving give a rate
/// of 0, or dilute an earlier rise. Such a rate says nothing about the login,
/// so it must not turn a figure inside the band into "not near".
pub fn near(last: f64, rate: Option<f64>, s: &Settings, ahead: u64) -> bool {
    let at = f64::from(s.session_at);
    let by_margin = last >= at - f64::from(s.margin);
    let by_rate = rate.is_some_and(|r| last + r * ahead as f64 >= at);
    by_margin || by_rate
}

/// What an [`Outlook`]'s figures rest on. With no outlook the decision runs
/// on the reading as measured, so there is no variant for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Basis {
    /// The session use projected one interval ahead, or, issue #3804, to
    /// the cycle's clock for a reading that repeats after failed re-reads.
    Projected,
    /// The larger of `--session-at` and the last known session use,
    /// standing in for a failed or stale reading near the threshold.
    Substituted,
}

/// The live figures this cycle's decision uses, for live login `name`.
#[derive(Debug, Clone, PartialEq)]
pub struct Outlook {
    pub name: ProfileName,
    pub session: f64,
    pub week: f64,
    pub basis: Basis,
    /// Issue #4036: the least room now a target needs, when these figures do
    /// not say it: the swap is due for the age of the last reading alone
    /// (`stored::Due::floor`). 0 for every other outlook.
    pub floor: u16,
    /// Issue #4043: these figures make the swap due only through a model that
    /// `--overflow-ignores-model-week` names too. With no login to take, the
    /// verdict on the reading as measured stands, so there is no ALERT.
    pub quiet: bool,
    /// Issue #3489: the high-use evidence (#3413) that gave these figures
    /// after a failed live re-read. A swap decided on them ends its line with
    /// it, on every decision of the cycle (`observe::decide_with`). `None`
    /// for every other outlook.
    pub(in crate::commands::profile::rotate) evidence: Option<Evidence>,
    /// Issue #4151: the session use the live login was last known to have in
    /// its open window, when the re-read failed and the probe carries a lower
    /// figure the cycle rejected. `None` for every other outlook.
    pub(in crate::commands::profile::rotate) held: Option<f64>,
}

impl Outlook {
    /// The outlook's figures as a measured reading, for the decision rule.
    pub fn reading(&self) -> Reading {
        Reading::Measured {
            session: self.session.clamp(0.0, 100.0),
            week: self.week,
        }
    }

    /// `probe` with the outlook's figures, for the decision only. A target
    /// must use less of its session than the live login (#1906), so the real
    /// session window is raised to `held`, never lowered (issue #4151).
    pub(in crate::commands::profile::rotate) fn figures(&self, probe: &Probed) -> Probed {
        let mut p = Probed {
            reading: self.reading(),
            ..probe.clone()
        };
        if let (Some(held), Some(w)) = (self.held, p.windows.session.as_mut()) {
            w.used = w.used.max(held);
        }
        p
    }
}

/// The verdict a cycle acts on when an outlook stands in for the live
/// reading `real_reading`, for a live plan login.
///
/// `real` is the overflow-aware verdict on `real_reading`, as measured,
/// restricted by organisation affinity (#2136). `on_outlook` is the
/// decision on the outlook's figures, made with no confirmed crossing allowed
/// (`may_cross` false; `observe::affinity::outlook`). So the outlook never
/// makes a confirmed organisation crossing, nor makes one sooner.
///
/// - A failed reading: see [`on_failed`]. When the failed-probe rules give
///   a threshold swap, a target that beats the substituted figure is taken
///   at once (issue #3702); otherwise the failed-probe rules, their damping
///   and their ALERT apply.
/// - A measured reading that is already at a threshold, or that gives a
///   swap on its own, decides by itself: `real` stands, as without the
///   outlook (its threshold, plan-room, overflow or upgrade swap, or its
///   ALERT).
/// - Otherwise the measured reading is below both thresholds, so `real` is
///   a stay, and the outlook decides: a threshold swap on it, labelled by
///   [`map_reason`], or the `no-capacity` ALERT. An ALERT is a stay with a
///   warning, so no swap is lost. A stay on the outlook, which affinity
///   gives when only a confirmed crossing has capacity, leaves `real`.
///
/// So the moves onto overflow never run on a
/// projected or substituted figure, and nothing here moves work onto
/// credits or the API key.
pub fn with_outlook(
    real: Verdict,
    on_outlook: Decision,
    basis: Basis,
    s: &Settings,
    real_reading: &Reading,
) -> Verdict {
    if *real_reading == Reading::Failed {
        return on_failed(real, &on_outlook, basis, s, real_reading);
    }
    if needs_swap(s, real_reading) || matches!(real.decision, Decision::Swap { .. }) {
        return real;
    }
    let decision = match on_outlook {
        d @ Decision::Swap {
            reason: Reason::Threshold,
            ..
        } => map_reason(d, basis, s, real_reading),
        Decision::Alert => Decision::Alert,
        _ => return real,
    };
    Verdict {
        decision,
        tag: None,
        next_plan_reset: None,
        key_held: Vec::new(),
        overflow_held: Vec::new(),
        ..real
    }
}

/// The verdict on a failed live reading under a substitution.
///
/// For a failed live plan login, `real` is the decision rule on headroom 0,
/// restricted by organisation affinity: a threshold swap to the permitted
/// candidate with the most headroom, when it has `--margin` of headroom,
/// which failed-probe damping delays for three failures, or the ALERT.
///
/// `on_outlook` is the decision on the substituted figures over every
/// candidate the cycle may take without a confirmed crossing
/// (`observe::affinity::outlook`), under the plan-room rules of #3752: a
/// threshold swap to the login with the most headroom when it has
/// `--margin` more than the substituted figure leaves the live login.
///
/// - Issue #3702: the outlook gives a threshold swap, and `real` is a
///   threshold swap. The live login's last known session is near
///   `--session-at` and its reading is unknown, so a swap is due now: the
///   outlook's swap is made, labelled by [`map_reason`] so that damping
///   does not delay it. To `real`'s own target it keeps `real`'s verdict
///   whole. To another login it is a plan move, as on a measured outlook:
///   the overflow tag, the plan reset and the overflow and API-key notes of
///   `real` belong to `real`'s own choice and are cleared, while the
///   measured state (`unknown_plan`, `passed`) is kept.
/// - Otherwise `real` stands, so damping and the `failed-probe` swap after
///   three failures apply as without the outlook. An ALERT or a stay on the
///   outlook never replaces that swap: a dead live login must still be left.
/// - `real`'s ALERT always stands, whatever the outlook gives. It means no
///   candidate has `--margin` of room against headroom 0. The outlook's
///   floor is the room the substituted figure leaves plus `--margin`, which
///   is lower only when that figure leaves no room at all (a last known
///   session or week at 100%, floor 0): only a login with less than
///   `--margin` of room could then qualify, and the failed-probe rules
///   refuse it by design. The outlook pool is never wider than `real`'s
///   (no confirmed crossing), and the `--hold` the outlook skips does not
///   apply to a failed reading either (`decide::decide`). So the outlook
///   never turns that ALERT into a swap.
fn on_failed(
    real: Verdict,
    on_outlook: &Decision,
    basis: Basis,
    s: &Settings,
    real_reading: &Reading,
) -> Verdict {
    let Decision::Swap {
        to: target,
        reason: Reason::Threshold,
    } = on_outlook
    else {
        return real;
    };
    let decision = map_reason(on_outlook.clone(), basis, s, real_reading);
    match &real.decision {
        Decision::Swap {
            to,
            reason: Reason::Threshold,
        } if to == target => Verdict { decision, ..real },
        Decision::Swap {
            reason: Reason::Threshold,
            ..
        } => Verdict {
            decision,
            tag: None,
            next_plan_reset: None,
            key_held: Vec::new(),
            overflow_held: Vec::new(),
            ..real
        },
        _ => real,
    }
}

/// Relabels a threshold swap made on an outlook as `projected` only when
/// the `real` reading would not itself have needed a swap; a failed real
/// reading under a substitution counts as not needing one. Never creates,
/// removes or retargets a swap.
pub fn map_reason(d: Decision, basis: Basis, s: &Settings, real: &Reading) -> Decision {
    let relabel = match basis {
        Basis::Substituted if *real == Reading::Failed => true,
        _ => !needs_swap(s, real),
    };
    match d {
        Decision::Swap {
            to,
            reason: Reason::Threshold,
        } if relabel => Decision::Swap {
            to,
            reason: Reason::Projected,
        },
        d => d,
    }
}
