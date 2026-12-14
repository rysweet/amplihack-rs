//! Issue #3691: a due swap is not lost when the confirming reread of the
//! target is unreadable. Wired from `prelude.rs`.
//!
//! A swap is due when the live login has a standing recorded block, or the
//! decision moves it at its threshold (`Reason::Threshold`) or on its
//! projection (`Reason::Projected`). When such a swap's target reads unknown
//! (HTTP 429, or a read still running), the gate takes the reading the
//! decision used, within issue #2820's bounds (recent, a known per-model
//! week, none at `--week-at`), and the swap line says it was not confirmed
//! and how old that reading was. A swap that is not due is unchanged: an
//! unknown target is rejected and the cycle stays.
//!
//! A target whose read is still running in this cycle is joined, not
//! rejected unread: the gate waits for that read's own result (no timer)
//! and confirms on it; with nothing in flight it reads the target again.
//!
//! The fixture is `tests_issue_2910_fixture`: the real swap, ledger and log
//! under a temporary HOME and profile root, a stubbed measurement and a
//! synthetic decision clock. Nothing reads a login, starts `claude` or uses
//! the network.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run, run_tuned, unread,
};
use crate::commands::profile::rotate::inflight::{InFlight, Key, max_age};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::usage_cmd::Probe;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use std::cell::Cell;
use std::sync::Mutex;
use std::time::Duration;

const LABELS: &[(&str, ProbeLabel)] = &[("aa", ProbeLabel::Http429), ("bb", ProbeLabel::Http429)];

/// Two candidates known only from readings `age` seconds old, with stored
/// per-model weeks below `--week-at`.
fn two_known(f: &Fleet, age: i64) {
    f.history("aa", age, 30, 40);
    f.history("bb", age, 50, 50);
    f.model_week("aa", 10.0);
    f.model_week("bb", 10.0);
}

fn assert_stays(label: &str, f: &Fleet, out: CycleOutcome) -> String {
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(f.live_is("work"), "{label}: {log}");
    assert!(!log.contains("unconfirmed ("), "{label}: {log}");
    log
}

// --- (a) and (b): a due swap whose target rereads unknown -------------------------

/// (a) The live login is at its threshold with no recorded block, so the
/// swap is due. Both targets reread HTTP 429. The gate swaps to the best one
/// on the reading the decision used, and the swap line names the label and
/// that reading's age.
#[test]
fn a_due_swap_whose_target_rereads_429_moves_on_the_last_reading_with_room() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        two_known(&f, 1800);
        let table = [("aa", unread()), ("bb", unread())];
        let out = run(&f, s(), exh(100.0, 75.0), &table, LABELS);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert!(
            log.contains(" unconfirmed (HTTP 429, reading 1800s old)"),
            "{label}: {log}"
        );
        assert!(
            !log.contains("stay: no candidate confirmed by a fresh reading"),
            "{label}: {log}"
        );
    }
}

/// (b) The same due swap, but the last readings show no room: no target is
/// chosen, so the cycle stays.
#[test]
fn a_due_swap_whose_last_readings_show_no_room_stays() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 1800, 100, 99);
        f.history("bb", 1800, 100, 99);
        f.model_week("aa", 10.0);
        f.model_week("bb", 10.0);
        let table = [("aa", unread()), ("bb", unread())];
        let out = run(&f, s(), exh(100.0, 75.0), &table, LABELS);
        assert_stays(label, &f, out);
    }
}

/// (b) The same due swap, with room on the last readings but a stored
/// per-model week at `--week-at`: never taken unread, so the cycle stays.
#[test]
fn a_due_swap_onto_a_full_model_week_stays() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 1800, 30, 40);
        f.history("bb", 1800, 50, 50);
        f.model_week("aa", 100.0);
        f.model_week("bb", 100.0);
        let table = [("aa", unread()), ("bb", unread())];
        let out = run(&f, s(), exh(100.0, 75.0), &table, LABELS);
        assert_stays(label, &f, out);
    }
}

// --- (c): a swap that is not due ---------------------------------------------------

/// (c) The live login has room, so any move is an upgrade, not a due swap.
/// Issue #3734: a target whose read answered HTTP 429 is taken on its last
/// good reading all the same, and the swap line says so. A target whose
/// read failed in transport is rejected and the cycle stays, as before.
#[test]
fn a_swap_that_is_not_due_moves_on_a_429_and_stays_on_a_transport_failure() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 600, 0, 0);
        f.history("bb", 600, 0, 0);
        f.model_week("aa", 10.0);
        f.model_week("bb", 10.0);
        let table = [("aa", unread()), ("bb", unread())];
        let out = run(&f, s(), rd(60.0, 60.0, None), &table, LABELS);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert!(log.contains("unconfirmed (HTTP 429"), "{label}: {log}");
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 600, 0, 0);
        f.history("bb", 600, 0, 0);
        f.model_week("aa", 10.0);
        f.model_week("bb", 10.0);
        let transport = [("aa", ProbeLabel::Transport), ("bb", ProbeLabel::Transport)];
        let out = run(&f, s(), rd(60.0, 60.0, None), &table, &transport);
        assert_stays(label, &f, out);
    }
}

// --- (d) and (e): a target read still running ---------------------------------------

thread_local! {
    static REREADS: Cell<usize> = const { Cell::new(0) };
}

/// The gate's own reread: counted, and HTTP 429.
fn reread_429(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    REREADS.with(|n| n.set(n.get() + 1));
    (unread(), Some(ProbeLabel::Http429))
}

/// The gate's own reread: counted, and a fresh reading with room.
fn reread_room(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    REREADS.with(|n| n.set(n.get() + 1));
    (rd(10.0, 20.0, Some((ctx.now)())), None)
}

fn window(label: &str, used: f64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_text: None,
        resets_at: Some(clock() + 3 * 86_400),
        observed_at: None,
    }
}

/// What a read of a login with room returns.
fn probe_with_room() -> Probe {
    Probe {
        report: UsageReport {
            session: Some(window("session", 10.0)),
            week_all: Some(window("all models", 20.0)),
            ..UsageReport::empty(UsageState::Ok)
        },
        error: None,
        raw: None,
        source: None,
        direct_failure: None,
        retry_until_ms: None,
        retry_held: false,
        spend: crate::commands::profile::usage_source::Spend::Unknown,
        extra_shape: None,
        model_login: None,
    }
}

fn still_running() -> Probed {
    Probed {
        still_running: true,
        ..Probed::failed()
    }
}

/// `aa`'s read is still running when the measurement ends; `bb` has no room.
fn running_table() -> [(&'static str, Probed); 2] {
    [("aa", still_running()), ("bb", exh(100.0, 90.0))]
}

const RUNNING: &[(&str, ProbeLabel)] = &[("aa", ProbeLabel::StillRunning)];

/// (d) The due swap's target `aa` reads still running, and its read is in
/// flight. The gate waits for that read, which ends with room, and swaps on
/// it in the same cycle: confirmed, with no reread of its own.
#[test]
fn a_still_running_target_read_that_ends_with_room_is_swapped_to_in_the_same_cycle() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 1800, 30, 40);
        REREADS.with(|n| n.set(0));
        let out = run_tuned(
            &f,
            s(),
            exh(100.0, 75.0),
            &running_table(),
            RUNNING,
            Mode::Watch,
            &|ctx| {
                let mut fl = InFlight::new(max_age(Duration::from_secs(30)));
                let job: Box<dyn FnOnce() -> Probe + Send> = Box::new(probe_with_room);
                fl.start_all(vec![(Key::Candidate(name("aa"), None), job)], 1);
                ctx.in_flight = Some(Mutex::new(fl));
                ctx.reread = Some(reread_429);
            },
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert_eq!(REREADS.with(Cell::get), 0, "{label}: joined, not reread");
        assert!(!log.contains("unconfirmed ("), "{label}: {log}");
        assert!(!log.contains("reject: aa"), "{label}: {log}");
    }
}

/// (e) The due swap's target `aa` reads still running, but nothing is in
/// flight for it any more. It is read again, not rejected unread.
#[test]
fn a_still_running_target_with_nothing_in_flight_is_read_again() {
    for (label, s) in BOTH {
        let f = fleet(&["aa", "bb"], &[]);
        f.history("aa", 1800, 30, 40);
        REREADS.with(|n| n.set(0));
        let out = run_tuned(
            &f,
            s(),
            exh(100.0, 75.0),
            &running_table(),
            RUNNING,
            Mode::Watch,
            &|ctx| ctx.reread = Some(reread_room),
        );
        let log = f.log();
        assert_eq!(REREADS.with(Cell::get), 1, "{label}: {log}");
        assert!(
            !log.contains("reject: aa reading unknown (still running)"),
            "{label}: {log}"
        );
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
    }
}
