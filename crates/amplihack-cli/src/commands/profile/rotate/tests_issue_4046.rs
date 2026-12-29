//! Issue #4046: with `--models` set, one figure ranks the plan logins: the
//! room left by the session, the all-models week and the week of each named
//! model, whichever is fullest.

use super::super::decide::target::ranked;
use super::super::decide::target_seen::tests_issue_2910_fixture::{name, reporter_deployed};
use super::super::decide::{Measured, Probed};
use super::super::settings::{HostModels, Settings};
use super::super::tests_issue_1870::rd;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// A login read at `session` and `week`, with Fable's week at `model`.
fn with_model(session: f64, week: f64, model: f64) -> Probed {
    let mut p = rd(session, week, None);
    p.set_model_weeks(vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: model,
        resets_text: None,
        resets_at: None,
        observed_at: None,
    }]);
    p
}

/// The first of `a` and `b` for a host whose sessions use Fable.
fn first(a: Probed, b: Probed) -> String {
    let s = Settings {
        models: HostModels::of(&[LimitModel::Fable]),
        target_week_max: 99,
        ..reporter_deployed()
    };
    let logins = [("a", a), ("b", b)].map(|(n, p)| Measured::new(name(n), &p));
    ranked(&s, &logins, 0, 0)[0].0.to_string()
}

/// A few points of weekly room do not outweigh a session that is nearly
/// spent.
#[test]
fn a_nearly_spent_session_ranks_after_one_with_less_weekly_room() {
    assert_eq!(first(rd(84.0, 11.0, None), rd(56.0, 15.0, None)), "b");
}

#[test]
fn a_nearly_spent_model_week_ranks_after_a_half_used_session() {
    let (a, b) = (with_model(0.0, 5.0, 90.0), with_model(50.0, 5.0, 10.0));
    assert_eq!(first(a, b), "b");
}

#[test]
fn at_equal_sessions_the_lower_model_week_ranks_first() {
    let (a, b) = (with_model(10.0, 5.0, 40.0), with_model(10.0, 5.0, 20.0));
    assert_eq!(first(a, b), "b");
}

/// The model weeks of `a` are spent; `b` has less room in its session.
#[test]
fn a_spent_model_week_ranks_last() {
    let (a, b) = (with_model(0.0, 5.0, 98.0), with_model(90.0, 5.0, 10.0));
    assert_eq!(first(a, b), "b");
}
