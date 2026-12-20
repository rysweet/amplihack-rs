//! Issue #3768: a step's limit on one model met on a credit login is
//! recorded with `credit` set, ends at the stated reset, is handed on with
//! the flag when the rotator holds the lock, and loads in both the new and
//! the old shape.
//!
//! The tests call the real writer on a private profile root in a temporary
//! folder with an empty rotate ledger. No real login, rotator or usage
//! request is used. Logins are generic names.
//!
//! Wired from `model_limit.rs`.

use super::super::super::log::Sink;
use super::super::super::step_block::{handoff, note_credit_model_limit, note_model_limit};
use super::super::{RotateLedger, RotateState};
use super::ModelLimit;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use amplihack_utils::limit_model::LimitModel;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const DAY: i64 = 86_400;
const FABLE: LimitModel = LimitModel::Fable;

struct Root {
    _tmp: tempfile::TempDir,
    rs: RotateState,
}

fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger::default()).unwrap();
    Root { _tmp: tmp, rs }
}

impl Root {
    fn ledger(&self) -> RotateLedger {
        self.rs.load_ledger().unwrap().unwrap()
    }

    fn record(&self, login: &str) -> Option<ModelLimit> {
        self.ledger().model_limits.get(login, FABLE).copied()
    }
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

#[test]
fn a_credit_login_record_ends_at_the_stated_reset_and_hands_on_no_event() {
    let r = root();
    let at = now();
    assert!(
        note_credit_model_limit(&r.rs.root, &n("credit"), at, Some(at + 20 * DAY), FABLE),
        "the write reports the record standing, the wait's first reading"
    );
    let rec = r.record("credit").expect("recorded");
    assert_eq!(
        (rec.until, rec.stated, rec.credit),
        (at + 20 * DAY, true, true)
    );
    assert!(handoff::pending(&r.rs).is_empty(), "never a limit event");
    // A plan login's record is still held to seven days.
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + 20 * DAY), FABLE);
    let plan = r.record("plan").expect("recorded");
    assert_eq!((plan.until, plan.credit), (at + 7 * DAY, false));
}

#[test]
fn a_credit_login_record_with_no_stated_reset_lasts_seven_days() {
    let r = root();
    let at = now();
    note_credit_model_limit(&r.rs.root, &n("credit"), at, None, FABLE);
    let rec = r.record("credit").expect("recorded");
    assert_eq!(
        (rec.until, rec.stated, rec.credit),
        (at + 7 * DAY, false, true)
    );
}

#[test]
fn a_credit_login_reset_past_the_record_span_is_not_recorded() {
    let r = root();
    let at = now();
    assert!(!note_credit_model_limit(
        &r.rs.root,
        &n("credit"),
        at,
        Some(at + 90 * DAY),
        FABLE
    ));
    assert_eq!(r.record("credit"), None);
}

#[test]
fn a_standing_record_is_kept_and_not_extended() {
    let r = root();
    let at = now();
    note_credit_model_limit(&r.rs.root, &n("credit"), at, Some(at + 3 * DAY), FABLE);
    assert!(
        note_credit_model_limit(
            &r.rs.root,
            &n("credit"),
            at + 60,
            Some(at + 30 * DAY),
            FABLE,
        ),
        "a kept record that stands is reported standing"
    );
    assert_eq!(r.record("credit").unwrap().until, at + 3 * DAY);
}

#[test]
fn a_busy_rotator_is_handed_the_credit_record_with_its_flag() {
    let r = root();
    let at = now();
    let state = State::new(&r.rs.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    assert!(
        !note_credit_model_limit(&r.rs.root, &n("credit"), at, Some(at + 20 * DAY), FABLE),
        "a handed-on record is not in the ledger yet, so it is no reading"
    );
    assert_eq!(handoff::pending(&r.rs).len(), 1);
    drop(held);
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, at + 1, &mut out);
    let rec = r.record("credit").expect("applied");
    assert_eq!((rec.until, rec.credit), (at + 20 * DAY, true));
    assert!(handoff::pending(&r.rs).is_empty());
}

// --- How the ledger loads it ----------------------------------------------------------------

/// The record as a binary from #3706 to #3768 reads it.
#[derive(serde::Deserialize)]
struct OldShape {
    at: i64,
    until: i64,
    #[serde(default)]
    stated: bool,
}

#[test]
fn a_ledger_without_the_flag_loads_with_credit_false() {
    let r = root();
    let at = now();
    let raw = serde_json::json!({
        "version": 1,
        "model_limits": {"plan": {"Fable": {"at": at, "until": at + DAY, "stated": true}}}
    });
    fs::write(&r.rs.ledger, serde_json::to_vec(&raw).unwrap()).unwrap();
    let rec = r.record("plan").expect("loads");
    assert_eq!((rec.until, rec.credit), (at + DAY, false));
}

#[test]
fn a_new_record_loads_in_the_old_shape_and_a_plan_record_is_written_as_before() {
    let at = now();
    let credit = ModelLimit {
        at,
        until: at + 20 * DAY,
        stated: true,
        credit: true,
    };
    let old: OldShape = serde_json::from_value(serde_json::to_value(credit).unwrap()).unwrap();
    assert_eq!((old.at, old.until, old.stated), (at, at + 20 * DAY, true));
    let plan = ModelLimit {
        credit: false,
        until: at + DAY,
        ..credit
    };
    let json = serde_json::to_value(plan).unwrap();
    assert_eq!(
        json.as_object().unwrap().len(),
        3,
        "no flag when unset: {json}"
    );
}

#[test]
fn the_loader_takes_a_long_credit_record_and_drops_a_long_plan_one() {
    let r = root();
    let at = now();
    let raw = serde_json::json!({
        "version": 1,
        "model_limits": {
            "credit": {"Fable": {"at": at, "until": at + 30 * DAY, "stated": true, "credit": true}},
            "plan": {"Fable": {"at": at, "until": at + 30 * DAY, "stated": true}},
            "far": {"Fable": {"at": at, "until": at + 70 * DAY, "stated": true, "credit": true}}
        }
    });
    fs::write(&r.rs.ledger, serde_json::to_vec(&raw).unwrap()).unwrap();
    let l = r.ledger();
    assert!(
        l.model_limits
            .get("credit", FABLE)
            .is_some_and(|r| r.credit)
    );
    assert_eq!(l.model_limits.len(), 1);
    // The saved ledger keeps the flag.
    r.rs.save_ledger(&l).unwrap();
    assert!(r.record("credit").is_some_and(|r| r.credit));
}

#[test]
fn status_lists_standing_records_and_leaves_out_ended_ones() {
    use super::super::super::control::model_limit_lines;
    let t = now();
    let mut l = RotateLedger::default();
    let rec = |at: i64, until: i64, credit: bool| ModelLimit {
        at,
        until,
        stated: true,
        credit,
    };
    let standing = [
        ("credits", rec(t - 60, t + 20 * DAY, true)),
        ("plan", rec(t - 60, t + DAY, false)),
    ];
    for (who, r) in standing {
        let who = ProfileName::parse(who).unwrap();
        assert!(super::insert(&mut l, &who, FABLE, r, r.at).unwrap());
    }
    let ended = rec(t - 2 * DAY, t - DAY, true);
    let who = ProfileName::parse("ended").unwrap();
    assert!(super::insert(&mut l, &who, FABLE, ended, ended.at).unwrap());
    let lines = model_limit_lines(Some(&l), t);
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(lines.iter().any(|s| s.contains("credits")));
    assert!(lines.iter().any(|s| s.contains("plan")));
    assert!(!lines.iter().any(|s| s.contains("ended")));
    assert!(model_limit_lines(Some(&RotateLedger::default()), t).is_empty());
}
