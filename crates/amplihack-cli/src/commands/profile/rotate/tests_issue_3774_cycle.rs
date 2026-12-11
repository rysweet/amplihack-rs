//! Issue #3774 in a real cycle: the live login is read again before it is
//! judged when its reading's reset has passed, when it is full with no
//! stated reset, and on the first cycle after `profile switch` or `profile
//! switch --none`.
//!
//! The real `run_cycle` runs on the `tests_issue_2910_fixture` fleet: a
//! private HOME and profile root in a temporary folder, its rotate ledger,
//! `work` live and stored plan logins. The measurement is the fixture's
//! stand-in, given the live probe each test builds. The live re-read
//! (`Ctx::reread_live`) and the target re-read (`Ctx::reread`) are stubs
//! written here: each records the logins it is asked to read and returns
//! the reading the test gives it. The clock is the fixture's synthetic one;
//! nothing reads a login, starts `claude` or uses the network.
//!
//! The tests check the outcome, the live login, the ledger and the stubs'
//! records of reads. They pin no wording and no timer.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter_deployed, run_tuned,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::pin;
use crate::commands::profile::rotate::switch::{release, switch_live};
use crate::commands::profile::rotate::tests_revalidate_cause::confirm_fixture;
use crate::commands::profile::usage_passive;
use serde_json::json;
use std::cell::RefCell;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// A reading of both windows, each `(percent used, reset)`. A window at
/// 100% makes it an exhausted reading, as a probe reports it.
fn probe(session: (f64, Option<i64>), week: (f64, i64)) -> Probed {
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
    let win = |used, resets_at| Some(Win { used, resets_at });
    Probed {
        reading,
        windows: Windows {
            session: win(session.0, session.1),
            week: win(week.0, Some(week.1)),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        ..Probed::platform()
    }
}

/// `p` as a cached (passive) reading observed `age` seconds before the
/// cycle.
fn cached(mut p: Probed, age: i64) -> Probed {
    p.passive = true;
    p.observed_at = Some(clock() - age);
    p
}

/// The issue's live reading: the session at 100%, cached 180 seconds
/// before a session reset that passed a minute before the cycle.
fn full_before_reset() -> Probed {
    cached(
        probe((100.0, Some(clock() - MINUTE)), (24.0, clock() + 3 * DAY)),
        180,
    )
}

/// The session at 100% with no stated reset, cached a minute ago.
fn full_no_reset() -> Probed {
    cached(probe((100.0, None), (24.0, clock() + 3 * DAY)), MINUTE)
}

/// A fresh reading with room.
fn roomy() -> Probed {
    probe((5.0, Some(clock() + 5 * HOUR)), (24.0, clock() + 3 * DAY))
}

/// A fresh reading still full, its next reset five hours ahead.
fn still_full() -> Probed {
    probe((100.0, Some(clock() + 5 * HOUR)), (24.0, clock() + 3 * DAY))
}

/// A plan login with room, as a swap target.
fn spare() -> Probed {
    probe((10.0, Some(clock() + 4 * HOUR)), (20.0, clock() + 5 * DAY))
}

// --- The stub readers ---------------------------------------------------------------

thread_local! {
    /// Every login a stub was asked to read: `live:` or `target:` and its name.
    static READS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What the live re-read returns.
    static LIVE: RefCell<Option<Probed>> = const { RefCell::new(None) };
    /// What a target re-read returns, by login; others read as measured.
    static TARGET: RefCell<Vec<(String, Probed)>> = const { RefCell::new(Vec::new()) };
}

fn dated(ctx: &Ctx, mut p: Probed) -> Probed {
    if p.reading != Reading::Failed {
        p.observed_at = Some((ctx.now)());
    }
    p
}

fn live_reader(ctx: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| r.borrow_mut().push(format!("live:{who}")));
    let p = LIVE.with(|l| l.borrow().clone()).expect("a live reading");
    (dated(ctx, p), None)
}

fn target_reader(ctx: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| r.borrow_mut().push(format!("target:{who}")));
    let given = TARGET.with(|t| {
        (t.borrow().iter())
            .find(|(n, _)| n == who.as_str())
            .map(|(_, p)| p.clone())
    });
    match given {
        Some(p) => (dated(ctx, p), None),
        None => confirm_fixture(ctx, who, left),
    }
}

fn reads_of(what: &str) -> usize {
    READS.with(|r| r.borrow().iter().filter(|n| *n == what).count())
}

/// One cycle with `live` as the live probe and `table` as the targets. The
/// live re-read returns `fresh`; a target re-read returns `targets`' entry.
fn cycle(
    f: &Fleet,
    live: Probed,
    table: &[(&str, Probed)],
    fresh: Probed,
    targets: &[(&str, Probed)],
) -> CycleOutcome {
    READS.with(|r| r.borrow_mut().clear());
    LIVE.with(|l| *l.borrow_mut() = Some(fresh));
    TARGET.with(|t| {
        *t.borrow_mut() = (targets.iter())
            .map(|(n, p)| (n.to_string(), p.clone()))
            .collect();
    });
    run_tuned(
        f,
        reporter_deployed(),
        live,
        table,
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.reread_live = Some(live_reader);
            ctx.reread = Some(target_reader);
        },
    )
}

fn marker(f: &Fleet) -> Option<i64> {
    f.e.rs.load_ledger().unwrap().unwrap().switch_reread
}

// --- R9 (a): the issue's cycle -------------------------------------------------------

#[test]
fn a_full_live_reading_cached_before_a_passed_reset_is_read_again_and_stays() {
    let f = fleet(&["p2"], &[]);
    let got = cycle(&f, full_before_reset(), &[("p2", spare())], roomy(), &[]);
    let log = f.log();
    assert_eq!(
        reads_of("live:work"),
        1,
        "the live login is read once: {log}"
    );
    assert_ne!(
        got,
        CycleOutcome::Swapped,
        "a swap on the old reading: {log}"
    );
    assert!(f.live_is("work"), "work stays live: {log}");
}

#[test]
fn a_live_reread_that_still_shows_a_full_session_keeps_the_swap() {
    let f = fleet(&["p2"], &[]);
    let got = cycle(
        &f,
        full_before_reset(),
        &[("p2", spare())],
        still_full(),
        &[],
    );
    let log = f.log();
    assert_eq!(reads_of("live:work"), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p2"), "{log}");
}

#[test]
fn a_failed_reread_of_a_passed_reading_is_not_judged_from_its_old_figures() {
    let f = fleet(&["p2"], &[]);
    let got = cycle(
        &f,
        full_before_reset(),
        &[("p2", spare())],
        Probed::failed(),
        &[],
    );
    let log = f.log();
    assert_eq!(reads_of("live:work"), 1, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "judged from old figures: {log}");
    assert!(f.live_is("work"), "{log}");
}

// --- R9 (b): a target whose reset has passed ----------------------------------------

#[test]
fn a_target_with_a_passed_reset_is_read_again_before_it_is_judged() {
    let f = fleet(&["p6"], &[]);
    let p6 = cached(
        probe(
            (100.0, Some(clock() - 4 * MINUTE)),
            (2.0, clock() + 6 * DAY),
        ),
        200,
    );
    let got = cycle(
        &f,
        full_before_reset(),
        &[("p6", p6)],
        still_full(),
        &[("p6", spare())],
    );
    let log = f.log();
    assert!(reads_of("target:p6") >= 1, "p6 was judged unread: {log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
}

// --- R9 (c): a reading cached by another writer -------------------------------------

/// Writes `work`'s reading into the auto-switch usage file as `source`
/// writes it, and returns the probe the passive reader makes of it.
fn seeded(f: &Fleet, source: &str, observed_age: i64, reset_age: i64) -> Probed {
    let dir = f.e.root.join(".auto-switch.d");
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let reading = json!({
        "five_hour": {"used_percentage": 100.0, "resets_at": clock() - reset_age},
        "seven_day": {"used_percentage": 24.0, "resets_at": clock() + 3 * DAY},
        "observed_at": clock() - observed_age,
        "source": source,
    });
    let p = dir.join("usage.json");
    let body = json!({"version": 1, "accounts": {"work": reading}});
    fs::write(&p, body.to_string()).unwrap();
    fs::set_permissions(&p, fs::Permissions::from_mode(0o600)).unwrap();
    let name = ProfileName::parse("work").unwrap();
    let report = usage_passive::fresh(&f.e.root, &name, 300, clock()).expect("a stored reading");
    Probed::from_report(&report)
}

#[test]
fn a_passed_reading_written_by_the_status_line_is_read_again() {
    let f = fleet(&["p2"], &[]);
    let live = seeded(&f, "statusline", 180, MINUTE);
    assert!(
        matches!(live.reading, Reading::Exhausted { .. }) && live.passive,
        "the status line's full reading is a cached exhausted one: {live:?}"
    );
    let got = cycle(&f, live, &[("p2", spare())], roomy(), &[]);
    let log = f.log();
    assert_eq!(reads_of("live:work"), 1, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
}

#[test]
fn a_stored_direct_reading_whose_reset_passed_does_not_stand_in_for_the_read() {
    let f = fleet(&["p2"], &[]);
    // Newer than the cycle's cached reading, but from the ended window.
    seeded(&f, "direct", 30, MINUTE);
    let got = cycle(&f, full_before_reset(), &[("p2", spare())], roomy(), &[]);
    let log = f.log();
    assert_eq!(
        reads_of("live:work"),
        1,
        "the stored reading stood in: {log}"
    );
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
}

// --- R9 (d): after a switch ---------------------------------------------------------

/// A recent cached reading with room: no age rule reads it again.
fn recent() -> Probed {
    cached(
        probe((40.0, Some(clock() + 3 * HOUR)), (24.0, clock() + 3 * DAY)),
        10,
    )
}

/// The first cycle after the switch reads the live login, clears the
/// marker, and the next cycle reuses the cache.
fn first_cycle_reads_then_not(f: &Fleet) {
    assert!(marker(f).is_some(), "the switch left no marker");
    cycle(f, recent(), &[("p2", spare())], roomy(), &[]);
    assert_eq!(reads_of("live:work"), 1, "first cycle: {}", f.log());
    assert_eq!(marker(f), None, "the marker outlived its read");
    cycle(f, recent(), &[("p2", spare())], roomy(), &[]);
    assert_eq!(reads_of("live:work"), 0, "second cycle: {}", f.log());
    assert!(f.live_is("work"));
}

#[test]
fn the_first_cycle_after_profile_switch_reads_the_live_login() {
    let f = fleet(&["p2"], &[]);
    let work = ProfileName::parse("work").unwrap();
    switch_live(&f.e.store, &f.e.home, &work)
        .expect("switch")
        .expect("records");
    // The hold set by the switch is released without touching the ledger.
    pin::clear(&f.e.rs).unwrap();
    first_cycle_reads_then_not(&f);
}

#[test]
fn the_first_cycle_after_switch_none_reads_the_live_login() {
    let f = fleet(&["p2"], &[]);
    assert_eq!(marker(&f), None);
    release(&f.e.store).expect("release");
    first_cycle_reads_then_not(&f);
}

#[test]
fn a_switch_marker_stays_when_no_read_can_be_made() {
    let f = fleet(&["p2"], &[]);
    release(&f.e.store).expect("release");
    LIVE.with(|l| *l.borrow_mut() = Some(roomy()));
    run_tuned(
        &f,
        reporter_deployed(),
        recent(),
        &[("p2", spare())],
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.reread_live = None;
        },
    );
    assert!(marker(&f).is_some(), "cleared with no read made");
}

// --- R9 (e): full with no stated reset ----------------------------------------------

#[test]
fn a_full_live_reading_with_no_reset_is_read_before_a_swap_is_found_due() {
    let f = fleet(&["p2"], &[]);
    let got = cycle(&f, full_no_reset(), &[("p2", spare())], still_full(), &[]);
    let log = f.log();
    assert_eq!(reads_of("live:work"), 1, "{log}");
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p2"), "{log}");
}

#[test]
fn a_full_live_reading_with_no_reset_that_reads_room_stays() {
    let f = fleet(&["p2"], &[]);
    let got = cycle(&f, full_no_reset(), &[("p2", spare())], roomy(), &[]);
    let log = f.log();
    assert_eq!(reads_of("live:work"), 1, "{log}");
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
}

// --- After a switch, a full reading with a reset still ahead -----------------------

/// A cached full reading whose session resets two hours ahead: only the
/// switch marker reads it again.
fn full_reset_ahead() -> Probed {
    cached(
        probe((100.0, Some(clock() + 2 * HOUR)), (24.0, clock() + 3 * DAY)),
        10,
    )
}

#[test]
fn a_failed_read_after_a_switch_keeps_the_marker() {
    let f = fleet(&["p2"], &[]);
    release(&f.e.store).expect("release");
    let set = marker(&f);
    assert!(set.is_some());
    cycle(
        &f,
        full_reset_ahead(),
        &[("p2", spare())],
        Probed::failed(),
        &[],
    );
    assert_eq!(reads_of("live:work"), 1, "{}", f.log());
    assert_eq!(marker(&f), set, "cleared after a failed read");
}

#[test]
fn a_switch_marker_stays_on_a_full_reading_when_no_read_can_be_made() {
    let f = fleet(&["p2"], &[]);
    release(&f.e.store).expect("release");
    let set = marker(&f);
    READS.with(|r| r.borrow_mut().clear());
    run_tuned(
        &f,
        reporter_deployed(),
        full_reset_ahead(),
        &[("p2", spare())],
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.reread_live = None;
        },
    );
    assert_eq!(reads_of("live:work"), 0);
    assert_eq!(marker(&f), set, "cleared with no read made");
}
