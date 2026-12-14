//! Issue #2909 with the issue #2910 target rule (#3048): what the pre-swap
//! confirmation does with a target an event cycle took from a kept reading
//! (`Stored::usable`). The cycle, the freshness gate, the swap and the log
//! are the real ones, on the issue #2910 fixture (`tests_issue_2910_fixture`):
//! the measurement and the re-read are stubbed, and nothing reads a login.
//!
//! Contract:
//! - A kept reading has no reading time in the cycle that takes it, so a
//!   target chosen on it is read again before any swap, and the swap stands
//!   on what that read finds.
//! - A kept target whose re-read says nothing (a labelled unknown) is
//!   rejected when the swap is not due, as for any reading the confirmation
//!   could not refresh ("Rotate confirmation"; issue #3105 withdrew #2910's
//!   D7). When the swap is due (issue #3691), the kept reading is the
//!   reading the decision used: the login gave it, and with no per-model
//!   week in it none is spent (issue #3707), so the target is taken on it
//!   and the swap line says it was not confirmed.
//! - A kept reading is never replaced by a last good reading: it is a reading
//!   the login gave, not a probe that said nothing.

use super::Stored;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::last_good::LastGood;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, fleet, name, reporter, run_full, stub, unread,
};
use crate::commands::profile::rotate::decide::target_seen::{Extra, reading_used};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::fresh::RereadFn;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

type Calls = Mutex<Vec<String>>;

fn record(calls: &Calls, who: &ProfileName) {
    calls.lock().unwrap().push(who.to_string());
}

fn calls(c: &Calls) -> Vec<String> {
    c.lock().unwrap().clone()
}

/// A direct reading of `session` and `week` whose windows reset an hour
/// after `now`.
fn measured(session: f64, week: f64, now: i64) -> Probed {
    let win = |used| {
        Some(Win {
            used,
            resets_at: Some(now + 3600),
        })
    };
    Probed {
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        ..rd(session, week, None)
    }
}

/// `who`'s reading as an event cycle at `now` takes it: kept by the cycle that
/// measured 60 seconds earlier, and still standing for the login.
fn kept_at(who: &str, session: f64, week: f64, now: i64) -> Probed {
    let mut s = Stored::default();
    let read = vec![(name(who), measured(session, week, now))];
    s.keep(None, Some(&(Probed::failed(), read)), now - 60);
    let max_age = i64::try_from(reporter().interval).unwrap();
    s.usable(&name(who), now, max_age)
        .expect("a reading taken within --interval, its windows open, stands")
}

fn kept(who: &str, session: f64, week: f64) -> Probed {
    kept_at(who, session, week, clock())
}

/// One watch cycle with `top` on a kept reading of 0% and 40%, the live
/// login on `live`, and `reread` as the confirmation's read.
fn run_on_kept(live: Probed, reread: RereadFn) -> (CycleOutcome, bool, String) {
    let f = fleet(&["top"], &[]);
    let table = [("top", kept("top", 0.0, 40.0))];
    let out = run_full(
        &f,
        reporter(),
        live,
        &table,
        &[],
        Mode::Watch,
        Some(reread),
        stub,
    );
    (out, f.live_is("top"), f.log())
}

static READ_ROOM: Calls = Mutex::new(Vec::new());

fn reread_room(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&READ_ROOM, who);
    (rd(10.0, 50.0, None), None)
}

#[test]
fn a_kept_target_is_read_again_and_the_swap_stands_on_the_fresh_reading() {
    let (out, moved, log) = run_on_kept(exh(100.0, 40.0), reread_room);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(moved, "{log}");
    assert_eq!(calls(&READ_ROOM), ["top"], "read once, before the swap");
    assert!(log.contains("reread: top reading stale"), "{log}");
    assert!(log.contains("target s=10% w=50%"), "{log}");
    assert!(!log.contains("unconfirmed"), "{log}");
}

static READ_FULL: Calls = Mutex::new(Vec::new());

fn reread_full(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&READ_FULL, who);
    (exh(100.0, 40.0), None)
}

#[test]
fn a_kept_target_that_filled_up_is_rejected_on_its_fresh_reading() {
    let (out, moved, log) = run_on_kept(exh(100.0, 40.0), reread_full);
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(!moved, "{log}");
    assert_eq!(calls(&READ_FULL), ["top"]);
    assert!(
        log.contains("reject: top no room on a fresh reading"),
        "{log}"
    );
}

static READ_UNKNOWN_NO_ROOM: Calls = Mutex::new(Vec::new());

fn reread_unknown_no_room(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&READ_UNKNOWN_NO_ROOM, who);
    (unread(), Some(ProbeLabel::Http429))
}

/// Issues #3691 and #3707: the live login is full, so the swap is due. A
/// kept target whose re-read says nothing is taken on its kept reading,
/// which has room and no per-model week. The login was read once, and the
/// swap line says it was not confirmed and how old the kept reading is.
#[test]
fn a_kept_target_whose_reread_says_nothing_is_taken_unconfirmed_when_the_live_login_is_full() {
    let (out, moved, log) = run_on_kept(exh(100.0, 40.0), reread_unknown_no_room);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(moved, "{log}");
    assert_eq!(calls(&READ_UNKNOWN_NO_ROOM), ["top"]);
    assert!(
        log.contains(" unconfirmed (HTTP 429, reading 60s old)"),
        "{log}"
    );
}

static READ_UNKNOWN_ROOM: Calls = Mutex::new(Vec::new());

fn reread_unknown_room(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&READ_UNKNOWN_ROOM, who);
    (unread(), Some(ProbeLabel::Transport))
}

#[test]
fn a_kept_target_whose_reread_says_nothing_is_rejected_while_the_live_login_has_room() {
    // Below `--session-at 85`, so the move is an upgrade and not due (issue
    // #3691): an unknown re-read is a rejection. Issue #3734: one that
    // answered HTTP 429 is not (below).
    let (out, moved, log) = run_on_kept(rd(75.0, 40.0, None), reread_unknown_room);
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(!moved, "{log}");
    assert_eq!(calls(&READ_UNKNOWN_ROOM), ["top"]);
    assert!(
        log.contains("reject: top reading unknown (transport)"),
        "{log}"
    );
    assert!(!log.contains("unconfirmed"), "{log}");
}

static READ_REFUSED_ROOM: Calls = Mutex::new(Vec::new());

fn reread_refused_room(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    record(&READ_REFUSED_ROOM, who);
    (unread(), Some(ProbeLabel::Http429))
}

/// Issue #3734: a refused re-read is not a reading. The upgrade is taken on
/// the kept reading, the one the decision used, and the swap line says it
/// was not confirmed.
#[test]
fn a_kept_target_whose_reread_answers_429_is_taken_on_its_kept_reading() {
    let (out, moved, log) = run_on_kept(rd(75.0, 40.0, None), reread_refused_room);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(moved, "{log}");
    assert_eq!(calls(&READ_REFUSED_ROOM), ["top"]);
    assert!(log.contains(" unconfirmed (HTTP 429"), "{log}");
}

#[test]
fn a_kept_reading_is_never_replaced_by_a_last_good_reading() {
    let now = 1_793_389_376;
    let p = kept_at("top", 0.0, 40.0, now);
    // Even with a label and a last good reading for the login, which
    // `Extra::for_cycle` never gives a login the cycle did not probe.
    let extra = Extra {
        labels: BTreeMap::from([(name("top"), ProbeLabel::Http429)]),
        last_good: Some(BTreeMap::from([(
            name("top"),
            LastGood {
                reading: Reading::Exhausted {
                    session: Some(100.0),
                    week: Some(40.0),
                },
                at: now - 600,
                observed_at: None,
            },
        )])),
        ..Extra::default()
    };
    assert!(extra.substitute(&name("top"), &p).is_none());
    assert_eq!(reading_used(&extra, &name("top"), &p), p.reading);
}
