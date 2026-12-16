//! Issue #3706: the record a step writes for a limit on one model, the
//! rotator's hand-off of it, how the ledger loads it, how a reading
//! presents it and what the swap record lists.
//!
//! The step tests call the real writer (`step_block::note_model_limit` and
//! the lines for a limit it cannot attribute) on a private profile root in
//! a temporary folder, with an empty rotate ledger as on a host where the
//! rotator runs. No real login, rotator or usage request is used. The tests
//! assert on the ledger, the hand-off folder and the number of log lines;
//! none pins the wording of a line. Logins are generic names.
//!
//! Wired from `model_limit.rs`.

use super::super::super::daemon::wake::Blocks;
use super::super::super::decide::{Probed, Reading};
use super::super::super::log::Sink;
use super::super::super::step_block::{
    handoff, no_store_model_line, note_model_limit, note_model_no_login, note_unattributed_model,
};
use super::super::super::swap_record::{RotatorMove, after_swap};
use super::super::{RotateLedger, RotateState, for_older_readers};
use super::{MAX_MODEL_LIMITS, MODEL_LIMIT_SECS, ModelLimit, added, apply, insert, measured};
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use amplihack_utils::limit_model::LimitModel;
use amplihack_utils::rotator_status::swap_record::{SWAP_FILE, parse_swap};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;
const FABLE: LimitModel = LimitModel::Fable;

struct Root {
    _tmp: tempfile::TempDir,
    rs: RotateState,
}

/// A private profile root with an empty rotate ledger.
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

    fn record(&self, login: &str, model: LimitModel) -> Option<ModelLimit> {
        self.ledger().model_limits.get(login, model).copied()
    }

    fn log_lines(&self) -> usize {
        fs::read_to_string(&self.rs.log).map_or(0, |l| l.lines().count())
    }
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

// --- The write ------------------------------------------------------------------------------

#[test]
fn a_stated_reset_is_recorded_until_that_reset_and_writes_no_block() {
    let r = root();
    let at = now();
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + 2 * DAY), FABLE);
    let rec = r.record("plan", FABLE).expect("recorded");
    assert_eq!(
        rec,
        ModelLimit {
            at,
            until: at + 2 * DAY,
            stated: true,
            credit: false
        }
    );
    assert!(r.ledger().overflow_blocked.is_empty());
    assert!(r.ledger().platform_block.is_none());
    // No other model loses room.
    for other in [LimitModel::Opus, LimitModel::Sonnet] {
        assert_eq!(r.record("plan", other), None);
    }
    assert_eq!(r.log_lines(), 1, "one line naming the model and the end");
}

#[test]
fn the_record_is_bounded_at_seven_days() {
    let r = root();
    let at = now();
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + 20 * DAY), FABLE);
    let rec = r.record("plan", FABLE).unwrap();
    assert_eq!((rec.until, rec.stated), (at + MODEL_LIMIT_SECS, true));
    // With no stated reset, seven days and not stated.
    note_model_limit(&r.rs.root, &n("other"), at, None, LimitModel::Opus);
    let rec = r.record("other", LimitModel::Opus).unwrap();
    assert_eq!((rec.until, rec.stated), (at + 7 * DAY, false));
}

#[test]
fn a_reset_already_passed_or_out_of_range_writes_nothing() {
    let r = root();
    let at = now();
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at), FABLE);
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at - HOUR), FABLE);
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + 90 * DAY), FABLE);
    assert!(r.ledger().model_limits.is_empty());
    assert!(r.ledger().overflow_blocked.is_empty());
    assert_eq!(r.log_lines(), 3, "one line for each, naming the model");
    let log = fs::read_to_string(&r.rs.log).unwrap();
    assert!(log.lines().all(|l| l.contains(FABLE.noun())), "{log}");
}

#[test]
fn a_standing_record_is_kept_as_it_is_with_no_second_line() {
    let r = root();
    let at = now();
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + DAY), FABLE);
    note_model_limit(&r.rs.root, &n("plan"), at + 60, Some(at + 3 * DAY), FABLE);
    let rec = r.record("plan", FABLE).unwrap();
    assert_eq!((rec.at, rec.until), (at, at + DAY), "never extended");
    assert_eq!(r.log_lines(), 1);
}

#[test]
fn the_cap_refuses_one_record_more() {
    let r = root();
    let at = now();
    let mut l = r.ledger();
    for i in 0..MAX_MODEL_LIMITS {
        let login = n(&format!("login-{i}"));
        let rec = ModelLimit {
            at,
            until: at + DAY,
            stated: true,
            credit: false,
        };
        assert!(insert(&mut l, &login, FABLE, rec, at).unwrap());
    }
    r.rs.save_ledger(&l).unwrap();
    note_model_limit(&r.rs.root, &n("plan"), at, Some(at + DAY), FABLE);
    assert_eq!(r.ledger().model_limits.len(), MAX_MODEL_LIMITS);
    assert_eq!(r.record("plan", FABLE), None);
    assert_eq!(r.log_lines(), 1);
}

#[test]
fn a_busy_rotator_is_handed_the_record_and_applies_it_as_a_record() {
    let r = root();
    let at = now();
    let state = State::new(&r.rs.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    note_model_limit(&r.rs.root, &n("plan"), at, None, FABLE);
    assert_eq!(handoff::pending(&r.rs).len(), 1, "one hand-off waits");
    assert_eq!(r.record("plan", FABLE), None);
    // The spend wait's reader ignores it: it is not a block.
    assert_eq!(handoff::waiting_for(&r.rs, &n("plan")), None);
    drop(held);
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, at + 1, &mut out);
    let rec = r.record("plan", FABLE).expect("applied");
    assert_eq!((rec.until, rec.stated), (at + 7 * DAY, false));
    assert!(r.ledger().overflow_blocked.is_empty(), "never a block");
    assert!(handoff::pending(&r.rs).is_empty());
}

// --- No silent drop -------------------------------------------------------------------------

#[test]
fn a_host_with_no_rotate_ledger_gets_nothing_created() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    let at = now();
    note_model_limit(&rs.root, &n("plan"), at, Some(at + DAY), FABLE);
    note_unattributed_model(&rs.root, &n("plan"), at, FABLE);
    note_model_no_login(FABLE);
    assert!(!rs.dir.exists(), "a step never creates the rotator's state");
}

#[test]
fn a_model_limit_on_a_login_that_cannot_be_told_gives_one_line_and_no_record() {
    let r = root();
    let at = now();
    note_unattributed_model(&r.rs.root, &n("began"), at, FABLE);
    assert_eq!(r.log_lines(), 1);
    // Issue #3763: with no login at all, the line is on stderr only.
    note_model_no_login(FABLE);
    assert_eq!(r.log_lines(), 1);
    let log = fs::read_to_string(&r.rs.log).unwrap();
    assert!(log.lines().all(|l| l.contains(FABLE.noun())), "{log}");
    assert!(r.ledger().model_limits.is_empty());
    assert!(r.ledger().overflow_blocked.is_empty());
}

#[test]
fn the_line_for_a_step_with_no_profile_root_names_the_model() {
    for m in LimitModel::ALL {
        let line = no_store_model_line(m);
        assert!(line.contains(m.noun()));
        for other in LimitModel::ALL.into_iter().filter(|o| *o != m) {
            assert_ne!(line, no_store_model_line(other));
        }
    }
}

// --- How the ledger loads it ----------------------------------------------------------------

#[test]
fn the_strict_loader_drops_invalid_entries_and_keeps_the_ledger() {
    let r = root();
    let at = now();
    let raw = serde_json::json!({
        "version": 1,
        "model_limits": {
            "plan": {
                "Fable": {"at": at, "until": at + DAY, "stated": true},
                "Haiku": {"at": at, "until": at + DAY},
                "Opus": {"at": at, "until": at - 1},
                "Sonnet": {"at": at, "until": at + 30 * DAY}
            },
            "bad name/": {"Fable": {"at": at, "until": at + DAY}},
            "other": {"fable": {"at": "soon", "until": at + DAY}}
        }
    });
    fs::write(&r.rs.ledger, serde_json::to_vec(&raw).unwrap()).unwrap();
    let l = r.rs.load_ledger().expect("loads").expect("present");
    assert_eq!(l.model_limits.len(), 1);
    assert!(l.model_limits.get("plan", FABLE).is_some());
    // A field of the wrong shape is no records, not a refused ledger.
    let raw = serde_json::json!({"version": 1, "model_limits": 7});
    fs::write(&r.rs.ledger, serde_json::to_vec(&raw).unwrap()).unwrap();
    assert!(r.rs.load_ledger().unwrap().unwrap().model_limits.is_empty());
}

#[test]
fn a_ledger_written_for_an_older_rotator_leaves_the_records_out() {
    let at = now();
    let mut l = RotateLedger::default();
    let rec = ModelLimit {
        at,
        until: at + DAY,
        stated: true,
        credit: false,
    };
    insert(&mut l, &n("plan"), FABLE, rec, at).unwrap();
    assert!(for_older_readers(&l, true).model_limits.is_empty());
    assert_eq!(for_older_readers(&l, false).model_limits.len(), 1);
    let json = serde_json::to_value(for_older_readers(&l, true)).unwrap();
    assert!(json.get("model_limits").is_none());
}

#[test]
fn a_new_record_wakes_the_watch_as_a_new_block_does() {
    let at = now();
    let before = RotateLedger::default();
    let mut after = before.clone();
    let rec = ModelLimit {
        at,
        until: at + DAY,
        stated: true,
        credit: false,
    };
    insert(&mut after, &n("plan"), FABLE, rec, at).unwrap();
    assert!(Blocks::of(&before).differ_at(&Blocks::of(&after), at));
    // One that has ended by then is no change.
    assert!(!Blocks::of(&before).differ_at(&Blocks::of(&after), at + DAY));
}

// --- How a reading presents it --------------------------------------------------------------

fn week(label: &str, used: f64, reset: i64, seen: i64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_text: None,
        resets_at: Some(reset),
        observed_at: Some(seen),
    }
}

/// A reading with room in its session and all-models week and `models`.
fn probe(at: i64, models: Vec<UsageWindow>) -> Probed {
    let mut report = UsageReport::empty(UsageState::Ok);
    report.session = Some(week("session", 20.0, at + 2 * HOUR, at));
    report.week_all = Some(week("all models", 40.0, at + 3 * DAY, at));
    report.week_models = models;
    Probed::from_report(&report)
}

fn ledger_with(login: &str, rec: ModelLimit) -> RotateLedger {
    let mut l = RotateLedger::default();
    insert(&mut l, &n(login), FABLE, rec, rec.at).unwrap();
    l
}

#[test]
fn a_standing_record_reads_as_a_spent_week_for_its_model_only() {
    let at = now();
    let l = ledger_with(
        "plan",
        ModelLimit {
            at,
            until: at + DAY,
            stated: true,
            credit: false,
        },
    );
    let sonnet = week("Sonnet", 30.0, at + 2 * DAY, at + 5);
    let mut p = probe(at, vec![sonnet.clone()]);
    let aggregate = p.aggregate_reading();
    apply(&mut p, &l.model_limits, &n("plan"), at + 10);
    assert!(matches!(p.reading, Reading::Exhausted { .. }));
    assert_eq!(
        p.aggregate_reading(),
        aggregate,
        "session and all models unchanged"
    );
    assert!(p.windows.model_week_reached(100));
    let spent: Vec<&str> = p
        .windows
        .week_models
        .iter()
        .filter(|w| w.used_percentage >= 100.0)
        .map(|w| w.label.as_str())
        .collect();
    assert_eq!(spent, ["Fable"]);
    // Applying it again changes nothing, and the measured weeks come back.
    let once = p.clone();
    apply(&mut p, &l.model_limits, &n("plan"), at + 10);
    assert_eq!(p, once);
    assert_eq!(
        measured(&l.model_limits, "plan", &p.windows.week_models),
        [sonnet]
    );
    // Another login is not touched.
    let mut q = probe(at, Vec::new());
    let before = q.clone();
    apply(&mut q, &l.model_limits, &n("other"), at + 10);
    assert_eq!(q, before);
}

#[test]
fn a_failed_probe_is_not_turned_into_one_with_no_room() {
    let at = now();
    let l = ledger_with(
        "plan",
        ModelLimit {
            at,
            until: at + DAY,
            stated: true,
            credit: false,
        },
    );
    let mut p = probe(at, Vec::new());
    p.reading = Reading::Failed;
    p.unknown = true;
    let before = p.clone();
    apply(&mut p, &l.model_limits, &n("plan"), at + 10);
    assert_eq!(p, before);
}

#[test]
fn a_record_stands_until_its_end_and_a_resetless_one_until_a_week_is_seen() {
    let at = now();
    let stated = ModelLimit {
        at,
        until: at + DAY,
        stated: true,
        credit: false,
    };
    let l = ledger_with("plan", stated);
    assert_eq!(added(&l.model_limits, "plan", &[], at + DAY - 1).len(), 1);
    assert!(added(&l.model_limits, "plan", &[], at + DAY).is_empty());
    let open = ModelLimit {
        at,
        until: at + 7 * DAY,
        stated: false,
        credit: false,
    };
    let l = ledger_with("plan", open);
    let earlier = week("fable", 20.0, at + 2 * DAY, at - 60);
    let later = week("fable", 20.0, at + 2 * DAY, at + 60);
    assert_eq!(
        added(
            &l.model_limits,
            "plan",
            std::slice::from_ref(&earlier),
            at + 120
        )
        .len(),
        1
    );
    assert!(
        added(
            &l.model_limits,
            "plan",
            std::slice::from_ref(&later),
            at + 120
        )
        .is_empty()
    );
    // A stated record is not ended by a week with room.
    let l = ledger_with("plan", stated);
    let more = added(&l.model_limits, "plan", &[later], at + 120);
    assert_eq!(more.len(), 1);
    assert_eq!(
        more[0].label, "fable",
        "the login's own label for the model"
    );
}

#[test]
fn the_cycle_prunes_ended_records_with_one_line_for_a_week_seen() {
    let at = now();
    let mut l = RotateLedger::default();
    let ended = ModelLimit {
        at,
        until: at + HOUR,
        stated: true,
        credit: false,
    };
    let open = ModelLimit {
        at,
        until: at + 7 * DAY,
        stated: false,
        credit: false,
    };
    let stated = ModelLimit {
        at,
        until: at + DAY,
        stated: true,
        credit: false,
    };
    insert(&mut l, &n("gone"), FABLE, ended, at).unwrap();
    insert(&mut l, &n("seen"), FABLE, open, at).unwrap();
    insert(&mut l, &n("kept"), FABLE, stated, at).unwrap();
    let t = at + 2 * HOUR;
    let read = probe(t, vec![week("Fable", 10.0, at + 2 * DAY, t)]);
    let (seen, kept) = (n("seen"), n("kept"));
    let probes = [(&seen, &read), (&kept, &read)];
    let r = root();
    let log = super::super::super::log::RotateLog::open(&r.rs.log, &r.rs.log1).unwrap();
    let mut out = Sink::new(Some(log), false, false);
    assert!(super::prune(&mut l, probes.into_iter(), t, &mut out));
    drop(out);
    assert_eq!(l.model_limits.len(), 1, "only the stated record stands");
    assert!(l.model_limits.get("kept", FABLE).is_some());
    assert_eq!(r.log_lines(), 1, "one line, for the week seen");
    // Nothing more to prune.
    let mut out = Sink::new(None, false, false);
    assert!(!super::prune(&mut l, std::iter::empty(), t, &mut out));
}

// --- The swap record ------------------------------------------------------------------------

#[test]
fn the_swap_record_lists_only_the_models_the_new_login_has_no_room_for() {
    let r = root();
    let t = now();
    let mut l = r.ledger();
    l.live = Some("spare".into());
    let rec = ModelLimit {
        at: t - 600,
        until: t + DAY,
        stated: true,
        credit: false,
    };
    insert(&mut l, &n("spare"), FABLE, rec, t - 600).unwrap();
    r.rs.save_ledger(&l).unwrap();
    let mut p = probe(t, vec![week("Sonnet", 30.0, t + 2 * DAY, t)]);
    apply(&mut p, &l.model_limits, &n("spare"), t);
    let others = [(n("spare"), p.aggregate_reading())];
    let mut quiet = Sink::new(None, false, false);
    let models = (Some(&p.windows), 90);
    let (work, spare) = (n("work"), n("spare"));
    after_swap(
        &r.rs,
        &mut quiet,
        &work,
        &spare,
        &others,
        t - 30,
        t,
        (None, None),
        None,
        models,
        RotatorMove::None,
    );
    let raw = fs::read(r.rs.dir.join(SWAP_FILE)).unwrap();
    assert!(raw.len() < 4096);
    let swap = parse_swap(&raw, t).expect("a valid record");
    assert_eq!(swap.no_room_models, ["Fable"]);
    assert!(swap.has_room(), "its session and all-models week have room");
    assert!(!swap.has_room_for(Some(FABLE)));
    assert!(swap.has_room_for(Some(LimitModel::Sonnet)));
}
