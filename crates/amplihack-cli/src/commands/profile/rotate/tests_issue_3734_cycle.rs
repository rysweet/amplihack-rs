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
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_tuned, unread,
};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static READS: Cell<usize> = const { Cell::new(0) };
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

/// `t` as `YYYY-MM-DDTHH:MMZ`.
fn utc(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .unwrap()
        .format("%Y-%m-%dT%H:%MZ")
        .to_string()
}

/// (a) The live login has room, so a move would be an upgrade, which is not
/// due. The candidate's read answers HTTP 429, and its last good reading,
/// two minutes old with a known per-model week, shows room. The cycle swaps
/// to it on that reading, makes no read of it, and the log names when that
/// reading was taken.
#[test]
fn a_not_due_move_takes_a_429_candidate_on_its_last_good_reading() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        f.history("aa", 120, 0, 0);
        f.model_week("aa", 10.0);
        let (out, reads) = cycle(
            &f,
            s(),
            rd(60.0, 40.0, None),
            &[("aa", unread())],
            &[("aa", ProbeLabel::Http429)],
            counted_429,
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert_eq!(reads, 0, "{label}: a refused read is not read again");
        let taken = utc(clock() - 120);
        let swap: Vec<&str> = log.lines().filter(|l| l.contains(" swap ")).collect();
        assert!(swap.iter().any(|l| l.contains(&taken)), "{label}: {log}");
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
