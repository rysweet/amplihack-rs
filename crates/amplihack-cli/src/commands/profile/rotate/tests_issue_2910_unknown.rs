//! Issue #2910 (D6, F5, F7, AC5, AC7, A1, A2, S2, S4, E5, E5b): the
//! confirmation of the target before a swap, and what an unknown reading
//! does. Wired from `target_confirm.rs`. Issue #3105 withdraws D7: no target
//! is taken without a fresh reading on the live login's room alone. Issue
//! #2820's one exception, a live login with a standing recorded block and a
//! target whose reading is recent, is tested at the end of the first part.
//!
//! The first part tests the pure step. For one stale candidate about to be
//! chosen, `next` says what to do from the facts of the cycle (a candidate
//! read directly this cycle and fresh needs no step):
//!
//! | The stale candidate | Step |
//! |---------------------|------|
//! | its probe failed this cycle, live login blocked, reading recent, a label | `AcceptUnconfirmed(label)` |
//! | this cycle's three re-reads are used, live login blocked, reading recent | `AcceptStale(Count)` |
//! | this cycle's three re-reads are used | `NotTried(Count)` |
//! | its probe failed this cycle | `Reject(Unknown(label))`, or `Reject(Unfit(NoReading))` with no label |
//! | the cycle can read no more, live login blocked, reading recent | `AcceptStale(Time)` |
//! | the cycle can read no more | `NotTried(Time)` |
//! | it can be read | `ReadAgain` |
//!
//! A rejection made without a read counts against the cap of three (E5).
//!
//! The second part runs real cycles with a counting re-read hook (AC5) on the
//! shared fixture (`tests_issue_2910_fixture`).
//!
//! The API these tests exercise (in `target_confirm.rs`):
//!
//! ```text
//! struct Facts { failed_now: bool, attempts: usize, can_read: bool,
//!                swap_due: bool, model_full: bool, model_known: bool,
//!                label: Option<ProbeLabel>, recent: bool,
//!                above_live: bool }
//! enum Limit { Confirmation, Count, Time }
//! enum Why { Unknown(ProbeLabel), Unfit(Unfit), Older(u64) }
//! enum Step { AcceptUnconfirmed(ProbeLabel), AcceptStale(Limit),
//!             ReadAgain, Reject(Why), NotTried(Limit) }
//! next(f: &Facts) -> Step
//! after_unknown(label: ProbeLabel, f: &Facts) -> Step
//! ```
//!
//! The re-read hook takes the new signature
//! `fn(&Ctx, &ProfileName, Duration) -> (Probed, Option<ProbeLabel>)`.

use super::*;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, alerts, clock, expired, fleet, lines_with, name, reporter, run, run_full, stub, unread,
};
use crate::commands::profile::rotate::fresh::{MAX_REREADS_PER_CYCLE, RereadFn};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::rotate::tests_swap::{CREDS, private};
use std::sync::Mutex;
use std::time::Duration;

use ProbeLabel::{Http429, Transport};

// --- The pure step ---------------------------------------------------------------------

fn facts() -> Facts {
    Facts {
        failed_now: false,
        attempts: 0,
        can_read: true,
        swap_due: false,
        model_full: false,
        model_known: true,
        label: None,
        recent: false,
        above_live: false,
        refused: false,
        declined: false,
    }
}

#[test]
fn a_stale_candidate_that_can_be_read_is_read_again() {
    assert_eq!(next(&facts()), Step::ReadAgain);
    let f = Facts {
        attempts: MAX_REREADS_PER_CYCLE - 1,
        ..facts()
    };
    assert_eq!(next(&f), Step::ReadAgain, "the third read is still allowed");
}

#[test]
fn once_three_reads_are_used_the_candidate_is_not_tried() {
    let f = Facts {
        attempts: MAX_REREADS_PER_CYCLE,
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Count));
    let f = Facts {
        attempts: 40,
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Count));
}

#[test]
fn a_stale_candidate_the_cycle_cannot_read_is_not_tried_for_time() {
    let f = Facts {
        can_read: false,
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Time));
}

#[test]
fn the_count_limit_comes_before_the_time_limit() {
    let f = Facts {
        attempts: MAX_REREADS_PER_CYCLE,
        can_read: false,
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Count));
}

/// A probe that already failed this cycle is not probed again in the same
/// cycle (D6): there is nothing to read, only to decide. Issue #3105: it is
/// rejected, never taken on the reading the decision used.
#[test]
fn a_candidate_whose_probe_failed_this_cycle_is_never_read_again() {
    for label in [Http429, Transport] {
        let f = Facts {
            failed_now: true,
            label: Some(label),
            ..facts()
        };
        assert_eq!(next(&f), Step::Reject(Why::Unknown(label)));
        // Even when the cycle could not read.
        let f = Facts {
            can_read: false,
            ..f
        };
        assert_eq!(next(&f), Step::Reject(Why::Unknown(label)));
    }
    let f = Facts {
        failed_now: true,
        ..facts()
    };
    assert_eq!(next(&f), Step::Reject(Why::Unfit(Unfit::NoReading)));
}

#[test]
fn a_rejection_without_a_read_still_counts_against_the_limit() {
    // At the cap, a failed candidate is not tried rather than rejected, so the
    // cycle writes at most three `reject:` lines.
    let f = Facts {
        failed_now: true,
        attempts: MAX_REREADS_PER_CYCLE,
        label: Some(Http429),
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Count));
}

/// Issue #3105 (was D7 at the cap): a target whose probe failed this cycle
/// is never taken without a fresh reading. Below the cap it is rejected and
/// at the cap it is not tried; in neither case is it swapped to. The step
/// has no input for the live login's room: only a standing block on the
/// live login changes it (issue #2820, tested below), never a full window.
#[test]
fn at_the_cap_a_failed_target_is_not_tried_and_never_accepted() {
    for attempts in [MAX_REREADS_PER_CYCLE, MAX_REREADS_PER_CYCLE + 1, 40] {
        for can_read in [true, false] {
            for label in [Some(Http429), None] {
                let f = Facts {
                    failed_now: true,
                    attempts,
                    can_read,
                    swap_due: false,
                    model_full: false,
                    model_known: true,
                    label,
                    recent: false,
                    above_live: false,
                    refused: false,
                    declined: false,
                };
                assert_eq!(next(&f), Step::NotTried(Limit::Count), "{f:?}");
            }
        }
    }
    let f = Facts {
        attempts: MAX_REREADS_PER_CYCLE,
        ..facts()
    };
    assert_eq!(next(&f), Step::NotTried(Limit::Count));
}

// --- Issue #2820: a blocked live login is left on a recent reading -----------------------

/// Issue #2820: with a standing block on the live login and a recent reading
/// for the target, the target is taken on that reading without a fresh one:
/// a failed probe with a label is accepted before the cap, and a target the
/// cap or the time limit left unread is accepted at the limit. Any one of
/// the three facts missing leaves issue #3105's rule as it is.
#[test]
fn a_blocked_live_login_takes_a_target_on_its_recent_reading() {
    let blocked = Facts {
        swap_due: true,
        recent: true,
        ..facts()
    };
    for label in [Http429, Transport] {
        for attempts in [0, MAX_REREADS_PER_CYCLE, 40] {
            let f = Facts {
                failed_now: true,
                attempts,
                label: Some(label),
                ..blocked
            };
            assert_eq!(next(&f), Step::AcceptUnconfirmed(label), "{f:?}");
        }
    }
    let f = Facts {
        attempts: MAX_REREADS_PER_CYCLE,
        ..blocked
    };
    assert_eq!(next(&f), Step::AcceptStale(Limit::Count));
    let f = Facts {
        can_read: false,
        ..blocked
    };
    assert_eq!(next(&f), Step::AcceptStale(Limit::Time));
    // A target that can still be read is read: the move is on a fresh
    // reading whenever one can be had.
    assert_eq!(next(&blocked), Step::ReadAgain);
    // A failed probe with no label has no last good reading to stand on.
    let f = Facts {
        failed_now: true,
        ..blocked
    };
    assert_eq!(next(&f), Step::Reject(Why::Unfit(Unfit::NoReading)));
    // A confirming read that came back unknown.
    assert_eq!(
        after_unknown(Http429, &blocked),
        Step::AcceptUnconfirmed(Http429)
    );
}

/// Issues #2820, #3105 and #3691 together: when the swap is not due (an
/// upgrade or a plan-room move), or without a recent reading, nothing is
/// taken without a fresh reading. Issue #3734: a refused read (HTTP 429) is
/// the exception, covered below; these use a transport failure.
#[test]
fn without_a_due_swap_or_a_recent_reading_nothing_is_taken_unread() {
    for (swap_due, recent) in [(false, true), (true, false), (false, false)] {
        let base = Facts {
            swap_due,
            recent,
            ..facts()
        };
        let f = Facts {
            failed_now: true,
            label: Some(Transport),
            ..base
        };
        assert_eq!(next(&f), Step::Reject(Why::Unknown(Transport)), "{f:?}");
        let f = Facts {
            attempts: MAX_REREADS_PER_CYCLE,
            ..base
        };
        assert_eq!(next(&f), Step::NotTried(Limit::Count), "{f:?}");
        let f = Facts {
            can_read: false,
            ..base
        };
        assert_eq!(next(&f), Step::NotTried(Limit::Time), "{f:?}");
        assert_eq!(
            after_unknown(Transport, &base),
            Step::Reject(Why::Unknown(Transport)),
            "{base:?}"
        );
    }
}

// --- Re-read hooks: each test has its own statics (tests run in parallel) -------------------

type Calls = Mutex<Vec<String>>;

fn record(calls: &Calls, who: &ProfileName) {
    calls.lock().unwrap().push(who.to_string());
}

fn calls(c: &Calls) -> Vec<String> {
    c.lock().unwrap().clone()
}

fn stale_at() -> Option<i64> {
    Some(clock() - 60)
}

fn run_with(
    f: &Fleet,
    live: Probed,
    table: &[(&str, Probed)],
    labels: &[(&str, ProbeLabel)],
    reread: Option<RereadFn>,
) -> CycleOutcome {
    run_full(
        f,
        reporter(),
        live,
        table,
        labels,
        Mode::Watch,
        reread,
        stub,
    )
}

// --- Confirmation reads one selected target per decision ----------------------

static CALLS_AC5: Calls = Mutex::new(Vec::new());

fn reread_ac5(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&CALLS_AC5, who);
    match who.as_str() {
        "top" => (exh(100.0, 40.0), None),
        "second" => (rd(10.0, 50.0, None), None),
        other => panic!("{other} must not be read again"),
    }
}

/// The live login (86/65) has room 14, so a move needs 17.
///
/// - `top` (room 60) has a passive reading; its fresh reading shows it full.
/// - `lg` (room 55 on its last good reading) answered 429 this cycle.
/// - `second` (room 50) has a passive reading; its fresh reading is as read.
/// - `direct` (room 40) was read directly this cycle; it ranks after `second`,
///   so it is not tried here (the next test covers a directly read target).
#[test]
fn ac5_a_rejected_target_leaves_the_alternatives_for_a_later_cycle() {
    let f = fleet(&["top", "lg", "second", "direct"], &[]);
    f.history("lg", 1800, 0, 45);
    let out = run_with(
        &f,
        rd(86.0, 65.0, None),
        &[
            ("top", rd(0.0, 40.0, stale_at())),
            ("lg", unread()),
            ("second", rd(10.0, 50.0, stale_at())),
            ("direct", rd(20.0, 60.0, None)),
        ],
        // Issue #3734: not a refusal, which would end this cycle's reads.
        &[("lg", Transport)],
        Some(reread_ac5),
    );
    assert_eq!(out, CycleOutcome::Stayed, "{}", f.log());
    assert!(f.live_is("work"));
    assert_eq!(calls(&CALLS_AC5), ["top"]);
    assert_eq!(f.e.rs.load_ledger().unwrap().unwrap().swapped_at, None);
}

/// A rejection ends confirmation for the cycle, even with more measured
/// candidates and a last good reading for a candidate whose probe failed.
#[test]
fn ac5_after_one_rejected_confirmation_nothing_is_swapped() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (exh(100.0, 40.0), None)
    }
    let f = fleet(&["a", "b", "c", "lg"], &[]);
    f.history("lg", 1800, 0, 40);
    let out = run_with(
        &f,
        exh(100.0, 40.0),
        &[
            ("a", rd(0.0, 10.0, stale_at())),
            ("b", rd(0.0, 20.0, stale_at())),
            ("c", rd(0.0, 30.0, stale_at())),
            ("lg", unread()),
        ],
        // Issue #3734: not a refusal, which would end this cycle's reads.
        &[("lg", Transport)],
        Some(reread),
    );
    assert_eq!(out, CycleOutcome::StayedUnread, "{}", f.log());
    assert!(f.live_is("work"));
    assert_eq!(calls(&CALLS), ["a"]);
    let ledger = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(ledger.swapped_at, None);
    assert_ne!(ledger.last_cycle.unwrap().live_room, Some(true));
}

/// A fresh direct measurement still needs the selected target's one
/// confirmation, which can disclose a change since measurement.
#[test]
fn ac5_a_candidate_read_directly_this_cycle_is_confirmed_once_before_the_swap() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (rd(10.0, 40.0, None), None)
    }
    let f = fleet(&["direct"], &[]);
    let out = run_with(
        &f,
        rd(86.0, 65.0, None),
        &[("direct", rd(10.0, 40.0, None))],
        &[],
        Some(reread),
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("direct"));
    assert_eq!(calls(&CALLS), ["direct"]);
}

#[test]
fn ac5_a_candidate_that_confirms_is_read_once_and_chosen() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (rd(0.0, 40.0, None), None)
    }
    let f = fleet(&["top", "other"], &[]);
    let out = run_with(
        &f,
        rd(86.0, 65.0, None),
        &[
            ("top", rd(0.0, 40.0, stale_at())),
            ("other", rd(10.0, 50.0, stale_at())),
        ],
        &[],
        Some(reread),
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("top"));
    assert_eq!(
        calls(&CALLS),
        ["top"],
        "the second candidate was not needed"
    );
    assert!(f.e.rs.load_ledger().unwrap().unwrap().swapped_at.is_some());
}

// --- Larger candidate sets still receive only one confirmation ----------------

static CALLS_CAP: Calls = Mutex::new(Vec::new());

fn reread_cap(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&CALLS_CAP, who);
    (exh(100.0, 10.0), None)
}

/// Remaining candidates retain their readings for a subsequent cycle and
/// cannot be swapped to without their own confirmation.
#[test]
fn only_the_selected_candidate_is_read_in_a_larger_fleet() {
    let names = ["c1", "c2", "c3", "c4", "c5"];
    let f = fleet(&names, &[]);
    let table: Vec<(&str, Probed)> = names
        .iter()
        .enumerate()
        .map(|(i, who)| (*who, rd(0.0, 10.0 * (i as f64 + 1.0), stale_at())))
        .collect();
    let out = run_with(&f, exh(100.0, 40.0), &table, &[], Some(reread_cap));
    assert_eq!(out, CycleOutcome::StayedUnread, "{}", f.log());
    assert!(f.live_is("work"));
    assert_eq!(calls(&CALLS_CAP), ["c1"]);
    let ledger = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(ledger.swapped_at, None);
    assert_ne!(ledger.last_cycle.unwrap().live_room, Some(true));
}

// --- A re-read that comes back unknown (issue #3105 withdraws D7) ---------------------------------------------

static CALLS_UNK: Calls = Mutex::new(Vec::new());

fn reread_unknown(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&CALLS_UNK, who);
    (unread(), Some(Http429))
}

/// Issue #3105 (was D7): with the live login full, a target whose re-read
/// comes back unknown is rejected, not taken on its stale reading. The cycle
/// ends on the stay note, as a hard ALERT that pauses session resumes.
#[test]
fn an_unknown_reread_is_rejected_even_when_the_live_login_has_no_room() {
    let f = fleet(&["top"], &[]);
    let out = run_with(
        &f,
        exh(100.0, 40.0),
        &[("top", rd(0.0, 40.0, stale_at()))],
        &[],
        Some(reread_unknown),
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        log.contains("reject: top reading unknown (HTTP 429)"),
        "{log}"
    );
    assert!(
        log.contains("stay: no candidate confirmed by a fresh reading"),
        "{log}"
    );
    assert!(!log.contains("unconfirmed ("), "{log}");
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.alert.as_deref(), Some("no-capacity/unconfirmed:work"));
    assert_eq!(l.advisory_alert, None, "a full live login: a hard ALERT");
}

/// A spend-limited confirmation rejects its target. The live login is full,
/// so the swap is due: the alternative `next`, read in this cycle with room
/// and no per-model week, is taken on that reading with no second read, and
/// the swap line says it was not confirmed (issues #3691 and #3707).
#[test]
fn a_reread_that_shows_a_spend_limit_is_rejected_for_it() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        let spent = Probed {
            spend_limit: true,
            unknown: false,
            ..unread()
        };
        (spent, None)
    }
    let f = fleet(&["top", "next"], &[]);
    let out = run_with(
        &f,
        exh(100.0, 40.0),
        &[
            ("top", rd(0.0, 40.0, stale_at())),
            ("next", rd(20.0, 60.0, None)),
        ],
        &[],
        Some(reread),
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("next"), "{log}");
    assert_eq!(calls(&CALLS), ["top"]);
    assert!(
        log.contains(" unconfirmed (confirmation limit 1, reading 0s old)"),
        "{log}"
    );
}

/// Issue #3105 (was D7): a target whose re-read said nothing is not swapped
/// to, so no swap record is written on the stale reading it was chosen on,
/// and no room is claimed for the live login, which is full: the usage-limit
/// wait does not resume a stopped step ("Rotate confirmation" says so).
#[test]
fn an_unknown_reread_with_a_full_live_login_writes_no_swap_record_and_claims_no_room() {
    let f = fleet(&["top"], &[]);
    let out = run_with(
        &f,
        exh(100.0, 40.0),
        &[("top", rd(0.0, 40.0, stale_at()))],
        &[],
        Some(reread_unknown),
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        !f.e.rs.dir.join("swap.json").exists(),
        "no swap on an unknown reading, so no swap record:\n{log}"
    );
    let cycle = f.e.rs.load_ledger().unwrap().unwrap().last_cycle.unwrap();
    assert_ne!(
        cycle.live_room,
        Some(true),
        "no room is claimed for a login that was not read:\n{log}"
    );
}

/// The live login (80/65) is below `--session-at`, so the move is an
/// upgrade and not due (issue #3691): an unknown re-read rejects the target,
/// and the alternative waits for its own confirmation in another cycle.
#[test]
fn d7_an_unknown_reread_is_a_rejection_when_the_live_login_has_room() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (unread(), Some(Transport))
    }
    let f = fleet(&["top", "next"], &[]);
    let out = run_with(
        &f,
        rd(80.0, 65.0, None),
        &[
            ("top", rd(0.0, 40.0, stale_at())),
            ("next", rd(20.0, 60.0, None)),
        ],
        &[],
        Some(reread),
    );
    assert_eq!(out, CycleOutcome::Stayed, "{}", f.log());
    assert!(f.live_is("work"));
    assert_eq!(calls(&CALLS), ["top"]);
    assert_eq!(f.e.rs.load_ledger().unwrap().unwrap().swapped_at, None);
}

#[test]
fn d7_when_every_rejection_was_unknown_and_the_live_login_has_room_it_is_a_stay_with_a_note() {
    let f = fleet(&["top"], &[]);
    let out = run_with(
        &f,
        rd(86.0, 65.0, None),
        &[("top", rd(0.0, 40.0, stale_at()))],
        &[],
        Some(reread_unknown),
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        log.contains("stay: no candidate confirmed by a fresh reading"),
        "{log}"
    );
    assert!(alerts(&log).is_empty(), "{log}");
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        l.advisory_alert.as_deref(),
        Some("no-capacity/unconfirmed:work")
    );
}

/// A login rejected as unknown does not hide why the next one was not taken:
/// `u` qualifies on a known reading (room 10 against the 7 a move needs from
/// the live room 4) but is at or above `--session-at`. Issue #1906 changed
/// this test's expectation: before it, `u` was held by the hold after the
/// last swap; now a live login that can still run never moves to a login
/// without session room, so the note gives that stay, not that nothing was
/// confirmed. Issue #3734 changed its wording: `t`'s room is not known, so
/// the note says no *known* target has session room and counts `t`.
#[test]
fn d7_a_rejection_as_unknown_does_not_replace_the_session_room_note() {
    let f = fleet(&["t", "u"], &[]);
    f.history("t", 1800, 0, 30);
    f.set_swapped_at(clock() - 60);
    let out = run_with(
        &f,
        rd(96.0, 40.0, None),
        &[("t", unread()), ("u", rd(90.0, 10.0, None))],
        &[("t", Transport)],
        None,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        log.contains("reject: t reading unknown (transport)"),
        "{log}"
    );
    assert!(
        log.contains(
            "stay: no known target has session room below --session-at 85% by --margin 3, 1 unknown,"
        ),
        "{log}"
    );
    assert!(!log.contains("no candidate confirmed"), "{log}");
    assert!(alerts(&log).is_empty(), "{log}");
}

#[test]
fn d7_when_every_rejection_showed_no_room_the_no_target_line_is_written_instead() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (exh(100.0, 40.0), None)
    }
    let f = fleet(&["top"], &[]);
    run_with(
        &f,
        rd(86.0, 65.0, None),
        &[("top", rd(0.0, 40.0, stale_at()))],
        &[],
        Some(reread),
    );
    let log = f.log();
    assert!(
        log.contains("reject: top no room on a fresh reading"),
        "{log}"
    );
    assert!(
        log.contains(
            "ALERT: no profile has capacity live=work s=86% w=65% (candidates: 1 exhausted)"
        ),
        "{log}"
    );
    assert!(!log.contains("stay: no candidate confirmed"), "{log}");
}

#[test]
fn d7_a_rejected_target_below_the_thresholds_leaves_a_stay_with_no_note() {
    static CALLS: Calls = Mutex::new(Vec::new());
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        record(&CALLS, who);
        (exh(100.0, 10.0), None)
    }
    // `work` (60/60) is below both thresholds; `top` is an upgrade target.
    let f = fleet(&["top"], &[]);
    let out = run_with(
        &f,
        rd(60.0, 60.0, None),
        &[("top", rd(0.0, 10.0, stale_at()))],
        &[],
        Some(reread),
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        lines_with(&log, "stay: ").is_empty(),
        "nothing forced a move:\n{log}"
    );
    assert!(alerts(&log).is_empty(), "{log}");
}

// --- AC7: an identity that cannot be read is unknown --------------------------------------------------------

#[test]
fn ac7_a_login_whose_identity_cannot_be_read_counts_as_unknown_and_is_never_a_target() {
    let f = fleet(&["noid", "gone"], &[]);
    // A login with OAuth credentials and no readable identity: skipped as
    // `no account`, so it is not probed and not a candidate.
    private(
        &f.e.root.join("noid").join(CREDS),
        r#"{"claudeAiOauth":{"accessToken":"fake-token-no-identity"}}"#,
    );
    f.history("noid", 600, 0, 10);
    let out = run(
        &f,
        reporter(),
        exh(100.0, 67.0),
        &[("gone", exh(0.0, 100.0))],
        &[],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        log.contains(
            "ALERT: no capacity known live=work s=100% w=67% (candidates: 1 unknown (identity unavailable), 1 exhausted)"
        ),
        "{log}"
    );
}

// --- A1, S2: a login that needs signing in again is never chosen on an old reading ---------------------------

#[test]
fn a1_a_token_expired_login_with_a_good_history_point_is_failed_and_never_chosen() {
    let f = fleet(&["aa"], &[]);
    f.history("aa", 1800, 0, 20);
    let out = run(&f, reporter(), exh(100.0, 40.0), &[("aa", expired())], &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(log.contains("aa:failed"), "{log}");
    assert!(
        log.contains("ALERT: no capacity known live=work s=100% w=40% (candidates: 1 failed)"),
        "{log}"
    );
}

#[test]
fn a1_an_excluded_login_with_a_good_history_point_is_never_chosen() {
    let f = fleet(&["aa"], &[]);
    f.history("aa", 1800, 0, 20);
    config::update(&f.e.root, ReadMode::Editable, |c| {
        c.exclude.push(name("aa"));
        Ok(())
    })
    .unwrap();
    let out = run(
        &f,
        reporter(),
        exh(100.0, 40.0),
        &[("aa", unread())],
        &[("aa", Http429)],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(!log.contains("swap work->aa"), "{log}");
}

// --- E5b: an overflow live login takes no unconfirmed move ---------------------------------------------------------

#[test]
fn e5b_a_healthy_overflow_login_does_not_leave_for_a_login_known_only_from_history() {
    let f = fleet(&["login-al"], &[]);
    f.mark_overflow("work");
    f.history("login-al", 1800, 20, 30);
    let out = run(
        &f,
        reporter(),
        rd(10.0, 10.0, None),
        &[("login-al", unread())],
        &[("login-al", Http429)],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(!log.contains("unconfirmed"), "{log}");
}

#[test]
fn e5b_a_blocked_overflow_login_takes_no_unconfirmed_move_either() {
    let f = fleet(&["login-al"], &[]);
    f.mark_overflow("work");
    f.block("work", "spend_limit", clock() + 3600);
    f.history("login-al", 1800, 20, 30);
    let out = run(
        &f,
        reporter(),
        rd(10.0, 10.0, None),
        &[("login-al", unread())],
        &[("login-al", Http429)],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(!log.contains("unconfirmed"), "{log}");
}

// --- S4: an unconfirmed swap relaxes only the usage confirmation ----------------------------------------------------

/// The measurement runs unlocked. Here the target's login loses its readable
/// identity while it does, as a `/login` in another window would.
fn stub_identity_lost(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    private(
        &ctx.store.root().join("login-al").join(CREDS),
        r#"{"claudeAiOauth":{"accessToken":"fake-token-no-identity"}}"#,
    );
    stub(ctx, snap)
}

#[test]
fn s4_a_429_login_whose_identity_cannot_be_read_is_not_swapped_to() {
    let f = fleet(&["login-al"], &[]);
    f.history("login-al", 1800, 78, 92);
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 40.0),
        &[("login-al", unread())],
        &[("login-al", Http429)],
        Mode::Watch,
        None,
        stub_identity_lost,
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "~/.claude is untouched:\n{log}");
    assert!(!log.contains(" swap work->login-al"), "{log}");
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.swapped_at, None, "no swap time was recorded");
    assert_eq!(l.live.as_deref(), Some("work"));
}

// --- A2: one Extra, one decision --------------------------------------------------------------------------------------

/// With nothing to substitute, the decision with an empty `Extra` is the one
/// `decide_measured` makes: the signature everything else calls is unchanged.
fn stub_both_ways(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    use crate::commands::profile::rotate::decide::target_seen::Extra;
    use crate::commands::profile::rotate::observe::{decide_measured, decide_with};
    let at = (ctx.now)();
    let probes = crate::commands::profile::rotate::tests_revalidate_cause::probes_for(
        snap,
        &[("top", rd(0.0, 40.0, None)), ("other", unread())],
    );
    let live = exh(100.0, 40.0);
    let a = decide_measured(ctx, snap, live.clone(), probes.clone(), at)?;
    let b = decide_with(ctx, snap, live, probes, at, &Extra::default())?;
    assert_eq!(a.decision, b.decision);
    assert_eq!(a.note, b.note);
    assert_eq!(a.unknown_plan, b.unknown_plan);
    assert_eq!(a.failed, b.failed);
    Ok(a)
}

#[test]
fn a2_an_empty_extra_changes_nothing() {
    let f = fleet(&["top", "other"], &[]);
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 40.0),
        &[],
        &[],
        Mode::Watch,
        None,
        stub_both_ways,
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("top"));
}

#[test]
fn issue_3301_stored_full_model_excludes_every_blocked_login_recovery_path() {
    use super::confirmation_spent;
    let f = Facts {
        failed_now: true,
        swap_due: true,
        model_full: true,
        recent: true,
        label: Some(Http429),
        ..facts()
    };
    assert_eq!(next(&f), Step::Reject(Why::Unknown(Http429)));
    assert_eq!(
        after_unknown(Http429, &f),
        Step::Reject(Why::Unknown(Http429))
    );
    assert_eq!(confirmation_spent(&f), Step::NotTried(Limit::Confirmation));
    for limited in [
        Facts {
            can_read: false,
            failed_now: false,
            ..f
        },
        Facts {
            attempts: MAX_REREADS_PER_CYCLE,
            ..f
        },
    ] {
        assert!(!matches!(
            next(&limited),
            Step::AcceptStale(_) | Step::AcceptUnconfirmed(_)
        ));
    }
    let usable = Facts {
        model_full: false,
        ..f
    };
    assert_eq!(
        after_unknown(Http429, &usable),
        Step::AcceptUnconfirmed(Http429)
    );
    assert_eq!(
        confirmation_spent(&usable),
        Step::AcceptStale(Limit::Confirmation)
    );
}

/// Issue #3347: with no per-model week known for its current week, a target
/// is unknown on every blocked-login recovery path, as for any other unknown
/// read: rejected, or not tried at a limit, and never accepted unread.
#[test]
fn issue_3347_no_known_model_week_excludes_every_blocked_login_recovery_path() {
    use super::confirmation_spent;
    let f = Facts {
        failed_now: true,
        swap_due: true,
        model_known: false,
        recent: true,
        label: Some(Http429),
        ..facts()
    };
    assert_eq!(next(&f), Step::Reject(Why::Unknown(Http429)));
    assert_eq!(
        after_unknown(Transport, &f),
        Step::Reject(Why::Unknown(Transport))
    );
    assert_eq!(
        next(&Facts { label: None, ..f }),
        Step::Reject(Why::Unfit(Unfit::NoReading))
    );
    assert_eq!(confirmation_spent(&f), Step::NotTried(Limit::Confirmation));
    let unread = Facts {
        failed_now: false,
        ..f
    };
    assert_eq!(
        next(&Facts {
            can_read: false,
            ..unread
        }),
        Step::NotTried(Limit::Time)
    );
    assert_eq!(
        next(&Facts {
            attempts: MAX_REREADS_PER_CYCLE,
            ..unread
        }),
        Step::NotTried(Limit::Count)
    );
    // The rule of #2820 is otherwise unchanged: a known week below the
    // threshold is still taken unread.
    let known = Facts {
        model_known: true,
        ..f
    };
    assert_eq!(next(&known), Step::AcceptUnconfirmed(Http429));
    assert_eq!(
        after_unknown(Transport, &known),
        Step::AcceptUnconfirmed(Transport)
    );
}
