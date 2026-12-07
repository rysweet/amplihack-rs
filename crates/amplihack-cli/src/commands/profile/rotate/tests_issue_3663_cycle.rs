//! Issue #3663: a step's session or week limit block on the live login ends
//! the post-swap hold of a failed live probe. Wired from `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real swap, ledger and log
//! under a temporary HOME and profile root, a stubbed probe and a synthetic
//! decision clock. The block is written by the step's own writer,
//! `step_block::note_limit_block`, under the same guarded environment the
//! cycle runs in. Every case runs at 85/90 and at the deployed 95/98
//! (`BOTH`).

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::damp::FAILED_PROBE_LIMIT;
use crate::commands::profile::rotate::damp::hold_end::{HoldEnd, suffix};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_traced, run_tuned, unread,
};
use crate::commands::profile::rotate::ledger::LastCycle;
use crate::commands::profile::rotate::log::msg;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::spend_blocks::{SESSION_LIMIT, WEEK_LIMIT};
use crate::commands::profile::rotate::step_block::{handoff, note_limit_block, note_model_limit};
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};
use crate::test_support::{EnvGuard, env_lock};
use std::time::Duration;

/// Ten minutes after the last swap: inside the one-hour hold of `BOTH`.
const SINCE_SWAP: i64 = 600;

/// Runs `f` with HOME and the profile root on the fleet's folders, as a
/// step on the same host would see them.
fn as_step(fleet: &Fleet, f: impl FnOnce()) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", fleet.e.home.to_str().unwrap()),
        (
            "AMPLIHACK_CLAUDE_PROFILE_ROOT",
            fleet.e.root.to_str().unwrap(),
        ),
    ]);
    g.clear("CLAUDE_CONFIG_DIR");
    g.clear("AMPLIHACK_HOME");
    g.clear("CODEX_HOME");
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    f();
}

/// When every step block in these tests ends.
fn until() -> i64 {
    clock() + 3600
}

fn step_block(fleet: &Fleet, who: &str, kind: LimitKind) {
    as_step(fleet, || {
        note_limit_block(&fleet.e.root, &name(who), clock(), Some(until()), kind);
    });
}

/// The cause a step's `kind` block on the live login records.
fn step_end(kind: &'static str) -> Vec<HoldEnd> {
    vec![HoldEnd::StepLimit {
        kind,
        until: until(),
    }]
}

/// One cycle inside the hold, with the live probe failed for the
/// `FAILED_PROBE_LIMIT`th time in a row and one candidate read fresh with
/// room.
fn held_cycle(f: &Fleet, s: Settings) -> (CycleOutcome, Vec<HoldEnd>) {
    f.set_swapped_at(clock() - SINCE_SWAP);
    run_traced(
        f,
        s,
        unread(),
        &[("aa", rd(30.0, 40.0, None))],
        &[],
        Mode::Watch,
        &|ctx| ctx.failed_live = FAILED_PROBE_LIMIT - 1,
    )
}

/// A held stay on an unread live login: no swap, the live login kept, no
/// hold end recorded, and the held stay's note in the log (no silent stay).
fn assert_held(label: &str, f: &Fleet, s: &Settings, (out, ends): (CycleOutcome, Vec<HoldEnd>)) {
    let log = f.log();
    assert_eq!(out, CycleOutcome::StayedUnread, "{label}: {log}");
    assert!(f.live_is("work"), "{label}: {log}");
    assert!(ends.is_empty(), "{label}: {ends:?}");
    let left = s.hold - u64::try_from(SINCE_SWAP).unwrap();
    let note = msg::stay_held_failed(left);
    assert!(log.contains(&note), "{label}: the held stay's note: {log}");
}

fn assert_swapped(label: &str, f: &Fleet, out: CycleOutcome) {
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(f.live_is("aa"), "{label}: {log}");
}

/// A swap that a step's block let through the hold, with its cause, and
/// the swap line ending as `suffix` writes that cause.
fn assert_ended(label: &str, f: &Fleet, got: (CycleOutcome, Vec<HoldEnd>), want: Vec<HoldEnd>) {
    assert_swapped(label, f, got.0);
    assert_eq!(got.1, want, "{label}: the recorded cause");
    let line = suffix(want.first(), &name("work"));
    assert!(
        f.log().contains(&line),
        "{label}: the swap line: {}",
        f.log()
    );
}

/// The baseline: with no block, the hold keeps the live login.
#[test]
fn without_a_block_the_hold_keeps_the_live_login() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let s = s();
        assert_held(label, &f, &s, held_cycle(&f, s));
    }
}

/// (a) A step's session block on the live login ends the hold.
#[test]
fn a_step_session_block_on_the_live_login_ends_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        step_block(&f, "work", LimitKind::Session);
        let got = held_cycle(&f, s());
        assert_ended(label, &f, got, step_end(SESSION_LIMIT));
    }
}

/// (d) A step's week block on the live login ends the hold.
#[test]
fn a_step_week_block_on_the_live_login_ends_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        step_block(&f, "work", LimitKind::Weekly);
        let got = held_cycle(&f, s());
        assert_ended(label, &f, got, step_end(WEEK_LIMIT));
    }
}

/// (b) A limit on one model writes no block, so the hold stands.
#[test]
fn a_model_limit_on_the_live_login_leaves_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        as_step(&f, || {
            note_model_limit(&f.e.root, &name("work"), clock(), None, LimitModel::Fable);
        });
        let s = s();
        assert_held(label, &f, &s, held_cycle(&f, s));
    }
}

/// (c) A step's block on a login that is not live leaves the hold.
#[test]
fn a_step_block_on_a_login_that_is_not_live_leaves_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        step_block(&f, "bb", LimitKind::Session);
        let s = s();
        assert_held(label, &f, &s, held_cycle(&f, s));
    }
}

/// The second host's case, part one: the step meets the limit while the
/// rotator holds the lock, so the block is handed on and applied in the
/// next cycle's prelude.
#[test]
fn a_step_block_handed_on_under_the_lock_ends_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let held = State::new(&f.e.root)
            .unwrap()
            .try_lock(Duration::from_secs(1))
            .unwrap()
            .expect("the test takes the lock first");
        step_block(&f, "work", LimitKind::Session);
        assert_eq!(handoff::pending(&f.e.rs).len(), 1, "{label}: one hand-off");
        drop(held);
        let got = held_cycle(&f, s());
        assert_ended(label, &f, got, step_end(SESSION_LIMIT));
    }
}

/// The second host's case, part two: every candidate's probe returns HTTP
/// 429, and only their last good readings show room.
#[test]
fn a_step_block_with_every_candidate_at_429_ends_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        for w in ["aa", "bb"] {
            f.model_week(w, 10.0);
        }
        f.history("aa", 1800, 30, 40);
        f.history("bb", 1800, 50, 50);
        step_block(&f, "work", LimitKind::Session);
        f.set_swapped_at(clock() - SINCE_SWAP);
        let got = run_traced(
            &f,
            s(),
            unread(),
            &[("aa", unread()), ("bb", unread())],
            &[("aa", ProbeLabel::Http429), ("bb", ProbeLabel::Http429)],
            Mode::Watch,
            &|ctx| ctx.failed_live = FAILED_PROBE_LIMIT - 1,
        );
        assert_ended(label, &f, got, step_end(SESSION_LIMIT));
    }
}

/// The same case outside the hold, on a rotator that has run a cycle
/// before: the #3181 bound (the previous cycle's measurement) must not undo
/// the #2820 move on last good readings off a blocked live login.
#[test]
fn a_step_block_after_an_earlier_cycle_moves_on_last_good_readings() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        for w in ["aa", "bb"] {
            f.model_week(w, 10.0);
        }
        f.history("aa", 1800, 30, 40);
        f.history("bb", 1800, 50, 50);
        step_block(&f, "work", LimitKind::Session);
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        l.last_cycle = Some(LastCycle {
            at: clock() - 60,
            measured_at: Some(clock() - 70),
            outcome: "stayed".into(),
            overflow: None,
            live_room: None,
        });
        f.e.rs.save_ledger(&l).unwrap();
        let out = run_tuned(
            &f,
            s(),
            rd(94.0, 75.0, None),
            &[("aa", unread()), ("bb", unread())],
            &[("aa", ProbeLabel::Http429), ("bb", ProbeLabel::Http429)],
            Mode::Watch,
            &|_| {},
        );
        assert_swapped(label, &f, out);
    }
}

/// A step's spend-limit block on the live login keeps today's behaviour:
/// any standing block is no room (E11), so the swap goes ahead, and it
/// records no step session or week cause.
#[test]
fn a_step_spend_block_on_the_live_login_records_no_hold_end() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        step_block(&f, "work", LimitKind::Spend);
        let (out, ends) = held_cycle(&f, s());
        assert_swapped(label, &f, out);
        assert!(ends.is_empty(), "{label}: {ends:?}");
    }
}

/// A block with no kind, as the rotator writes, keeps today's behaviour.
#[test]
fn a_block_with_no_kind_on_the_live_login_records_no_hold_end() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        f.block("work", SESSION_LIMIT, until());
        let (out, ends) = held_cycle(&f, s());
        assert_swapped(label, &f, out);
        assert!(ends.is_empty(), "{label}: {ends:?}");
    }
}

/// Part 2: the root a step writes its block under.
#[path = "tests_issue_3663_root.rs"]
mod root;
