//! Issue #3558 in a real cycle: a plan login whose stored reset has passed
//! is read again in the same cycle, and the cycle decides on the fresh
//! reading. A passed reset is never by itself capacity regained within
//! `--overflow-wait`. With a usable credit login and no plan login below
//! `--session-at`, the cycle moves to the credit login and not among plan
//! logins at or above `--session-at`.
//!
//! The real `run_cycle` runs on the `tests_issue_2910_fixture` fleet: a
//! private HOME and profile root in a temporary folder, `work` live with its
//! session full, plan logins at 97 to 99% of their session, `credit` a
//! credit login marked in `overflow=` with a usable probe, and `p6` a plan
//! login whose stored reading shows its session full with a reset that has
//! already passed. The re-reader is a stub written here: it records each
//! login it is asked to read and returns the reading the test gives it.
//! The clock is the fixture's synthetic one; nothing reads a login, starts
//! `claude` or uses the network.
//!
//! The tests check the outcome, the live login, the ledger's overflow tag
//! and the stub's record of re-reads. They pin no wording.
//!
//! Wired from `overflow_capacity.rs`.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, run_full, run_tuned, stub, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed, Reading, Reason, Win, Windows};
use crate::commands::profile::rotate::fresh::{self, Reread};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_with, snapshot};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_revalidate_cause::{confirm_fixture, ctx_with};
use crate::commands::profile::rotate::tests_swap::{CREDS, private};
use crate::commands::profile::usage_parse::UsageWindow;
use std::cell::{Cell, RefCell};
use std::time::Duration;

#[path = "tests_issue_3601_resets.rs"]
mod tests_issue_3601_resets;

const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

/// The issue's settings: `--session-at 95 --week-at 98 --overflow-wait 0`.
fn settings() -> Settings {
    Settings {
        session_at: 95,
        week_at: 98,
        overflow_wait: 0,
        ..reporter()
    }
}

/// A reading of both windows, each `(percent used, reset)`. A window at
/// 100% makes it an exhausted reading, as a probe reports it.
fn probe(session: (f64, i64), week: (f64, i64)) -> Probed {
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

/// A plan login at `session` percent, its session resetting in two hours.
fn near(session: f64, week: f64) -> Probed {
    probe((session, clock() + 2 * HOUR), (week, clock() + 5 * DAY))
}

/// A plan login's stored reading: its session full, with a reset that
/// passed four minutes before the cycle.
fn passed() -> Probed {
    probe((100.0, clock() - 4 * MINUTE), (2.0, clock() + 6 * DAY))
}

/// A fresh reading still full, with its next reset five hours ahead.
fn still_full() -> Probed {
    probe((100.0, clock() + 5 * HOUR), (2.0, clock() + 6 * DAY))
}

/// A fresh reading with room below `--session-at`.
fn roomy() -> Probed {
    probe((17.0, clock() + 5 * HOUR), (2.0, clock() + 6 * DAY))
}

fn live() -> Probed {
    probe((100.0, clock() + 3 * HOUR), (63.0, clock() + 3 * DAY))
}

fn credit() -> Probed {
    probe((0.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY))
}

/// The plan logins near their session limit, as in the issue.
fn near_table() -> Vec<(&'static str, Probed)> {
    vec![
        ("p2", near(97.0, 11.0)),
        ("p3", near(98.0, 13.0)),
        ("p4", near(99.0, 59.0)),
    ]
}

// --- The stub re-reader ---------------------------------------------------------------

thread_local! {
    /// Every login the stub was asked to read, in order.
    static READS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// What a re-read of a login returns; a login not named here reads as
    /// it was measured (`confirm_fixture`).
    static FRESH: RefCell<Vec<(String, Probed)>> = const { RefCell::new(Vec::new()) };
}

fn reader(ctx: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| r.borrow_mut().push(who.to_string()));
    let given = FRESH.with(|f| {
        f.borrow()
            .iter()
            .find(|(n, _)| n == who.as_str())
            .map(|(_, p)| p.clone())
    });
    match given {
        Some(p) if p.reading == Reading::Failed => (p, None),
        Some(mut p) => {
            p.observed_at = Some((ctx.now)());
            (p, None)
        }
        None => confirm_fixture(ctx, who, left),
    }
}

fn reads() -> Vec<String> {
    READS.with(|r| r.borrow().clone())
}

fn reads_of(who: &str) -> usize {
    reads().iter().filter(|n| *n == who).count()
}

/// One cycle with `work` live and full, the probes `table`, and the stub
/// re-reader returning `fresh` for the logins it names.
fn cycle(f: &Fleet, table: &[(&str, Probed)], fresh: &[(&str, Probed)]) -> CycleOutcome {
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| {
        *g.borrow_mut() = fresh
            .iter()
            .map(|(n, p)| (n.to_string(), p.clone()))
            .collect();
    });
    run_full(
        f,
        settings(),
        live(),
        table,
        &[],
        Mode::Watch,
        Some(reader),
        stub,
    )
}

/// The ledger's overflow tag for the last cycle.
fn tag(f: &Fleet) -> Option<String> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.last_cycle.and_then(|c| c.overflow)
}

/// The issue's fleet: `credit` marked, the near plan logins and `p6`
/// stored with a passed reset, plus the `extra` logins.
fn issue_fleet(extra: &[&str]) -> Fleet {
    let mut names = vec!["p2", "p3", "p4", "p6", "credit"];
    names.extend_from_slice(extra);
    let f = fleet(&names, &[]);
    f.mark_overflow("credit");
    f
}

fn issue_table() -> Vec<(&'static str, Probed)> {
    let mut t = near_table();
    t.push(("p6", passed()));
    t.push(("credit", credit()));
    t
}

#[test]
fn a_passed_reset_whose_fresh_reading_is_still_full_lets_the_credit_move_go_ahead() {
    let f = issue_fleet(&[]);
    let out = cycle(&f, &issue_table(), &[("p6", still_full())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit"), "{log}");
    assert_eq!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
}

#[test]
fn a_passed_reset_whose_fresh_reading_has_room_is_moved_to_in_that_cycle() {
    let f = issue_fleet(&[]);
    let out = cycle(&f, &issue_table(), &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    // The target confirmation takes the step's reading: no second read.
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
}

#[test]
fn a_passed_reset_whose_re_read_fails_is_unknown_as_a_failed_probe_is() {
    let f = issue_fleet(&[]);
    let out = cycle(&f, &issue_table(), &[("p6", Probed::failed())]);
    let log = f.log();
    assert_eq!(reads_of("p6"), 1, "{log}");

    // The same fleet where `p6`'s probe failed in the measurement.
    let g = issue_fleet(&[]);
    let mut table = issue_table();
    table.retain(|(n, _)| *n != "p6");
    table.push(("p6", unread()));
    let expected = cycle(&g, &table, &[]);
    let glog = g.log();
    assert_eq!(out, expected, "{log}\n---\n{glog}");
    let live_now = |f: &Fleet| {
        ["work", "p2", "p3", "p4", "p6", "credit"]
            .into_iter()
            .find(|n| f.live_is(n))
    };
    assert_eq!(live_now(&f), live_now(&g), "{log}\n---\n{glog}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
}

#[test]
fn with_credit_blocked_the_plan_login_with_fresh_capacity_is_chosen() {
    let f = issue_fleet(&[]);
    f.limit("credit", "spend_limit", clock() + DAY);
    let out = cycle(&f, &issue_table(), &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads_of("p6"), 1, "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
}

#[test]
fn without_credit_the_plan_login_with_fresh_capacity_is_chosen() {
    let f = fleet(&["p2", "p3", "p4", "p6"], &[]);
    let mut table = near_table();
    table.push(("p6", passed()));
    let out = cycle(&f, &table, &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads_of("p6"), 1, "{log}");
}

#[test]
fn a_plan_login_below_session_at_is_chosen_over_the_credit_login_and_nothing_is_re_read() {
    let f = issue_fleet(&["p5"]);
    let mut table = issue_table();
    table.push(("p5", near(50.0, 20.0)));
    let out = cycle(&f, &table, &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p5"), "{log}");
    assert_eq!(reads_of("p6"), 0, "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
}

#[test]
fn each_passed_reset_is_read_once_and_no_other_login_is_read() {
    let f = issue_fleet(&["p7"]);
    let mut table = issue_table();
    table.push(("p7", passed()));
    let out = cycle(&f, &table, &[("p6", still_full()), ("p7", still_full())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit"), "{log}");
    assert_eq!(tag(&f).as_deref(), Some("in"), "{log}");
    let mut got = reads();
    got.sort();
    assert_eq!(got, vec!["p6".to_string(), "p7".to_string()], "{log}");
}

#[test]
fn a_login_whose_fresh_reading_has_a_reset_ahead_is_not_read_again() {
    let f = issue_fleet(&[]);
    let mut table = issue_table();
    table.retain(|(n, _)| *n != "p6");
    table.push(("p6", still_full()));
    let out = cycle(&f, &table, &[]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit"), "{log}");
    assert!(reads().is_empty(), "{log}");
}

// --- Organisations ----------------------------------------------------------------------

/// The near plan logins in the live login's organisation, `credit` in
/// `credit_org` (or none recorded), and no passed reset.
fn org_fleet(credit_org: Option<&'static str>) -> Fleet {
    let mut orgs = vec![
        ("work", "org-a"),
        ("p2", "org-a"),
        ("p3", "org-a"),
        ("p4", "org-a"),
    ];
    if let Some(org) = credit_org {
        orgs.push(("credit", org));
    }
    let f = fleet(&["p2", "p3", "p4", "credit"], &orgs);
    f.mark_overflow("credit");
    f
}

#[test]
fn near_plan_logins_in_the_live_organisation_do_not_keep_a_reachable_credit_login_unused() {
    for credit_org in [Some("org-b"), None] {
        let f = org_fleet(credit_org);
        let mut table = near_table();
        table.push(("credit", credit()));
        let out = cycle(&f, &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{credit_org:?}: {log}");
        assert!(f.live_is("credit"), "{credit_org:?}: {log}");
        assert_eq!(tag(&f).as_deref(), Some("in"), "{credit_org:?}: {log}");
    }
}

#[test]
fn a_credit_login_the_live_login_may_not_cross_to_leaves_the_near_move_as_it_is() {
    // The live login still has room, so it may not cross organisations: the
    // credit login in another organisation cannot take the work. Issue #1906
    // changed this test's expectation: the near plan login is at
    // `--session-at` (95%), so the live login, which can still run, no
    // longer moves there either; it stays, and the credit login stays unused.
    let f = org_fleet(Some("org-b"));
    let mut table = vec![("p2", near(95.0, 11.0)), ("credit", credit())];
    table.push(("p3", near(99.0, 13.0)));
    table.push(("p4", near(99.0, 59.0)));
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| g.borrow_mut().clear());
    let live = probe((99.0, clock() + 3 * HOUR), (63.0, clock() + 3 * DAY));
    let out = run_full(
        &f,
        settings(),
        live,
        &table,
        &[],
        Mode::Watch,
        Some(reader),
        stub,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
}

// --- The API key, a model's week, a stop and the time limit ---------------------------

thread_local! {
    /// The decision the cycle's measurement returned, before the re-read.
    static DECIDED: RefCell<Option<Decision>> = const { RefCell::new(None) };
}

/// The fixture's stand-in, recording the decision it returned.
fn recorded(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    DECIDED.with(|d| *d.borrow_mut() = Some(m.decision.clone()));
    Ok(m)
}

/// `who` made an API-key profile: no OAuth login, as a key profile has.
fn make_key(f: &Fleet, who: &str) {
    private(
        &f.e.root.join(who).join(".claude.json"),
        r#"{"numStartups":3}"#,
    );
    private(&f.e.root.join(who).join(CREDS), "{}");
}

#[test]
fn off_a_limited_credit_login_plan_logins_near_their_limit_give_way_to_a_credit_login_not_the_api_key()
 {
    // `work` is a credit login with a spend limit event, in `org-a` with `p2`, a
    // plan login near its limit. `c2` is a usable credit login in `org-b`,
    // and `key` a marked API key with no organisation.
    let f = fleet(
        &["p2", "c2", "key"],
        &[("work", "org-a"), ("p2", "org-a"), ("c2", "org-b")],
    );
    make_key(&f, "key");
    f.mark_overflow("work");
    f.mark_overflow("c2");
    f.mark_overflow("key");
    f.limit("work", "spend_limit", clock() + DAY);
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| g.borrow_mut().clear());
    let table = [
        ("p2", near(97.0, 11.0)),
        ("c2", credit()),
        ("key", Probed::platform()),
    ];
    let out = run_full(
        &f,
        settings(),
        credit(),
        &table,
        &[],
        Mode::Watch,
        Some(reader),
        recorded,
    );
    let log = f.log();
    let to_c2 = Decision::Swap {
        to: name("c2"),
        reason: Reason::OverflowIn,
    };
    assert_eq!(DECIDED.with(|d| d.borrow().clone()), Some(to_c2), "{log}");
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("c2"), "{log}");
}

#[test]
fn with_only_an_api_key_the_plan_login_with_fresh_capacity_is_chosen() {
    let f = fleet(&["p2", "p3", "p4", "p6", "key"], &[]);
    make_key(&f, "key");
    f.mark_overflow("key");
    let mut table = near_table();
    table.push(("p6", passed()));
    table.push(("key", Probed::platform()));
    let out = cycle(&f, &table, &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads_of("p6"), 1, "{log}");
}

#[test]
fn a_fresh_reading_with_a_model_week_at_its_limit_is_read_once_and_not_moved_to() {
    let f = issue_fleet(&[]);
    let mut fresh = roomy();
    fresh.windows.week_models = vec![UsageWindow {
        label: "a model".into(),
        used_percentage: 99.0,
        resets_text: None,
        resets_at: Some(clock() + 3 * DAY),
        observed_at: None,
    }];
    let out = cycle(&f, &issue_table(), &[("p6", fresh)]);
    let log = f.log();
    assert_eq!(reads_of("p6"), 1, "{log}");
    assert!(!f.live_is("p6"), "{log}");
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit"), "{log}");
}

#[test]
fn a_stop_request_makes_no_read_and_spends_no_credit() {
    let f = issue_fleet(&[]);
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), roomy())]);
    let out = run_tuned(
        &f,
        settings(),
        live(),
        &issue_table(),
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.reread = Some(reader);
            ctx.measure = Some(stub);
            ctx.stop = Some(std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                true,
            )));
        },
    );
    let log = f.log();
    assert!(reads().is_empty(), "{log}");
    assert!(!f.live_is("credit"), "{log}");
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
}

thread_local! {
    /// The time the confirmation has spent, as `fresh::settle_timed` asks.
    static SPENT: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

/// The stub re-reader, with a read that uses the whole time limit.
fn slow_reader(ctx: &Ctx, who: &ProfileName, left: Duration) -> (Probed, Option<ProbeLabel>) {
    SPENT.with(|s| s.set(s.get() + left));
    reader(ctx, who, left)
}

/// The issue's measurement, decided by the real decision, then settled by
/// the target confirmation in `mode` with `budget`, the stub re-reader
/// returning `fresh` and each read using the whole time limit.
fn settled(mode: Reread, budget: Duration, fresh: &[(&str, Probed)]) -> Measurement {
    let f = issue_fleet(&[]);
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| {
        *g.borrow_mut() = fresh
            .iter()
            .map(|(n, p)| (n.to_string(), p.clone()))
            .collect();
    });
    SPENT.with(|s| s.set(Duration::ZERO));
    let mut ctx = ctx_with(&f.e, stub);
    ctx.now = clock;
    ctx.settings = settings();
    ctx.reread = Some(slow_reader);
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let probes: Vec<(ProfileName, Probed)> = issue_table()
        .into_iter()
        .map(|(n, p)| (name(n), p))
        .collect();
    let m = decide_with(&ctx, &snap, live(), probes, clock(), &Extra::default()).unwrap();
    assert_eq!(m.seen.passed, vec![name("p6")], "the decision lists p6");
    fresh::settle_timed(
        &ctx,
        &snap,
        m,
        mode,
        budget,
        || SPENT.with(Cell::get),
        |live, probes, extra, at| decide_with(&ctx, &snap, live, probes, at, extra),
    )
    .unwrap()
}

fn overflow_in(m: &Measurement) -> bool {
    matches!(
        m.decision,
        Decision::Swap {
            reason: Reason::OverflowIn,
            ..
        }
    )
}

#[test]
fn under_the_lock_a_passed_reset_is_not_read_and_spends_no_credit() {
    let m = settled(Reread::Never, Duration::from_secs(120), &[("p6", roomy())]);
    assert!(reads().is_empty());
    assert!(!overflow_in(&m), "{:?}", m.decision);
}

#[test]
fn with_no_time_left_a_passed_reset_is_not_read_and_spends_no_credit() {
    let m = settled(Reread::Allowed, Duration::ZERO, &[("p6", roomy())]);
    assert!(reads().is_empty());
    assert!(!overflow_in(&m), "{:?}", m.decision);
}

#[test]
fn a_read_that_uses_the_whole_time_limit_leaves_no_time_to_confirm_a_target() {
    // `p6`'s read fails after using all the time, so the move onto `p2`
    // stands and needs a confirming read, which is not started.
    let m = settled(
        Reread::Allowed,
        Duration::from_secs(120),
        &[("p6", Probed::failed())],
    );
    assert_eq!(reads(), vec!["p6".to_string()]);
    assert!(!overflow_in(&m), "{:?}", m.decision);
    assert!(
        !matches!(&m.decision, Decision::Swap { to, .. } if *to == name("p2")),
        "{:?}",
        m.decision
    );
}
