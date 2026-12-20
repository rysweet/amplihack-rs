//! Issue #3987: the evidence of no room after a failed live read
//! (`live_no_room`), on its own.

use super::super::super::TuneFlags;
use super::super::super::fresh::live::{Fig, Point, Weeks};
use super::super::super::ledger::model_limit::{ModelLimit, ModelLimits};
use super::super::{HostModels, ModelSet, Settings, resolve};
use super::{Evidence, full, judge, recorded};
use crate::commands::profile::name::ProfileName;
use amplihack_utils::limit_model::LimitModel;

const T: i64 = 1_800_000_000;
const DAY: i64 = 86_400;

fn settings() -> Settings {
    resolve(&TuneFlags::default(), None, &|_| None).unwrap()
}

fn point(session: f64, all: f64, fable: Option<(f64, Option<i64>)>) -> Point {
    let fig = |used, resets| Some(Fig { used, resets });
    Point {
        at: T - 22,
        session,
        resets: Some(T + 3600),
        weeks: Weeks {
            all: fig(all, Some(T + 4 * DAY)),
            models: [fable.and_then(|(u, r)| fig(u, r)), None, None],
        },
    }
}

fn live() -> ProfileName {
    ProfileName::parse("work").unwrap()
}

fn limits(rec: ModelLimit) -> ModelLimits {
    let json = serde_json::json!({ "work": { "Fable": rec } });
    serde_json::from_value(json).unwrap()
}

fn fable_record(stated: bool) -> ModelLimit {
    ModelLimit {
        at: T - 40,
        until: T + 3 * DAY,
        stated,
        credit: false,
    }
}

#[test]
fn a_full_session_all_models_week_or_model_week_is_evidence() {
    let s = settings();
    assert_eq!(
        full(&s, &point(100.0, 10.0, None), T),
        Some(Evidence::Session)
    );
    assert_eq!(full(&s, &point(0.0, 100.0, None), T), Some(Evidence::Week));
    let p = point(0.0, 99.0, Some((100.0, Some(T + DAY))));
    assert_eq!(
        full(&s, &p, T),
        Some(Evidence::ModelWeek(LimitModel::Fable))
    );
    let unknown_reset = point(0.0, 99.0, Some((100.0, None)));
    assert_eq!(
        full(&s, &unknown_reset, T),
        Some(Evidence::ModelWeek(LimitModel::Fable))
    );
}

#[test]
fn a_reading_below_100_or_a_week_already_reset_is_no_evidence() {
    let s = settings();
    assert_eq!(full(&s, &point(99.0, 99.0, Some((99.0, None))), T), None);
    let reset = point(0.0, 10.0, Some((100.0, Some(T - 1))));
    assert_eq!(full(&s, &reset, T), None);
    let closed = Point {
        at: T - 6 * 3600,
        ..point(100.0, 10.0, None)
    };
    assert_eq!(
        full(&s, &closed, T),
        None,
        "a session window that has ended"
    );
}

#[test]
fn a_model_week_counts_only_for_models_the_host_counts() {
    let p = point(0.0, 99.0, Some((100.0, Some(T + DAY))));
    let mut s = settings();
    s.models = HostModels::of(&[LimitModel::Opus]);
    assert_eq!(full(&s, &p, T), None, "--models names another model");
    s.models = HostModels::of(&[LimitModel::Fable]);
    assert!(full(&s, &p, T).is_some());
    s.overflow_ignores_model_week = ModelSet::of(&["fable"]);
    assert_eq!(
        full(&s, &p, T),
        None,
        "--overflow-ignores-model-week names it"
    );
}

#[test]
fn a_standing_record_is_evidence_and_one_ended_or_not_counted_is_not() {
    let s = settings();
    let l = limits(fable_record(true));
    let want = Some(Evidence::Limit(LimitModel::Fable, T + 3 * DAY));
    assert_eq!(recorded(&s, &l, &live(), &[], T), want);
    assert_eq!(recorded(&s, &l, &live(), &[], T + 3 * DAY), None, "ended");
    let other = ProfileName::parse("spare").unwrap();
    assert_eq!(recorded(&s, &l, &other, &[], T), None, "another login");
    let mut s2 = settings();
    s2.models = HostModels::of(&[LimitModel::Sonnet]);
    assert_eq!(recorded(&s2, &l, &live(), &[], T), None, "not counted");
    s2.models = HostModels::default();
    s2.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
    assert_eq!(recorded(&s2, &l, &live(), &[], T), None, "named as ignored");
}

#[test]
fn judge_prefers_the_reading_then_the_record_and_needs_one() {
    let s = settings();
    let l = limits(fable_record(false));
    let full_p = point(0.0, 100.0, None);
    let low = point(0.0, 50.0, None);
    assert_eq!(
        judge(&s, Some(&full_p), Some(&l), &live(), &[], T),
        Some(Evidence::Week)
    );
    let by_record = judge(&s, Some(&low), Some(&l), &live(), &[], T);
    assert_eq!(
        by_record,
        Some(Evidence::Limit(LimitModel::Fable, T + 3 * DAY))
    );
    assert_eq!(judge(&s, Some(&low), None, &live(), &[], T), None);
    assert_eq!(judge(&s, None, None, &live(), &[], T), None);
}

#[test]
fn the_clause_uses_closed_set_words() {
    let c = Evidence::ModelWeek(LimitModel::Fable).clause();
    assert!(c.ends_with("its Fable week full"), "{c}");
    let c = Evidence::Limit(LimitModel::Fable, T).clause();
    assert!(
        c.contains("hit its Fable limit until 2027-01-15T08:00:00Z"),
        "{c}"
    );
}
