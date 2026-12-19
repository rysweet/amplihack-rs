//! Issue #3537: a step's limit message on a credit login, and a limit on one
//! model, write no block; a step's block on a plan login ends once a reading
//! taken after it shows both windows below 100%.
//!
//! The step tests call the real step writer (`note_limit_block`,
//! `note_model_limit`) and the rotator's hand-off reader on a private profile
//! root in a temporary folder. The cycle tests run the real `run_cycle` on
//! the `tests_issue_2910_fixture` fleet: a private HOME and profile root in a
//! temporary folder, `work` live, and a stand-in usage source on the
//! fixture's synthetic clock. No real login, rotator or usage request is
//! used. The tests assert on the ledger, the live login and the number of
//! log lines; none pins the wording of a line.
//!
//! Wired from `window_reset.rs`.

use super::lift_plan;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, lines_with, name, run,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateLedger, RotateState};
use crate::commands::profile::rotate::log::{Sink, msg};
use crate::commands::profile::rotate::step_block::{handoff, note_limit_block, note_model_limit};
use crate::commands::profile::rotate::tests_issue_1870::exh;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel, limit_model};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

struct Root {
    _tmp: tempfile::TempDir,
    rs: RotateState,
}

/// A private profile root with an empty rotate ledger, as on a host where the
/// rotator runs, and `credit` marked in `overflow=`.
fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger::default()).unwrap();
    config::update(tmp.path(), ReadMode::Editable, |c| {
        c.overflow.push(OverflowEntry::new(n("credit"), 1));
        Ok(())
    })
    .unwrap();
    Root { _tmp: tmp, rs }
}

impl Root {
    fn blocks(&self) -> BTreeMap<String, OverflowBlock> {
        self.rs.load_ledger().unwrap().unwrap().overflow_blocked
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.rs.log).unwrap_or_default()
    }
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

// --- (a) A credit login ------------------------------------------------------------------

#[test]
fn a_weekly_or_credits_message_on_a_credit_login_writes_no_block() {
    let r = root();
    let at = now();
    for kind in [LimitKind::Weekly, LimitKind::Credits] {
        note_limit_block(&r.rs.root, &n("credit"), at, Some(at + 4 * DAY), kind);
        assert_eq!(r.blocks().get("credit"), None, "{kind:?}");
    }
    // A message that states no reset gets the same one line.
    note_limit_block(&r.rs.root, &n("credit"), at, None, LimitKind::Weekly);
    assert!(r.blocks().is_empty());
    // Issue #3627: a spend limit writes a block on a credit login that is
    // not live, with its ALERT line.
    note_limit_block(
        &r.rs.root,
        &n("credit"),
        at,
        Some(at + 4 * DAY),
        LimitKind::Spend,
    );
    assert!(r.blocks().contains_key("credit"), "spend");
    let log = r.log();
    let lines = |kind| lines_with(&log, &msg::step_limit_on_credit_login(&n("credit"), kind)).len();
    assert_eq!(lines(LimitKind::Weekly), 2, "{log}");
    assert_eq!(lines(LimitKind::Credits), 1, "{log}");
    assert_eq!(log.lines().count(), 4, "one line for each message: {log}");
}

#[test]
fn a_handed_on_block_for_a_credit_login_is_not_applied() {
    // A hand-off an earlier binary wrote while the rotator held the lock.
    let r = root();
    let at = now();
    let state = State::new(&r.rs.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("free");
    assert!(handoff::hand_on(
        &r.rs,
        &n("credit"),
        at,
        at + DAY,
        LimitKind::Weekly
    ));
    assert!(handoff::hand_on(
        &r.rs,
        &n("plan"),
        at,
        at + DAY,
        LimitKind::Weekly
    ));
    drop(held);
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, at + 1, &mut out);
    let blocks = r.blocks();
    assert!(!blocks.contains_key("credit"), "{blocks:?}");
    assert!(
        blocks.contains_key("plan"),
        "a plan login's is applied: {blocks:?}"
    );
    assert!(handoff::pending(&r.rs).is_empty());
}

// --- (e) and (f) A plan login -------------------------------------------------------------

/// The 30 November message, a spend limit that states the Fable limit.
const FABLE: &str = "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets Dec 6, 5pm (UTC). Switch to another model to continue.";

#[test]
fn a_fable_limit_message_on_a_plan_login_writes_no_block() {
    assert_eq!(limit_model(FABLE.as_bytes(), b""), Some(LimitModel::Fable));
    for model in [LimitModel::Fable, LimitModel::Opus, LimitModel::Sonnet] {
        let r = root();
        // Issue #3706: it is recorded for the model, until its end.
        let at = now();
        note_model_limit(&r.rs.root, &n("plan"), at, None, model);
        assert!(r.blocks().is_empty(), "{model:?}");
        let log = r.log();
        let line = msg::step_model_limit(&n("plan"), model, at + 7 * DAY);
        assert_eq!(lines_with(&log, &line).len(), 1, "{model:?}: {log}");
    }
    // Limits on the login name no model.
    for line in [
        "You've hit your weekly limit \u{b7} resets Dec 5, 11pm (UTC)",
        "You've hit your individual spend limit \u{b7} 3 of 3 used \u{b7} your weekly limit resets Dec 6, 5pm (UTC)",
        "You've hit your session limit \u{b7} resets 4pm (UTC)",
    ] {
        assert_eq!(limit_model(line.as_bytes(), b""), None, "{line}");
    }
}

#[test]
fn a_session_limit_message_on_a_plan_login_writes_its_block() {
    let r = root();
    let at = now();
    note_limit_block(
        &r.rs.root,
        &n("plan"),
        at,
        Some(at + 2 * HOUR),
        LimitKind::Session,
    );
    let b = r.blocks().get("plan").cloned().expect("written as before");
    assert_eq!(b.kind.as_deref(), Some("session_limit"));
    assert_eq!((b.at, b.until), (at, at + 2 * HOUR));
}

// --- (b), (c) and (d) The cycle -----------------------------------------------------------

/// When the step met the limit: three hours before the cycle.
fn met() -> i64 {
    clock() - 3 * HOUR
}

/// A step's spend block on `who`, written at [`met`] until the first of
/// next month, as a spend limit with no stated reset is.
fn step_spend_block(f: &Fleet, who: &str) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.insert(
        who.into(),
        OverflowBlock {
            model: None,
            at: met(),
            until: met() + 20 * DAY,
            reason: "spend_limit".into(),
            kind: Some("spend_limit".into()),
        },
    );
    f.e.rs.save_ledger(&l).unwrap();
}

fn block_of(f: &Fleet, who: &str) -> Option<OverflowBlock> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.get(who).cloned()
}

/// A direct reading of both windows, each `(percent used, reset)`, taken
/// `observed` (a passive reading) or in the cycle (`None`).
fn reading(session: (f64, i64), week: (f64, i64), observed: Option<i64>) -> Probed {
    let win = |(used, reset): (f64, i64)| {
        Some(Win {
            used,
            resets_at: Some(reset),
        })
    };
    let reading = if session.0 >= 100.0 || week.0 >= 100.0 {
        Reading::Exhausted {
            session: Some(session.0),
            week: Some(week.0),
        }
    } else {
        Reading::Measured {
            session: session.0,
            week: week.0,
        }
    };
    Probed {
        reading,
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: observed,
        carried: false,
        passive: observed.is_some(),
    }
}

#[test]
fn a_spend_block_on_a_plan_login_ends_once_a_later_reading_shows_room() {
    for (label, s) in BOTH {
        let f = fleet(&["plan", "other"], &[]);
        step_spend_block(&f, "plan");
        let room = reading((20.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY), None);
        let table = [("plan", room), ("other", exh(100.0, 50.0))];
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(
            block_of(&f, "plan"),
            None,
            "{label}: ended and pruned: {log}"
        );
        let line = msg::block_room_seen(&name("plan"));
        assert_eq!(lines_with(&log, &line).len(), 1, "{label}: one line: {log}");
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(
            f.live_is("plan"),
            "{label}: a target in the same cycle: {log}"
        );
    }
}

#[test]
fn a_spend_block_on_a_plan_login_with_its_week_full_stands() {
    for (label, s) in BOTH {
        let f = fleet(&["plan", "other"], &[]);
        step_spend_block(&f, "plan");
        let before = block_of(&f, "plan");
        let full = reading((20.0, clock() + 4 * HOUR), (100.0, clock() + 3 * DAY), None);
        let table = [("plan", full), ("other", exh(100.0, 50.0))];
        run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "plan"), before, "{label}: {log}");
        assert!(lines_with(&log, "unblock:").is_empty(), "{label}: {log}");
        assert!(!f.live_is("plan"), "{label}: {log}");
    }
}

#[test]
fn a_spend_block_on_a_plan_login_stands_on_a_reading_taken_before_it() {
    for (label, s) in BOTH {
        let f = fleet(&["plan", "other"], &[]);
        step_spend_block(&f, "plan");
        let before = block_of(&f, "plan");
        let early = Some(met() - 60);
        let room = reading((20.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY), early);
        let table = [("plan", room), ("other", exh(100.0, 50.0))];
        run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "plan"), before, "{label}: {log}");
        assert!(!f.live_is("plan"), "{label}: {log}");
    }
}

#[test]
fn only_a_step_block_on_a_plan_login_is_ended_by_room() {
    let (at, measured, now) = (
        1_800_000_000,
        1_800_000_000 + HOUR,
        1_800_000_000 + 2 * HOUR,
    );
    let room = reading((20.0, now + HOUR), (41.0, now + 3 * DAY), None);
    let block = |kind: Option<&str>, reason: &str| OverflowBlock {
        model: None,
        at,
        until: at + 20 * DAY,
        reason: reason.into(),
        kind: kind.map(str::to_string),
    };
    let cases: [(&str, OverflowBlock, Probed, bool); 8] = [
        (
            "spend",
            block(Some("spend_limit"), "spend_limit"),
            room.clone(),
            true,
        ),
        (
            "credit",
            block(Some("credit_limit"), "spend_limit"),
            room.clone(),
            true,
        ),
        (
            "week",
            block(Some("week_limit"), "spend_limit"),
            room.clone(),
            true,
        ),
        (
            "rotator's own",
            block(None, "spend_limit"),
            room.clone(),
            false,
        ),
        (
            "unknown kind",
            block(Some("later_kind"), "spend_limit"),
            room.clone(),
            false,
        ),
        ("API key", block(None, "key_exhausted"), room.clone(), false),
        (
            "failed probe",
            block(Some("spend_limit"), "spend_limit"),
            Probed::failed(),
            false,
        ),
        (
            "spend limit seen",
            block(Some("spend_limit"), "spend_limit"),
            Probed {
                spend_limit: true,
                ..room.clone()
            },
            false,
        ),
    ];
    for (case, b, p, ends) in cases {
        let plan = n("plan");
        let mut blocks = BTreeMap::from([("plan".to_string(), b.clone())]);
        let ended = lift_plan(
            (&mut blocks, &Default::default()),
            [(&plan, &p)],
            &[],
            measured,
            now,
        );
        assert_eq!(ended.len() == 1, ends, "{case}");
        // A login in the overflow order is never ended by this rule.
        let mut blocks = BTreeMap::from([("plan".to_string(), b)]);
        let order = [plan.clone()];
        let ended = lift_plan(
            (&mut blocks, &Default::default()),
            [(&plan, &p)],
            &order,
            measured,
            now,
        );
        assert!(ended.is_empty(), "{case}");
    }
}

/// Issue #3392: a session stop on the live plan login, handed to the rotator
/// (`profile note-limit`), writes a step's session block on that login. The
/// cycle the block starts reads the live login fresh. When that reading,
/// taken after the block's `at`, shows both windows below 100%, it prevails:
/// the block ends and the rotator stays.
#[test]
fn issue_3392_a_live_session_block_ends_on_the_cycles_fresh_reading_with_room() {
    for (label, s) in BOTH {
        let f = fleet(&["other"], &[]);
        let at = clock() - 1;
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        let block = OverflowBlock {
            model: None,
            at,
            until: at + 2 * HOUR,
            reason: "spend_limit".into(),
            kind: Some("session_limit".into()),
        };
        l.overflow_blocked.insert("work".into(), block);
        f.e.rs.save_ledger(&l).unwrap();
        let live = reading((20.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY), None);
        let other = reading((10.0, clock() + 4 * HOUR), (20.0, clock() + 3 * DAY), None);
        let out = run(&f, s(), live, &[("other", other)], &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "work"), None, "{label}: ended: {log}");
        let line = msg::block_room_seen(&name("work"));
        assert_eq!(lines_with(&log, &line).len(), 1, "{label}: one line: {log}");
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: the rotator stays: {log}");
    }
}
