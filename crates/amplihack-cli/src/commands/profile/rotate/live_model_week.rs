//! Issue #3799: a live plan login spent only on a per-model week.
//!
//! - With every spent model week named by `--overflow-ignores-model-week`,
//!   the live plan login is judged on its session and all-models week alone
//!   for every due and threshold test of the decision ([`judge`]). Its
//!   per-model weeks stay on its windows, so the rules that read them
//!   (`overflow_near::model_only`, the ranking) still see them.
//! - A swap that per-model weeks alone make due never moves onto a plan
//!   login whose week for one of those models is at or above `--week-at`
//!   ([`sideways`]). This holds without the flag, and with it for a model
//!   it does not name.
//!
//! - Issue #3885: a spent week of a named model still counts on the live
//!   plan login when a step limit record (#3706) for that model stands on
//!   it, or when `--models` (#3818) names the model ([`counted`]). The login
//!   is then judged on its reading as measured, and the move goes only to a
//!   plan login with room for that model ([`sideways`]). The flag still
//!   keeps credit logins out: `overflow_near::model_only` applies whenever
//!   the session and all-models week need no swap, by the same test as
//!   here, or have room by `--target-week-max`. An aggregate reading that
//!   fails both may enter overflow only where it would with no model week
//!   spent: the live overflow test of #3860 (`overflow_above::live`) also
//!   reads the session and all-models week alone, so a live all-models week
//!   above the ceiling and below 100% with session room holds credits off.
//!   The credit fallback hook judges the live login's room on the reading
//!   with no named week counted (`Judged::uncounted`), so a counted week
//!   never moves the host onto the fallback where that reading has room.
//!   Per-token logins and the #3862 pointer cross organisations only where
//!   that reading may (`observe_decide`), and the `--overflow-wait` test
//!   reads every plan login's regain time, the live one's included, on its
//!   session and all-models week (`overflow_above::named_apart`).
//!   The #3733 pointer's room test reads the same reading
//!   ([`fresh_apart`]), so a named week alone writes no pointer.
//! - While the live plan login is itself room for the overflow rule, or a
//!   plan login above the ceiling holds the per-token tiers
//!   (`Rooms::above`), a plan login on which a named week would count once
//!   it is live ([`counts_on`]) is no target, so the rotator does not move
//!   onto a login it would leave again for the same model, and goes to the
//!   login above the ceiling directly. Otherwise a live login that is not
//!   room may still take one ahead of overflow (#3706, #3714).
//! - When the session or all-models week needs a swap on its own, the
//!   counted model does not narrow the targets ([`sideways`] gets no
//!   models). The live login is judged on its reading as measured, so it
//!   has no room, as on a host without the flag: the move needs no margin
//!   and may cross organisations. While the all-models week is at or below
//!   `--target-week-max` and the session below `--session-at`,
//!   `overflow_near::model_only` still applies, and as on #3689 it keeps
//!   only a move onto a plan login with no model week at or above
//!   `--week-at`; any other move becomes a stay.
//! - When a week of a model the flag does not name makes the move due on
//!   its own, a counted model ranks plan logins with room for it first
//!   (`Judged::prefer`) and removes none from the pool. The first pick is
//!   the decision's own, so it takes only a target the target rules take
//!   for that move, the session room rules of #1906 included, and it is
//!   taken only within the organisation group the second pass's move uses
//!   ([`ranked`]): ranking never changes the pool.
//! - When the counted model's week is what makes the move due, the live
//!   login has no room for that model. It is judged on its reading as
//!   measured, whose week is at or above `--week-at`, so the move may cross
//!   organisations as off any live login spent on its week (#3368). A stay the #3689 rule
//!   makes there may still take weekly room above the ceiling (#3860),
//!   which is plan capacity: `Verdict::model_held`. It does not while an
//!   eligible plan login under the ceiling is room for the overflow rule,
//!   one between `--week-at` and `--target-week-max` included.
//!
//! A live credit login, one with a standing block and a failed reading are
//! left as they are. No clock and no I/O.

use super::super::capacity::Room;
use super::super::decide::{Decision, Measured, Probed, Reading, needs_swap};
use super::super::ledger::model_limit::{self, ModelLimits};
use super::super::log::msg;
use super::super::overflow::near::above_room;
use super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// The decision's view of the live login, from [`judge`].
pub(super) struct Judged {
    /// The live probe as the decision judges it.
    pub probe: Probed,
    /// The models whose spent weeks alone make a swap off it due, for
    /// [`sideways`]; none when its session or all-models week needs a swap
    /// on its own, or when its reading failed.
    pub due_models: Vec<String>,
    /// The label of the named spent model when judging removed the swap its
    /// reading needed, for issue #3689's note.
    pub removed: Option<String>,
    /// Whether it was judged on its session and all-models week
    /// (`Seen::live_judged`), so the walk agrees without a copy of the rule.
    pub on_aggregate: bool,
    /// Issue #3885: the note for a move due because of [`counted`] models.
    pub note: Option<String>,
    /// Issue #3885: the counted models that rank targets with room for them
    /// first, when a week of a model the flag does not name makes the move
    /// due on its own; [`sideways`] reads them for the first pass only.
    pub prefer: Vec<String>,
    /// Issue #3885: the live reading with no named model week counted, as
    /// [`judge`] gives it with no record and no `--models`. The credit
    /// fallback hook judges the live login's room on it, so a counted week
    /// never moves the host onto the fallback where this reading would not.
    pub uncounted: Reading,
}

/// The live probe `p` as the decision judges it. `plan` is a live plan
/// login with no standing block, `live` its name and `limits` the step
/// limit records, judged at `t`. The caller gives the `removed` note only
/// where #3689 gives it: a credit login was there to take and the cycle
/// stays.
pub(super) fn judge(
    s: &Settings,
    p: Probed,
    plan: bool,
    live: Option<&ProfileName>,
    limits: Option<&ModelLimits>,
    t: i64,
) -> Judged {
    let named = s.overflow_ignores_model_week;
    let uncounted = match plan {
        true => p.windows.judged_live(p.reading, s.week_at, named),
        false => p.reading,
    };
    let judged = |probe, due_models, removed, on_aggregate, note| Judged {
        probe,
        due_models,
        removed,
        on_aggregate,
        note,
        prefer: Vec::new(),
        uncounted,
    };
    if !plan {
        return judged(p, Vec::new(), None, true, None);
    }
    let counted = counted(s, &p.windows.week_models, live, limits, t);
    if p.reading != Reading::Failed && !counted.is_empty() {
        // A session or all-models week that needs a swap on its own makes
        // the move an aggregate one: no model narrows its targets and no
        // model is named as its cause, as on the #3799 path below.
        if needs_swap(s, &p.aggregate_reading()) {
            return judged(p, Vec::new(), None, false, None);
        }
        let unnamed: Vec<String> = p
            .windows
            .due_models(s.week_at, named)
            .into_iter()
            .map(str::to_owned)
            .collect();
        let labels = counted.iter().map(|(m, _)| m.clone()).collect();
        // Rank, do not remove: an unnamed model's week makes the move due
        // on its own, so the counted models only order the targets, and no
        // note names them as its cause.
        if !unnamed.is_empty() {
            let mut j = judged(p, unnamed, None, false, None);
            j.prefer = labels;
            return j;
        }
        let note = Some(msg::model_counted(&counted));
        return judged(p, labels, None, false, note);
    }
    let reading = p.windows.judged_live(p.reading, s.week_at, named);
    let removed = needs_swap(s, &p.reading) && !needs_swap(s, &reading);
    let probe = Probed { reading, ..p };
    let model = probe.windows.ignored_model(s.week_at, named);
    let removed = model.filter(|_| removed).map(str::to_owned);
    let due = reading != Reading::Failed
        && needs_swap(s, &reading)
        && !needs_swap(s, &probe.aggregate_reading());
    let models = probe.windows.due_models(s.week_at, named);
    let models = models
        .into_iter()
        .filter(|_| due)
        .map(str::to_owned)
        .collect();
    judged(probe, models, removed, true, None)
}

/// Issue #3885: the labels of the live login's per-model weeks at or above
/// `week_at` that `--overflow-ignores-model-week` names and that count
/// despite it, each with whether a record made it count. A week counts when
/// a step limit record for its model stands on the login, judged on its
/// measured weeks, and `--models` is empty or names the model (as
/// `ModelLimits::counted` does), or when `--models` names the model. A
/// label no model reads as never counts. Each model is given once.
fn counted(
    s: &Settings,
    weeks: &[UsageWindow],
    live: Option<&ProfileName>,
    limits: Option<&ModelLimits>,
    t: i64,
) -> Vec<(String, bool)> {
    let stands = |m: LimitModel| {
        let (Some(live), Some(limits)) = (live, limits) else {
            return false;
        };
        let live = live.as_str();
        let measured = model_limit::measured(limits, live, weeks);
        let host = s.models.is_empty() || s.models.contains(m);
        host && limits
            .get(live, m)
            .is_some_and(|r| r.stands(m, t, &measured))
    };
    let mut out: Vec<(LimitModel, String, bool)> = Vec::new();
    for w in weeks
        .iter()
        .filter(|w| w.used_percentage >= f64::from(s.week_at))
    {
        let Some(m) = LimitModel::parse(&w.label) else {
            continue;
        };
        if !s.overflow_ignores_model_week.contains(&w.label) || out.iter().any(|(o, ..)| *o == m) {
            continue;
        }
        let recorded = stands(m);
        if recorded || s.models.contains(m) {
            out.push((m, w.label.clone(), recorded));
        }
    }
    out.into_iter()
        .map(|(_, label, recorded)| (label, recorded))
        .collect()
}

/// Issue #3885: whether the live login `probe`, read as `uncounted` (no
/// named model week counted, `Judged::uncounted`), has the room a fresh
/// reading below 100% shows (`Room::Fresh`). The #3733 pointer is written
/// only where it has not, so a named week alone writes no pointer.
pub(super) fn fresh_apart(probe: &Probed, uncounted: &Reading, platform: bool) -> bool {
    let apart = Probed {
        reading: *uncounted,
        ..probe.clone()
    };
    Room::of(Some(&apart), uncounted, platform) == Room::Fresh
}

/// Issue #3885: the plan logins of `measured` (those `plan` accepts) on
/// which a named week would count once live ([`counts_on`]), with no way
/// back while the live plan login is itself room (`own`), or while a plan
/// login above the ceiling (`overflow_near::above_room`) with no such week
/// holds the per-token tiers (`tiers`: a credit login or the API key is
/// there to hold). They are no target, and the overflow rule reads them as
/// having no room, so `model_way` does not take them and the host goes to
/// the login above the ceiling directly. Empty otherwise.
pub(super) fn way_back(
    s: &Settings,
    measured: &[Measured],
    (own, tiers): (bool, bool),
    plan: impl Fn(&Measured) -> bool,
    (limits, t): (Option<&ModelLimits>, i64),
) -> Vec<ProfileName> {
    let on = |c: &Measured| plan(c) && counts_on(s, c, limits, t);
    let above = |c: &Measured| plan(c) && !on(c) && above_room(s, c);
    if !own && !(tiers && measured.iter().any(above)) {
        return Vec::new();
    }
    measured
        .iter()
        .filter(|c| on(c))
        .map(|c| c.name.clone())
        .collect()
}

/// Issue #3885: whether a named week of the plan login `c` would count once
/// it is live ([`counted`], on its windows and its own records): a move onto
/// it would be due again for that model. The decision keeps it out while the
/// live plan login is itself room (`observe_decide`).
pub(super) fn counts_on(s: &Settings, c: &Measured, limits: Option<&ModelLimits>, t: i64) -> bool {
    !counted(s, &c.windows.week_models, Some(&c.name), limits, t).is_empty()
}

/// Whether the target `c` is spent on a week of one of the `due` models: no
/// target for that swap. A credit login spent so is already no target
/// (`overflow_credit::takes`).
pub(super) fn sideways(s: &Settings, due: &[String], c: &Measured) -> bool {
    let at = f64::from(s.week_at);
    c.windows
        .week_models
        .iter()
        .any(|w| w.used_percentage >= at && due.iter().any(|m| m.eq_ignore_ascii_case(&w.label)))
}

/// Issue #3885: whether the moves `a` and `b` reach the same organisation
/// group, by `group` of each target: the pool test of [`ranked`]. A
/// decision that is no move reaches none.
pub(super) fn same_pool<G: PartialEq>(
    a: &Decision,
    b: &Decision,
    group: impl Fn(&ProfileName) -> G,
) -> bool {
    match (a, b) {
        (Decision::Swap { to: x, .. }, Decision::Swap { to: y, .. }) => group(x) == group(y),
        _ => false,
    }
}

/// Issue #3885: the decision `decide` makes with the targets ranked by the
/// `prefer` models: first with the logins spent on a `prefer` or a `due`
/// model left out, taken when `plan_move` holds for it and `same_pool` says
/// its move stays in the organisation pool of the second pass's move;
/// otherwise with only the `due` models' left out. Ranking never changes
/// the pool: a first pass that would reach another organisation group than
/// the second pass is not taken. With the eligibility it was made on, from
/// `eligible`.
pub(super) fn ranked<V>(
    (due, prefer): (&[String], &[String]),
    eligible: impl Fn(&[String]) -> Vec<bool>,
    decide: impl Fn(&[bool]) -> V,
    (plan_move, same_pool): (impl Fn(&V) -> bool, impl Fn(&V, &V) -> bool),
) -> (V, Vec<bool>) {
    let all = eligible(due);
    let second = decide(&all);
    if !prefer.is_empty() {
        let both: Vec<String> = due.iter().chain(prefer).cloned().collect();
        let first = eligible(&both);
        let v = decide(&first);
        if plan_move(&v) && same_pool(&v, &second) {
            return (v, first);
        }
    }
    (second, all)
}
