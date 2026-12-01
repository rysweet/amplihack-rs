//! Issue #3505: a block a failed step wrote for a session or week limit ends
//! once a reading of that login, taken after the block was written, shows the
//! window it was written for has reset. A block that states no kind stands
//! until its end. Issue #3537: a step's spend or credit block on a plan login
//! ends once a later reading shows both windows below 100%.
//!
//! The cycle tests run the real `run_cycle` on the `tests_issue_2910_fixture`
//! fleet: a private HOME and profile root in a temporary folder, `work` live,
//! and a stand-in usage source (`Ctx.measure`) on the fixture's synthetic
//! clock. The blocks are written by the real step writer, `note_limit_block`.
//! No real login, rotator, usage request or tmux server is used. The tests
//! assert on the outcome, the live login and the ledger, never on wording.
//!
//! Wired from `window_reset.rs`.

use super::{lift, reset_seen};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::ledger::{
    OverflowBlock, RotateLedger, RotateState, for_older_readers,
};
use crate::commands::profile::rotate::log::Sink;
use crate::commands::profile::rotate::overflow_record::block_decided;
use crate::commands::profile::rotate::step_block::note_limit_block;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// A direct reading of both windows, each `(percent used, reset)`, taken in
/// the cycle that decides on it.
fn reading(session: (f64, i64), week: (f64, i64)) -> Probed {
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
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// When the step met the limit: three hours before the cycle, so the window
/// open then resets no later than two hours after it.
fn met() -> i64 {
    clock() - 3 * HOUR
}

/// `held` in a new session window with room: it resets four hours after the
/// cycle, later than one window after the limit was met.
fn new_window() -> Probed {
    reading((10.0, clock() + 4 * HOUR), (30.0, clock() + 3 * DAY))
}

/// `held` with the window open when the limit was met still full.
fn old_window_full() -> Probed {
    reading((100.0, clock() + HOUR), (30.0, clock() + 3 * DAY))
}

/// The block a failed step writes for `held`, met three hours ago and
/// stating a reset two hours after the cycle.
fn step_block(f: &Fleet, kind: LimitKind) {
    note_limit_block(
        &f.e.root,
        &name("held"),
        met(),
        Some(clock() + 2 * HOUR),
        kind,
    );
}

fn block_of(f: &Fleet, who: &str) -> Option<OverflowBlock> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.get(who).cloned()
}

// --- Through whole cycles ------------------------------------------------------------

#[test]
fn a_session_block_ends_once_a_later_reading_shows_a_new_window_with_room() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        step_block(&f, LimitKind::Session);
        assert!(block_of(&f, "held").is_some(), "{label}: the step wrote it");
        let table = [("held", new_window()), ("other", exh(100.0, 50.0))];
        let out = run(&f, s(), rd(96.0, 40.0, None), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("held"), "{label}: a target in this cycle: {log}");
        assert_eq!(block_of(&f, "held"), None, "{label}: pruned: {log}");
    }
}

#[test]
fn a_session_block_stands_while_the_window_it_was_written_for_is_full() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        step_block(&f, LimitKind::Session);
        let before = block_of(&f, "held");
        let table = [("held", old_window_full()), ("other", exh(100.0, 50.0))];
        let out = run(&f, s(), rd(96.0, 40.0, None), &table, &[]);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
        assert_eq!(block_of(&f, "held"), before, "{label}: unchanged: {log}");
    }
}

#[test]
fn an_unstated_block_stands_and_a_plan_logins_spend_or_credit_block_ends_on_room() {
    // Issue #3537: on a plan login a step's spend or credit block now ends on
    // a later reading with room in both windows; a block that states no kind
    // still stands whatever the reading shows.
    type Write = fn(&Fleet);
    let older = |f: &Fleet| {
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        let b = OverflowBlock::spend_limit_until(met(), clock() + 2 * HOUR);
        l.overflow_blocked.insert("held".into(), b);
        f.e.rs.save_ledger(&l).unwrap();
    };
    let cases: [(&str, Write, bool); 3] = [
        ("spend", |f| step_block(f, LimitKind::Spend), true),
        ("credits", |f| step_block(f, LimitKind::Credits), true),
        ("written before #3505", older, false),
    ];
    for (label, s) in BOTH {
        for (case, write, ends) in cases {
            let f = fleet(&["held", "other"], &[]);
            write(&f);
            let before = block_of(&f, "held");
            assert!(before.is_some(), "{label} {case}");
            let table = [("held", new_window()), ("other", exh(100.0, 50.0))];
            let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
            let log = f.log();
            if ends {
                assert_eq!(out, CycleOutcome::Swapped, "{label} {case}: {log}");
                assert!(f.live_is("held"), "{label} {case}: {log}");
                assert_eq!(block_of(&f, "held"), None, "{label} {case}: {log}");
            } else {
                assert_ne!(out, CycleOutcome::Swapped, "{label} {case}: {log}");
                assert!(f.live_is("work"), "{label} {case}: {log}");
                assert_eq!(block_of(&f, "held"), before, "{label} {case}: {log}");
            }
        }
    }
}

#[test]
fn with_every_other_login_unusable_the_rotator_swaps_to_the_unblocked_login_at_once() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "full", "ceiling", "spent"], &[]);
        step_block(&f, LimitKind::Session);
        // A block that states no kind, which no reading ends (issue #3537
        // ends a step's spend block on a plan login with room).
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        let spent = OverflowBlock::spend_limit_until(met(), clock() + DAY);
        l.overflow_blocked.insert("spent".into(), spent);
        f.e.rs.save_ledger(&l).unwrap();
        let table = [
            ("held", new_window()),
            ("full", exh(100.0, 50.0)),
            ("ceiling", rd(10.0, 97.0, None)),
            ("spent", rd(0.0, 10.0, None)),
        ];
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("held"), "{label}: {log}");
        assert_eq!(block_of(&f, "held"), None, "{label}: {log}");
        assert!(block_of(&f, "spent").is_some(), "{label}: {log}");
    }
}

// --- The rule on its own --------------------------------------------------------------

#[test]
fn only_a_later_reading_of_a_new_window_with_room_ends_a_session_or_week_block() {
    const AT: i64 = 1_800_000_000;
    let block = |kind: Option<&str>| OverflowBlock {
        kind: kind.map(str::to_string),
        ..OverflowBlock::spend_limit_until(AT, AT + 4 * HOUR)
    };
    let at = |p: Probed, observed_at: i64, carried: bool| Probed {
        observed_at: Some(observed_at),
        carried,
        ..p
    };
    let week_new = reading((10.0, AT + 3 * HOUR), (20.0, AT + 8 * DAY));
    let session_new = reading((10.0, AT + 6 * HOUR), (20.0, AT + 6 * DAY));
    let measured = AT + HOUR;
    let cases: [(&str, Option<&str>, Probed, bool); 10] = [
        (
            "session, new window",
            Some("session_limit"),
            session_new.clone(),
            true,
        ),
        (
            "week, new window",
            Some("week_limit"),
            week_new.clone(),
            true,
        ),
        (
            "week, only the session reset",
            Some("week_limit"),
            session_new.clone(),
            false,
        ),
        (
            "session, old window at 99",
            Some("session_limit"),
            reading((99.0, AT + 2 * HOUR), (20.0, AT + DAY)),
            false,
        ),
        (
            "session, new window full",
            Some("session_limit"),
            reading((100.0, AT + 6 * HOUR), (20.0, AT + DAY)),
            false,
        ),
        (
            "read before the block",
            Some("session_limit"),
            at(session_new.clone(), AT - 1, false),
            false,
        ),
        (
            "kept reading after it",
            Some("session_limit"),
            at(session_new.clone(), AT + 60, true),
            true,
        ),
        (
            "failed probe",
            Some("session_limit"),
            Probed::failed(),
            false,
        ),
        (
            "unknown kind",
            Some("future_limit"),
            session_new.clone(),
            false,
        ),
        ("no kind", None, session_new.clone(), false),
    ];
    for (case, kind, p, ends) in cases {
        let seen = reset_seen(&block(kind), &p, measured);
        assert_eq!(seen.is_some(), ends, "{case}: {seen:?}");
    }
    // An ended block now ends at the reading's time, so the loader's span rule
    // still holds and every reader sees it ended.
    let mut blocks = BTreeMap::from([("held".to_string(), block(Some("session_limit")))]);
    let held = ProfileName::parse("held").unwrap();
    let ended = lift(
        &mut blocks,
        [(&held, &session_new)],
        measured,
        AT + 2 * HOUR,
    );
    assert_eq!(ended.len(), 1);
    assert_eq!(blocks["held"].until, measured);
}

#[test]
fn a_credit_logins_session_full_block_stands_whatever_a_later_reading_shows() {
    // Issue #3504: the cycle blocks a live credit login whose session window
    // is full until that window resets. The rotator writes that block itself,
    // so a later reading with room does not end it.
    const AT: i64 = 1_800_000_000;
    let credit = ProfileName::parse("credit").unwrap();
    let full = reading((100.0, AT + 4 * HOUR), (40.0, AT + 3 * DAY));
    let mut l = RotateLedger::default();
    let mut out = Sink::new(None, false, false);
    let names = std::slice::from_ref(&credit);
    assert!(block_decided(
        &mut out,
        &mut l,
        names,
        Some((&credit, &full)),
        AT
    ));
    let before = l.overflow_blocked["credit"].clone();
    // Read an hour later, in a new session window with room, while the block
    // still stands: the reading that ends a step-written session block.
    let later = reading((10.0, AT + 6 * HOUR), (40.0, AT + 3 * DAY));
    let measured = AT + HOUR;
    let now = AT + 2 * HOUR;
    assert!(now < before.until, "the block stands at {now}: {before:?}");
    let step = OverflowBlock {
        kind: Some("session_limit".into()),
        ..before.clone()
    };
    assert!(reset_seen(&step, &later, measured).is_some());
    let ended = lift(&mut l.overflow_blocked, [(&credit, &later)], measured, now);
    assert!(ended.is_empty(), "{ended:?}");
    assert_eq!(l.overflow_blocked["credit"], before);
}

// --- The record --------------------------------------------------------------------------

/// A block as every reader before #3505 declares it (#1695): unknown fields
/// are ignored, as serde does by default.
#[derive(serde::Deserialize)]
struct OlderBlock {
    at: i64,
    until: i64,
    reason: String,
}

#[test]
fn the_record_states_its_kind_in_a_form_older_readers_load() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger::default()).unwrap();
    const AT: i64 = 1_800_000_000;
    note_limit_block(
        tmp.path(),
        &name("held"),
        AT,
        Some(AT + HOUR),
        LimitKind::Session,
    );
    let l = rs.load_ledger().unwrap().expect("it loads");
    let b = &l.overflow_blocked["held"];
    assert_eq!(b.reason, "spend_limit");
    assert_eq!(b.kind.as_deref(), Some("session_limit"));
    let kept = for_older_readers(&l, true);
    assert_eq!(
        kept.overflow_blocked["held"], *b,
        "kept for an older rotator"
    );
    let raw: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&rs.ledger).unwrap()).unwrap();
    let older: OlderBlock =
        serde_json::from_value(raw["overflow_blocked"]["held"].clone()).unwrap();
    assert_eq!((older.at, older.until), (AT, AT + HOUR));
    assert_eq!(older.reason, "spend_limit");
}
