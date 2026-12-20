//! Issue #3663: a step's limit on the live login moves the rotator off it
//! inside the post-swap hold of a failed live probe. Issue #3728, point 13:
//! the failed live probe ends the hold itself, and the swap line names it.
//! Issue #3997: the step's limit is a one-time event the next cycle reads;
//! it counts as no room on the live login (E11), so the move needs no hold
//! cause of its own. Wired from `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real swap, ledger and log
//! under a temporary HOME and profile root, a stubbed probe and a synthetic
//! decision clock. The event is handed on by the step's own writer,
//! `step_block::note_limit`, under the same guarded environment the cycle
//! runs in. Every case runs at 85/90 and at the deployed 95/98 (`BOTH`).

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::damp::FAILED_PROBE_LIMIT;
use crate::commands::profile::rotate::damp::hold_end::{HoldEnd, suffix};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_traced, run_tuned, set_clock, unread,
};
use crate::commands::profile::rotate::ledger::LastCycle;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::{HostModels, Settings};
use crate::commands::profile::rotate::step_block::{handoff, note_limit, note_model_limit};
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

/// A step's limit of `kind` on `who`, with a reset an hour ahead.
fn step_event(fleet: &Fleet, who: &str, kind: LimitKind) {
    as_step(fleet, || {
        note_limit(
            &fleet.e.root,
            &name(who),
            clock(),
            Some(clock() + 3600),
            kind,
        );
    });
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

/// A swap a step's event let through the hold, with the event read once and
/// removed. Issue #3997: no stored mark is left for a later cycle.
fn assert_moved_off(label: &str, f: &Fleet, out: CycleOutcome) {
    assert_swapped(label, f, out);
    assert!(
        handoff::pending(&f.e.rs).is_empty(),
        "{label}: the event is read once"
    );
}

/// The baseline, issue #3728 point 13: with no event, the failed live
/// probe ends the hold.
#[test]
fn without_an_event_the_failed_live_probe_ends_the_hold() {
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
/// line naming the failed probe. No cycle writes a held stay. A limit event
/// on the live login moves it at the next cycle with no count, inside the
/// hold or not (`tests_step_block`, the swap off a login with an event is
/// not held; `tests_issue_2820_cycle`, AC5 (ii)).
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

/// (a), (d) A step's session, week or spend limit on the live login moves
/// the rotator off it inside the hold.
#[test]
fn a_step_limit_on_the_live_login_moves_through_the_hold() {
    for kind in [LimitKind::Session, LimitKind::Weekly, LimitKind::Spend] {
        for (label, s) in BOTH {
            let f = fleet(&["aa"], &[]);
            step_event(&f, "work", kind);
            let (out, _) = held_cycle(&f, s());
            assert_moved_off(&format!("{label} {kind:?}"), &f, out);
        }
    }
}

/// (b) A limit on one model hands on no event. A record for a model the
/// host does not count (`--models`) is no evidence of no room, so the failed
/// probe ends the hold (issue #3728, point 13).
#[test]
fn a_model_limit_on_the_live_login_leaves_the_failed_probe_as_the_cause() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        as_step(&f, || {
            note_model_limit(&f.e.root, &name("work"), clock(), None, LimitModel::Fable);
        });
        let mut s = s();
        s.models = HostModels::of(&[LimitModel::Opus]);
        assert_probe_ended(label, &f, held_cycle(&f, s));
    }
}

/// (b2) Issue #3994: a standing record for a counted model is evidence that
/// the live login has no room although its read failed. The cycle moves on
/// it, as on a limit event, so the failed probe is not what ended the hold,
/// and the swap line names the record.
#[test]
fn a_counted_model_record_with_a_failed_read_moves_on_the_record() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        as_step(&f, || {
            note_model_limit(&f.e.root, &name("work"), clock(), None, LimitModel::Fable);
        });
        let (out, ends) = held_cycle(&f, s());
        assert_swapped(label, &f, out);
        assert_eq!(ends, Vec::new(), "{label}: no hold-end cause");
        let log = f.log();
        assert!(
            log.contains("the live login's read failed and it hit its Fable limit until"),
            "{label}: {log}"
        );
        assert!(!log.contains("held after last swap"), "{label}: {log}");
    }
}

/// (c) A step's limit on a login that is not live leaves the failed probe
/// as the cause (issue #3728, point 13).
#[test]
fn a_step_limit_on_a_login_that_is_not_live_leaves_the_failed_probe_as_the_cause() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        step_event(&f, "bb", LimitKind::Session);
        assert_probe_ended(label, &f, held_cycle(&f, s()));
    }
}

/// The second host's case, part one: the step meets the limit while the
/// rotator holds the lock; the hand-off is read in the next cycle's
/// prelude.
#[test]
fn a_step_limit_written_while_the_lock_is_held_moves_through_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let held = State::new(&f.e.root)
            .unwrap()
            .try_lock(Duration::from_secs(1))
            .unwrap()
            .expect("the test takes the lock first");
        step_event(&f, "work", LimitKind::Session);
        assert_eq!(handoff::pending(&f.e.rs).len(), 1, "{label}: one hand-off");
        drop(held);
        let (out, _) = held_cycle(&f, s());
        assert_moved_off(label, &f, out);
    }
}

/// The second host's case, part two: every candidate's probe returns HTTP
/// 429, and only their last good readings show room.
#[test]
fn a_step_limit_with_every_candidate_at_429_moves_through_the_hold() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        for w in ["aa", "bb"] {
            f.model_week(w, 10.0);
        }
        f.history("aa", 1800, 30, 40);
        f.history("bb", 1800, 50, 50);
        step_event(&f, "work", LimitKind::Session);
        f.set_swapped_at(clock() - SINCE_SWAP);
        let (out, _) = run_traced(
            &f,
            s(),
            unread(),
            &[("aa", unread()), ("bb", unread())],
            &[("aa", ProbeLabel::Http429), ("bb", ProbeLabel::Http429)],
            Mode::Watch,
            &|ctx| ctx.failed_live = FAILED_PROBE_LIMIT - 1,
        );
        assert_moved_off(label, &f, out);
    }
}

/// The same case outside the hold, on a rotator that has run a cycle
/// before: the #3181 bound (the previous cycle's measurement) must not undo
/// the #2820 move on last good readings off a live login with an event.
#[test]
fn a_step_limit_after_an_earlier_cycle_moves_on_last_good_readings() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        for w in ["aa", "bb"] {
            f.model_week(w, 10.0);
        }
        f.history("aa", 1800, 30, 40);
        f.history("bb", 1800, 50, 50);
        step_event(&f, "work", LimitKind::Session);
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

/// Part 2: the root a step hands its limit on under.
#[path = "tests_issue_3663_root.rs"]
mod root;
