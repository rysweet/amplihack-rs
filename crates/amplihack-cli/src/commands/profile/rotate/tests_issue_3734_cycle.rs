//! Issue #3734: a candidate whose usage read answers HTTP 429 is decided on
//! its last good reading, and a cycle makes no further usage read after a
//! read that answered 429. Wired from `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real cycle, swap, ledger
//! and log under a temporary HOME and profile root, a stubbed measurement,
//! a counting stand-in for the gate's usage read and a synthetic decision
//! clock. The logins are invented. No test reads a real login or uses the
//! network.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, reporter, run_full, run_tuned, set_clock, stub, unread,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_cmd::CallAnswer;
use std::cell::{Cell, RefCell};
use std::time::Duration;

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
    /// Every login [`named`] was asked to read, in order.
    static NAMED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Every login [`call`] was asked to test, in order.
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether [`call`] accepts.
    static ACCEPT: Cell<bool> = const { Cell::new(true) };
}

/// The accepted-call check, a stand-in: it records the login and answers
/// as [`ACCEPT`] says.
fn call(_: &Ctx, who: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    CALLS.with(|c| c.borrow_mut().push(who.to_string()));
    if ACCEPT.with(Cell::get) {
        CallAnswer::Accepted
    } else {
        CallAnswer::Declined
    }
}

/// The gate's usage read, a stand-in for the endpoint: it counts each
/// request and answers with room.
fn counted_room(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|n| n.set(n.get() + 1));
    (rd(0.0, 40.0, None), None)
}

/// The gate's usage read, a stand-in for the endpoint: it counts each
/// request and answers HTTP 429.
fn counted_429(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|n| n.set(n.get() + 1));
    (unread(), Some(ProbeLabel::Http429))
}

/// One watch cycle with the live login's probe `live`, the others' probes
/// `table` with `labels`, and `read` as the gate's usage read. Returns the
/// outcome and the number of usage reads the gate made.
fn cycle(
    f: &Fleet,
    s: Settings,
    live: Probed,
    table: &[(&str, Probed)],
    labels: &[(&str, ProbeLabel)],
    read: crate::commands::profile::rotate::fresh::RereadFn,
) -> (CycleOutcome, usize) {
    READS.with(|n| n.set(0));
    let out = run_tuned(f, s, live, table, labels, Mode::Watch, &|ctx| {
        ctx.reread = Some(read);
    });
    (out, READS.with(Cell::get))
}

/// [`cycle`] with the accepted-call check installed, answering `accept`.
/// Returns the outcome, the gate's usage reads and the logins called.
fn cycle_called(
    f: &Fleet,
    s: Settings,
    live: Probed,
    table: &[(&str, Probed)],
    labels: &[(&str, ProbeLabel)],
    read: crate::commands::profile::rotate::fresh::RereadFn,
    accept: bool,
) -> (CycleOutcome, usize, Vec<String>) {
    READS.with(|n| n.set(0));
    CALLS.with(|c| c.borrow_mut().clear());
    ACCEPT.with(|a| a.set(accept));
    let out = run_tuned(f, s, live, table, labels, Mode::Watch, &|ctx| {
        ctx.reread = Some(read);
        ctx.call_check = Some(call);
    });
    let calls = CALLS.with(|c| c.borrow().clone());
    (out, READS.with(Cell::get), calls)
}

/// `t` as `YYYY-MM-DDTHH:MMZ`.
fn utc(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .format("%Y-%m-%dT%H:%MZ")
        .to_string()
}

/// (a) The live login has room, so a move would be an upgrade, which is not
/// due. The candidate's read answers HTTP 429, and its last good reading,
/// two minutes old with a known per-model week, shows room. The gate makes
/// one test call on it (issue #3728) and no read. With the call accepted the
/// cycle swaps to it on that reading, and the log names when that reading
/// was taken. With the call not accepted, or with no call check to make
/// one, the cycle stays.
#[test]
fn a_not_due_move_takes_a_429_candidate_on_its_last_good_reading() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        f.history("aa", 120, 0, 0);
        f.model_week("aa", 10.0);
        let (out, reads, calls) = cycle_called(
            &f,
            s(),
            rd(60.0, 40.0, None),
            &[("aa", unread())],
            &[("aa", ProbeLabel::Http429)],
            counted_429,
            true,
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert_eq!(reads, 0, "{label}: a refused read is not read again");
        assert_eq!(calls, ["aa"], "{label}: one test call before the move");
        let taken = utc(clock() - 120);
        let swap: Vec<&str> = log.lines().filter(|l| l.contains(" swap ")).collect();
        assert!(swap.iter().any(|l| l.contains(&taken)), "{label}: {log}");
    }
    for (label, s) in BOTH {
        for check in [Some(false), None] {
            let f = fleet(&["aa"], &[]);
            f.history("aa", 120, 0, 0);
            f.model_week("aa", 10.0);
            let table = [("aa", unread())];
            let refused = [("aa", ProbeLabel::Http429)];
            let live = rd(60.0, 40.0, None);
            let (out, reads, calls) = match check {
                Some(accept) => cycle_called(&f, s(), live, &table, &refused, counted_429, accept),
                None => {
                    let (out, reads) = cycle(&f, s(), live, &table, &refused, counted_429);
                    (out, reads, Vec::new())
                }
            };
            let log = f.log();
            assert_ne!(out, CycleOutcome::Swapped, "{label} {check:?}: {log}");
            assert!(f.live_is("work"), "{label} {check:?}: {log}");
            assert_eq!(reads, 0, "{label} {check:?}: {log}");
            let expected: &[&str] = if check.is_some() { &["aa"] } else { &[] };
            assert_eq!(calls, expected, "{label} {check:?}");
        }
    }
    // A read withheld under the login's saved retry deadline follows an
    // earlier 429 and is judged as one: the one call decides. It sent no
    // request, so it does not end the cycle's reads: in test (b)'s cycle,
    // `top` is still read.
    for (label, s) in BOTH {
        for accept in [true, false] {
            let f = fleet(&["aa"], &[]);
            f.history("aa", 120, 0, 0);
            f.model_week("aa", 10.0);
            let table = [("aa", unread())];
            let held = [("aa", ProbeLabel::RetryHeld)];
            let live = rd(60.0, 40.0, None);
            let (out, reads, calls) =
                cycle_called(&f, s(), live, &table, &held, counted_429, accept);
            let log = f.log();
            assert_eq!(
                out == CycleOutcome::Swapped,
                accept,
                "{label} {accept}: {log}"
            );
            assert_eq!(f.live_is("aa"), accept, "{label} {accept}: {log}");
            assert_eq!(
                (reads, calls),
                (0, vec!["aa".to_string()]),
                "{label} {accept}"
            );
        }
        let f = fleet(&["top", "lg"], &[]);
        f.history("lg", 1800, 0, 45);
        let table = [("top", rd(0.0, 40.0, Some(clock() - 60))), ("lg", unread())];
        let held = [("lg", ProbeLabel::RetryHeld)];
        let (_, reads) = cycle(&f, s(), rd(86.0, 65.0, None), &table, &held, counted_room);
        assert_eq!(reads, 1, "{label}: a later read is still made: {}", f.log());
    }
}

/// Review of #3734: the confirming re-read of a target answers HTTP 429 in
/// a cycle with no earlier 429, and the swap is not due. The gate makes one
/// test call on it. Accepted, the cycle moves to it on the reading it held,
/// with no further read. Not accepted, the target is passed over and the
/// cycle stays on the live login.
#[test]
fn a_reread_that_answers_429_is_taken_only_after_an_accepted_call() {
    for (label, s) in BOTH {
        for accept in [true, false] {
            let f = fleet(&["top"], &[]);
            f.model_week("top", 10.0);
            let table = [("top", rd(0.0, 0.0, Some(clock() - 60)))];
            let live = rd(60.0, 40.0, None);
            let (out, reads, calls) = cycle_called(&f, s(), live, &table, &[], counted_429, accept);
            let log = f.log();
            assert_eq!(reads, 1, "{label} {accept}: {log}");
            assert_eq!(calls, ["top"], "{label} {accept}: {log}");
            if accept {
                assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
                assert!(f.live_is("top"), "{label}: {log}");
            } else {
                assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
                assert!(f.live_is("work"), "{label}: {log}");
                let passed_over = log.lines().any(|l| l.contains("reject: top"));
                assert!(passed_over, "{label}: the first pass passes it over: {log}");
            }
        }
    }
}

/// Review of #3734: after a test call that is not accepted the cycle stays,
/// however its target came to be unread: its own read answered HTTP 429, or
/// it was not read again because another login's read did. The second
/// candidate gets no call of its own.
#[test]
fn after_a_call_that_is_not_accepted_the_cycle_stays_with_two_candidates() {
    for (label, s) in BOTH {
        for own in [true, false] {
            let f = fleet(&["aa", "bb", "lg"], &[]);
            f.history("aa", 120, 0, 0);
            f.history("lg", 1800, 0, 45);
            f.model_week("aa", 10.0);
            f.model_week("bb", 10.0);
            let aa = if own {
                unread()
            } else {
                rd(0.0, 20.0, Some(clock() - 60))
            };
            let bb = rd(0.0, 30.0, Some(clock() - 60));
            let table = [("aa", aa), ("bb", bb), ("lg", unread())];
            let first = if own { "aa" } else { "lg" };
            let refused = [(first, ProbeLabel::Http429), ("lg", ProbeLabel::Http429)];
            let live = rd(60.0, 40.0, None);
            let (out, reads, calls) =
                cycle_called(&f, s(), live, &table, &refused, counted_429, false);
            let log = f.log();
            assert_ne!(out, CycleOutcome::Swapped, "{label} own={own}: {log}");
            assert!(f.live_is("work"), "{label} own={own}: {log}");
            assert_eq!(reads, 0, "{label} own={own}: {log}");
            assert_eq!(calls, ["aa"], "{label} own={own}: one call: {log}");
        }
    }
}

/// (b) One candidate's read answered HTTP 429 in the cycle. The best
/// candidate, `top`, holds a reading from before the cycle, so the gate
/// would read it again to confirm it. After the 429 it makes no usage read
/// in the cycle.
#[test]
fn after_a_429_the_cycle_makes_no_further_usage_read() {
    for (label, s) in BOTH {
        let f = fleet(&["top", "lg"], &[]);
        f.history("lg", 1800, 0, 45);
        let table = [("top", rd(0.0, 40.0, Some(clock() - 60))), ("lg", unread())];
        let refused = [("lg", ProbeLabel::Http429)];
        let (_, reads) = cycle(
            &f,
            s(),
            rd(86.0, 65.0, None),
            &table,
            &refused,
            counted_room,
        );
        assert_eq!(reads, 0, "{label}: {}", f.log());
        // The same cycle with a transport failure in place of the 429 reads
        // `top` once, as before.
        let f = fleet(&["top", "lg"], &[]);
        f.history("lg", 1800, 0, 45);
        let failed = [("lg", ProbeLabel::Transport)];
        let (_, reads) = cycle(&f, s(), rd(86.0, 65.0, None), &table, &failed, counted_room);
        assert_eq!(reads, 1, "{label}: {}", f.log());
    }
}

/// (c) The live login is never decided on a last good reading: its own 429
/// gives it no stand-in, however recent its usage-history point.
#[test]
fn a_live_login_429_is_not_decided_on_a_last_good_reading() {
    let f = fleet(&["aa"], &[]);
    f.history("work", 60, 10, 10);
    f.history("aa", 60, 20, 20);
    let at = clock();
    let labels = vec![
        (name("work"), ProbeLabel::Http429),
        (name("aa"), ProbeLabel::Http429),
    ];
    let extra = Extra::for_cycle(&f.e.root, labels, Vec::new(), &[], Some(&name("work")), at);
    assert!(extra.substitute(&name("work"), &unread()).is_none());
    assert!(extra.substitute(&name("aa"), &unread()).is_some());
    assert!(extra.refused(), "the cycle saw a refused read");
}

/// (d) A candidate whose read answers HTTP 429 with no usable last good
/// reading, none at all or one older than `LAST_GOOD_MAX_AGE_SECS`, is not
/// taken: the cycle stays on the live login.
#[test]
fn a_429_candidate_without_a_usable_last_good_reading_is_not_taken() {
    for (label, s) in BOTH {
        for age in [None, Some(LAST_GOOD_MAX_AGE_SECS + 60)] {
            let f = fleet(&["aa"], &[]);
            if let Some(age) = age {
                f.history("aa", age, 0, 0);
            }
            f.model_week("aa", 10.0);
            let (out, _) = cycle(
                &f,
                s(),
                rd(60.0, 40.0, None),
                &[("aa", unread())],
                &[("aa", ProbeLabel::Http429)],
                counted_429,
            );
            let log = f.log();
            assert_ne!(out, CycleOutcome::Swapped, "{label} {age:?}: {log}");
            assert!(f.live_is("work"), "{label} {age:?}: {log}");
        }
    }
}

// --- (e), (f): the credit read and the post-reset read ------------------------------------
//
// Test (b) counts the gate's confirming read. The cycle has two other usage
// reads that a refusal now skips: the read of a credit login before an
// `overflow-in` move (`fresh_credit.rs`) and the read of a plan login whose
// stored reset has passed (`fresh_reread.rs`). Each is counted here by the
// login it reads, against the same cycle with a transport failure in place
// of the 429, which still makes the read.

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// A usage read that records the login it reads and answers with room.
fn named(ctx: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    NAMED.with(|r| r.borrow_mut().push(who.to_string()));
    let mut p = windowed((17.0, clock() + 5 * HOUR), (2.0, clock() + 6 * DAY));
    p.observed_at = Some((ctx.now)());
    (p, None)
}

fn reads_of(who: &str) -> usize {
    NAMED.with(|r| r.borrow().iter().filter(|n| *n == who).count())
}

/// A reading of both windows, each `(percent used, reset)`; a window at
/// 100% makes it exhausted, as a probe reports it.
fn windowed(session: (f64, i64), week: (f64, i64)) -> Probed {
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
        ..Probed::platform()
    }
}

/// `--session-at 95 --week-at 98 --overflow-wait 0`, as issue #3558's.
fn overflow_settings() -> Settings {
    Settings {
        session_at: 95,
        week_at: 98,
        overflow_wait: 0,
        ..reporter()
    }
}

/// One watch cycle with `work` live and its session full, the probes
/// `table`, `lg` blocked and unread with `lg_label`, and [`named`] as the
/// usage read.
fn cycle_named(f: &Fleet, table: &[(&str, Probed)], lg_label: ProbeLabel) -> CycleOutcome {
    NAMED.with(|r| r.borrow_mut().clear());
    // `lg` is held by its own block, so its unknown reading is not room a
    // move could wait for; only its refused read matters here.
    f.block("lg", "session_limit", clock() + 3 * HOUR);
    let mut table = table.to_vec();
    table.push(("lg", unread()));
    run_full(
        f,
        overflow_settings(),
        windowed((100.0, clock() + 3 * HOUR), (63.0, clock() + 3 * DAY)),
        &table,
        &[("lg", lg_label)],
        Mode::Watch,
        Some(named),
        stub,
    )
}

/// The plan logins near their session limit, so none is a plan target.
fn near_table() -> Vec<(&'static str, Probed)> {
    let near = |s: f64, w: f64| windowed((s, clock() + 2 * HOUR), (w, clock() + 5 * DAY));
    vec![("p2", near(97.0, 11.0)), ("p3", near(98.0, 13.0))]
}

/// (e) The overflow-in move is chosen on a credit login's kept reading, so
/// the cycle would read the credit login before the move. After another
/// login's read answered HTTP 429 it does not. The live plan login `work` is
/// at 100% of its session, so it cannot still run, and the move stands on
/// the kept reading.
#[test]
fn after_a_429_the_credit_login_is_not_read_before_an_overflow_in_move() {
    let kept = Probed {
        carried: true,
        observed_at: Some(clock() - 60),
        ..windowed((0.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY))
    };
    let run = |label: ProbeLabel| {
        let f = fleet(&["p2", "p3", "credit", "lg"], &[]);
        f.mark_overflow("credit");
        let mut table = near_table();
        table.push(("credit", kept.clone()));
        let out = cycle_named(&f, &table, label);
        (out, reads_of("credit"), f.live_is("credit"), f.log())
    };
    let (_, control, _, log) = run(ProbeLabel::Transport);
    assert_eq!(control, 1, "without a 429 the credit login is read: {log}");
    let (out, reads, moved, log) = run(ProbeLabel::Http429);
    assert_eq!(reads, 0, "{log}");
    assert_eq!((out, moved), (CycleOutcome::Swapped, true), "{log}");
}

/// (f) `p6`'s stored reading shows its session full with a reset that has
/// passed, so the cycle would read it again. After another login's read
/// answered HTTP 429 it does not, and `p6` stays unknown for the cycle.
#[test]
fn after_a_429_a_plan_login_whose_reset_passed_is_not_read() {
    let passed = windowed((100.0, clock() - 240), (2.0, clock() + 6 * DAY));
    let run = |label: ProbeLabel| {
        let f = fleet(&["p2", "p3", "p6", "lg"], &[]);
        let mut table = near_table();
        table.push(("p6", passed.clone()));
        let out = cycle_named(&f, &table, label);
        (out, reads_of("p6"), f.live_is("p6"), f.log())
    };
    let (_, control, _, log) = run(ProbeLabel::Transport);
    assert_eq!(control, 1, "without a 429 the passed reset is read: {log}");
    let (_, reads, moved, log) = run(ProbeLabel::Http429);
    assert_eq!(reads, 0, "{log}");
    assert!(
        !moved,
        "an unread login is not taken on a passed reset: {log}"
    );
}

// --- (g): a last good reading from before the session reset ------------------------------
//
// From the maintainer, 14 December: a rotator stayed on a login at 100% of
// its week because its candidates were judged on readings 52 minutes to two
// hours old, two at 96% of the session and one at 100%, while a session had
// already reset. A reading taken before the login's session reset is no
// evidence of "no session room" (`last_good`, L8).
//
// The tests write the old reading at 94% of the session, not 100%: a login
// at 100% is full (`target::fit`), and the line is said only when the guard
// holds back a login the relief rule would take, so a control at 100% would
// not say the line either and would prove nothing.

/// Writes `who`'s stored reading in `usage.json`: `session` percent of a
/// session window that resets at `resets`, observed at `observed`.
fn store_session(f: &Fleet, who: &str, session: f64, observed: i64, resets: i64) {
    let dir = f.e.root.join(".auto-switch.d");
    std::fs::create_dir_all(&dir).unwrap();
    crate::commands::profile::rotate::tests_swap::private(
        &dir.join("usage.json"),
        &serde_json::json!({"version":1,"accounts":{who:{
            "five_hour":{"used_percentage":session,"resets_at":resets},
            "seven_day":{"used_percentage":20,"resets_at":clock() + 3 * DAY},
            "observed_at":observed,"source":"statusline"
        }}})
        .to_string(),
    );
}

/// One cycle for (g): `p6`'s read answers HTTP 429, its last good reading,
/// two hours old, shows 94% of its session, and its stored reading shows
/// that session window resetting at `resets`. `others` are further
/// candidates with fresh probes. Returns the outcome, the usage reads made
/// and the log.
fn pre_reset_cycle(
    s: Settings,
    others: &[(&'static str, Probed)],
    resets: i64,
) -> (CycleOutcome, usize, String) {
    let mut names: Vec<&str> = others.iter().map(|(n, _)| *n).collect();
    names.push("p6");
    let f = fleet(&names, &[]);
    let taken = clock() - 2 * HOUR;
    f.history("p6", 2 * HOUR, 94, 20);
    f.model_week("p6", 10.0);
    store_session(&f, "p6", 94.0, taken, resets);
    let mut table = others.to_vec();
    table.push(("p6", unread()));
    let (out, reads) = cycle(
        &f,
        s,
        rd(40.0, 100.0, None),
        &table,
        &[("p6", ProbeLabel::Http429)],
        counted_429,
    );
    (out, reads, f.log())
}

const NO_SESSION_ROOM: &str = "no target has session room";

/// (g) `p6` alone: with its session window reset ten minutes ago, the cycle
/// does not say no target has session room on its pre-reset reading: `p6`
/// is unknown for the cycle. With the same session window still open, the
/// reading stands and the line is said.
#[test]
fn a_last_good_reading_from_before_the_session_reset_is_not_no_session_room() {
    for (label, s) in BOTH {
        let (_, _, log) = pre_reset_cycle(s(), &[], clock() + 600);
        assert!(log.contains(NO_SESSION_ROOM), "{label}: control: {log}");
        let (out, reads, log) = pre_reset_cycle(s(), &[], clock() - 600);
        assert!(!log.contains(NO_SESSION_ROOM), "{label}: {log}");
        assert_ne!(
            out,
            CycleOutcome::Swapped,
            "{label}: not taken unread: {log}"
        );
        assert_eq!(reads, 0, "{label}: a refused read is not read again");
    }
}

/// (g) the maintainer's fleet: beside `p6`, `p2` is read fresh at 96% of its
/// session, so it is known to have no session room. `p6`'s pre-reset
/// reading is dropped and its room is unknown, so the cycle does not say no
/// target has session room: it stays, unread `p6` not taken, and its note
/// says no known target has room and counts `p6` as unknown.
/// With `p6`'s session window still open, both are known to be held back
/// and the line is said.
#[test]
fn a_pre_reset_candidate_beside_a_full_one_is_not_no_session_room() {
    let p2 = windowed((96.0, clock() + 2 * HOUR), (11.0, clock() + 5 * DAY));
    for (label, s) in BOTH {
        let others = [("p2", p2.clone())];
        let (_, _, log) = pre_reset_cycle(s(), &others, clock() + 600);
        assert!(log.contains(NO_SESSION_ROOM), "{label}: control: {log}");
        let (out, reads, log) = pre_reset_cycle(s(), &others, clock() - 600);
        assert!(!log.contains(NO_SESSION_ROOM), "{label}: {log}");
        let note = log
            .lines()
            .find(|l| l.contains("stay: no known target has session room"))
            .unwrap_or_else(|| panic!("{label}: no session-room note: {log}"));
        assert!(note.contains(", 1 unknown,"), "{label}: {note}");
        assert_ne!(
            out,
            CycleOutcome::Swapped,
            "{label}: not taken unread: {log}"
        );
        assert_eq!(reads, 0, "{label}: a refused read is not read again");
    }
}

/// (g) the same fleet and ledger over three cycles, as a rotator sees the
/// maintainer's incident. First every candidate is known to be held back:
/// `p2` read fresh at 96% of its session and `p6`, whose read answers HTTP
/// 429, on its last good reading at 94% of a session that is still open. The
/// cycle writes the unqualified line. Twenty minutes later `p6`'s session
/// window has reset and its read still answers 429, so its room is unknown:
/// the qualified line is written, not suppressed as a repeat of the first
/// (its ALERT key kind is `no-capacity/session-room-unknown`). Then `p6` is
/// read fresh at 97% and every candidate is known again: the unqualified line
/// is written afresh, so the log does not keep a stale `1 unknown`.
#[test]
fn a_stay_that_turns_unknown_after_a_reset_writes_its_qualified_line() {
    for (label, s) in BOTH {
        let f = fleet(&["p2", "p6"], &[]);
        let taken = clock() - 2 * HOUR;
        f.history("p6", 2 * HOUR, 94, 20);
        f.model_week("p6", 10.0);
        store_session(&f, "p6", 94.0, taken, clock() + 600);
        let p2 = || windowed((96.0, clock() + 2 * HOUR), (11.0, clock() + 5 * DAY));
        let qualified = "stay: no known target has session room";
        let run = |table: &[(&str, Probed)], labels: &[(&str, ProbeLabel)]| {
            let (out, _) = cycle(&f, s(), rd(40.0, 100.0, None), table, labels, counted_429);
            assert_ne!(out, CycleOutcome::Swapped, "{label}: {}", f.log());
            f.log()
        };

        let p6_429 = [("p6", ProbeLabel::Http429)];
        let log = run(&[("p2", p2()), ("p6", unread())], &p6_429);
        assert_eq!(log.matches(NO_SESSION_ROOM).count(), 1, "{label}: {log}");
        assert!(!log.contains(qualified), "{label}: {log}");

        set_clock(clock() + 20 * 60);
        let log = run(&[("p2", p2()), ("p6", unread())], &p6_429);
        let notes: Vec<&str> = log.lines().filter(|l| l.contains(qualified)).collect();
        assert_eq!(
            notes.len(),
            1,
            "{label}: the qualified line is written: {log}"
        );
        assert!(notes[0].contains(", 1 unknown,"), "{label}: {}", notes[0]);
        assert_eq!(log.matches(NO_SESSION_ROOM).count(), 1, "{label}: {log}");

        let p6 = windowed((97.0, clock() + 4 * HOUR), (20.0, clock() + 3 * DAY));
        let log = run(&[("p2", p2()), ("p6", p6)], &[]);
        assert_eq!(
            log.matches(NO_SESSION_ROOM).count(),
            2,
            "{label}: all known again, the unqualified line is written afresh: {log}"
        );
        assert_eq!(log.matches(qualified).count(), 1, "{label}: {log}");
    }
}
