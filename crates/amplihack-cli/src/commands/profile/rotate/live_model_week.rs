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
//! A live credit login, one with a standing block and a failed reading are
//! left as they are. No clock and no I/O.

use super::super::decide::{Measured, Probed, Reading, needs_swap};
use super::super::settings::Settings;

/// The live probe `p` as the decision judges it; the models whose spent
/// weeks alone make a swap off it due (none when its aggregate reading needs
/// a swap too, or when its reading failed); and the label of the named spent
/// model when judging removed the swap its reading needed, for issue #3689's
/// note. The caller gives that note only where #3689 gives it: a credit
/// login was there to take (`credit_available`) and the cycle stays. `plan` is a live plan login with no standing block.
pub(super) fn judge(s: &Settings, p: Probed, plan: bool) -> (Probed, Vec<String>, Option<String>) {
    if !plan {
        return (p, Vec::new(), None);
    }
    let named = s.overflow_ignores_model_week;
    let reading = p.windows.judged_live(p.reading, s.week_at, named);
    let removed = needs_swap(s, &p.reading) && !needs_swap(s, &reading);
    let judged = Probed { reading, ..p };
    let model = judged.windows.ignored_model(s.week_at, named);
    let removed = model.filter(|_| removed).map(str::to_owned);
    let due = reading != Reading::Failed
        && needs_swap(s, &reading)
        && !needs_swap(s, &judged.aggregate_reading());
    let models = judged.windows.due_models(s.week_at, named);
    let models = models
        .into_iter()
        .filter(|_| due)
        .map(str::to_owned)
        .collect();
    (judged, models, removed)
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
