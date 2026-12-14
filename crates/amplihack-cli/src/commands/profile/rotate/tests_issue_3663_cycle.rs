//! Issue #3663: a step's session or week limit block on the live login ends
//! the post-swap hold of a failed live probe. Issue #3728, point 13: the
//! failed live probe ends the hold itself, and the swap line names it.
//! Wired from `prelude.rs`.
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
    BOTH, Fleet, clock, fleet, name, run_traced, run_tuned, set_clock, unread,
};
use crate::commands::profile::rotate::ledger::LastCycle;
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

/// Issue #3728, point 13: the failed live probe ends the hold. The cycle
/// moves to `aa`, records the failed probe as what ended the hold, names it
/// on the swap line, and writes no held stay.
fn assert_probe_ended(label: &str, f: &Fleet, (out, ends): (CycleOutcome, Vec<HoldEnd>)) {
    assert_swapped(label, f, out);
    let want = HoldEnd::ProbeFailed {
        count: FAILED_PROBE_LIMIT,
    };
    assert_eq!(ends, vec![want], "{label}: the recorded cause");
    let log = f.log();
    assert!(
        log.contains(&suffix(Some(&want), &name("work"))),
        "{label}: {log}"
    );
    assert!(!log.contains("held after last swap"), "{label}: {log}");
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

/// The baseline, issue #3728 point 13: with no block, the failed live
/// probe ends the hold.
#[test]
fn without_a_block_the_failed_live_probe_ends_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        assert_probe_ended(label, &f, held_cycle(&f, s()));
    }
}

/// Issue #3728, point 13, in the reading the maintainer accepted on the
/// issue: a swap, then the live probe fails inside the hold. "The next
/// cycle may move" means the failure that ends the existing count
/// (`FAILED_PROBE_LIMIT`, which predates the issue) moves the rotator, as
/// outside the hold. The first two failures stay, since one refused read
/// says nothing of the live login's room; the third moves at once, its swap
/// line naming the failed probe. No cycle writes a held stay. A recorded
/// limit on the live login moves it at the next cycle with no count, inside
/// the hold or not (`tests_step_block`, the swap off a blocked login is not
/// held; `tests_issue_2820_cycle`, AC5 (ii)).
#[test]
fn a_swap_then_a_failed_live_probe_inside_the_hold_moves_and_names_it() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        let t0 = clock();
        let table = [("aa", rd(10.0, 20.0, None)), ("bb", rd(30.0, 40.0, None))];
        let out = run_tuned(
            &f,
            s(),
            rd(99.0, 40.0, None),
            &table,
            &[],
            Mode::Watch,
            &|_| {},
        );
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {}", f.log());
        assert!(f.live_is("aa"), "{label}: {}", f.log());
        let table = [("work", rd(99.0, 40.0, None)), ("bb", rd(30.0, 40.0, None))];
        let mut got = Vec::new();
        for k in 1..=FAILED_PROBE_LIMIT {
            set_clock(t0 + 60 * i64::from(k));
            let before = k - 1;
            let tune = move |ctx: &mut crate::commands::profile::rotate::cycle::Ctx| {
                ctx.failed_live = before;
            };
            got.push(run_traced(
                &f,
                s(),
                unread(),
                &table,
                &[],
                Mode::Watch,
                &tune,
            ));
        }
        set_clock(t0);
        let log = f.log();
        for (k, (out, ends)) in got.iter().take(2).enumerate() {
            assert_eq!(
                *out,
                CycleOutcome::StayedUnread,
                "{label} k={}: {log}",
                k + 1
            );
            assert!(ends.is_empty(), "{label}: {ends:?}");
        }
        let (out, ends) = got.pop().expect("the third cycle");
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("bb"), "{label}: {log}");
        let want = HoldEnd::ProbeFailed {
            count: FAILED_PROBE_LIMIT,
        };
        assert_eq!(ends, vec![want], "{label}");
        let swap = log.lines().filter(|l| l.contains(" swap aa->bb "));
        let swap: Vec<&str> = swap.collect();
        assert_eq!(swap.len(), 1, "{label}: {log}");
        assert!(
            swap[0].contains("reason=failed-probe"),
            "{label}: {}",
            swap[0]
        );
        assert!(
            swap[0].ends_with(&suffix(Some(&want), &name("aa"))),
            "{label}: {}",
            swap[0]
        );
        assert!(!log.contains("held after last swap"), "{label}: {log}");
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

/// (b) A limit on one model writes no block, so no step cause: the failed
/// probe ends the hold (issue #3728, point 13).
#[test]
fn a_model_limit_on_the_live_login_leaves_the_failed_probe_as_the_cause() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        as_step(&f, || {
            note_model_limit(&f.e.root, &name("work"), clock(), None, LimitModel::Fable);
        });
        assert_probe_ended(label, &f, held_cycle(&f, s()));
    }
}

/// (c) A step's block on a login that is not live is no step cause: the
/// failed probe ends the hold (issue #3728, point 13).
#[test]
fn a_step_block_on_a_login_that_is_not_live_leaves_the_failed_probe_as_the_cause() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        step_block(&f, "bb", LimitKind::Session);
        assert_probe_ended(label, &f, held_cycle(&f, s()));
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
/// 429, and only their last good readings show room. Issue #3848: a last
/// good reading is never the figure a swap is made on, so the rotator stays
/// on the blocked live login.
#[test]
fn a_step_block_with_every_candidate_at_429_stays() {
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
        assert_stayed(label, &f, got.0);
    }
}

/// No swap: the live login is still `work`.
fn assert_stayed(label: &str, f: &Fleet, out: CycleOutcome) {
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(f.live_is("work"), "{label}: {log}");
}

/// The same case outside the hold, on a rotator that has run a cycle
/// before. Issue #3848 withdraws the #2820 move on last good readings off a
/// blocked live login: with every candidate at 429 the rotator stays.
#[test]
fn a_step_block_after_an_earlier_cycle_stays_when_every_read_answers_429() {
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
        assert_stayed(label, &f, out);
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
