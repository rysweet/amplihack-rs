//! Issue #3157, rulings 10 and 12: the record of each rotator's live login
//! in two target rules of the overflow rule: `model_way` in
//! `overflow_near.rs`, and `first_to_regain` in `overflow_capacity.rs`,
//! where #3860 moved it. Wired from `overflow_near.rs`.
//!
//! `model_way` chooses among plan logins that all have room, so one live in
//! another rotator ranks after every other. `first_to_regain` chooses among
//! logins none of which has room, so the record decides only a tie of
//! regain time. Pure: no file, clock or reader is used.

use super::super::capacity::first_to_regain;
use super::model_way;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::{Decision, Measured, Probed, Win};
use crate::commands::profile::rotate::settings::{self, ModelSet, Settings};
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_parse::UsageWindow;

fn settings() -> Settings {
    let mut s = settings::resolve(&Default::default(), None, &|_| None).unwrap();
    s.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
    s
}

fn login(name: &str, p: &Probed, elsewhere: bool) -> Measured {
    let mut m = Measured::new(ProfileName::parse(name).unwrap(), p);
    m.live_elsewhere = elsewhere;
    m
}

fn target(d: Option<Decision>) -> Option<String> {
    match d {
        Some(Decision::Swap { to, .. }) => Some(to.as_str().to_string()),
        _ => None,
    }
}

/// A plan login at `figure` percent of session and week, whose only spent
/// week is the named model's.
fn fable_spent(figure: f64) -> Probed {
    let mut p = rd(figure, figure, None);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 95.0,
        resets_text: None,
        resets_at: None,
        observed_at: None,
    }];
    p
}

/// `aa` has the lower week, but another rotator records it as live: the
/// way is `bb`. With no record, `aa`.
#[test]
fn model_way_takes_a_login_live_elsewhere_only_after_the_others() {
    let s = settings();
    let live = rd(99.0, 50.0, None);
    let way = |aa_elsewhere: bool| {
        let targets = [
            login("aa", &fable_spent(10.0), aa_elsewhere),
            login("bb", &fable_spent(30.0), false),
        ];
        model_way(&s, (&live, true), &targets, &Decision::Alert).map(|(d, _)| d)
    };
    assert_eq!(target(way(true)).as_deref(), Some("bb"));
    assert_eq!(target(way(false)).as_deref(), Some("aa"));
}

/// A login with its session spent until `reset`.
fn spent_until(reset: i64) -> Probed {
    let mut p = rd(100.0, 20.0, None);
    p.windows.session = Some(Win {
        used: 100.0,
        resets_at: Some(reset),
    });
    p
}

/// At an equal regain time the login no other rotator records as live is
/// taken; an earlier regain time still wins over the record.
#[test]
fn first_to_regain_gives_a_tie_to_a_login_not_live_elsewhere() {
    let s = settings();
    let first = |aa_reset: i64| {
        let targets = [
            login("aa", &spent_until(aa_reset), true),
            login("bb", &spent_until(1_000), false),
        ];
        target(first_to_regain(&s, &targets, None))
    };
    assert_eq!(first(1_000).as_deref(), Some("bb"));
    assert_eq!(first(900).as_deref(), Some("aa"));
}
