//! Issue #3879: the maintainer's rulings on review round 2 of #3882, in a
//! real cycle.
//!
//! - Finding 1: on the credit fallback, which records no plan block, a run
//!   of 429 answers counts as any failed live read, so the host moves to a
//!   plan login with room on the third. The fixture, the usage stand-in and
//!   the helpers are those of `tests_issue_3867_cycle.rs`.
//! - Minor 2: a live login whose sign-in ends within the margin is left
//!   during a run of 429 answers. The fixture is that of
//!   `tests_issue_3750_cycle.rs`: a stand-in `claude auth status` reports
//!   the end times and a stand-in clock is read. With no target the sign-in
//!   end move may take, the third 429 read in a row moves the host.
//! - Crusty round 3: a threshold swap on a measured live reading whose
//!   sign-in is ending keeps `reason=threshold`, which is due. Since #3848 a
//!   target whose confirming read fails is rejected while the live login can
//!   still run, so the host stays.
//! - The maintainer's ruling on the read of #3882 with #3855: on either
//!   exemption the live login has to be left, so after its 429 it counts as
//!   one that cannot run. No read follows the 429, the confirming read
//!   included (#3734), and the move is made unconfirmed on the target's last
//!   good reading. The cycle then records the target as read nothing, so the
//!   ledger claims no room on it (`live_room` is `Some(false)`). An ordinary
//!   plan login whose read answers 429 stays, with no read.
//! - Crusty turn 4: a login last read near `--session-at` gets a `projected`
//!   swap in place of those moves. On the fallback it is made on the third
//!   429 in a row; on an ending sign-in, on the first
//!   (`tests_issue_3702_target.rs`). A live read that was only declined, or
//!   a 429 on the target's read alone, gives no unconfirmed move.
//!
//! The tests assert outcomes, decisions, which login is live, how often the
//! confirming-read stand-in ran and the room the ledger records. None
//! checks wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::damp::FAILED_PROBE_LIMIT;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reason};
use super::super::fresh::RereadFn;
use super::super::ledger::RotateState;
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::tests_issue_1804_cycle::{WORK, n};
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::{ctx_with, probes_for};
use super::super::tests_swap::{CREDS, env, login, private};
use super::tests_fixture_identity;
use super::tests_issue_3504_cycle::swapped_earlier;
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, all_spent, decided, keep, live_after, new_window, private_env, reading_of,
    readings, room, spent, start, swapped_to,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::sign_in_end::utc;
use crate::commands::profile::tests_sign_in_end::StandIn;
use crate::test_support::env_lock;
use amplihack_utils::rotator_status::parse_cycle;
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    /// How often the confirming-read stand-in ran on this thread.
    static READS: Cell<u32> = const { Cell::new(0) };
}

/// The confirming-read stand-in: counts its call and hands over `spare`
/// with room, read now. A confirmed move would record that room.
fn counted_read(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| r.set(r.get() + 1));
    (rd(10.0, 10.0, Some((ctx.now)())), None)
}

/// Starts the count of confirming reads.
fn counted() -> RereadFn {
    READS.with(|r| r.set(0));
    counted_read
}

fn reads() -> u32 {
    READS.with(Cell::get)
}

/// Whether the ledger records room on the login live after the cycle, as a
/// waiting step reads it.
fn live_room(rs: &RotateState) -> Option<bool> {
    let raw = std::fs::read(&rs.ledger).expect("the cycle wrote a ledger");
    parse_cycle(&raw, now() + 1)
        .expect("the ledger parses")
        .live_room
}

/// An `Extra` whose live probe answered HTTP 429.
fn live_429() -> Extra {
    Extra {
        live_label: Some(ProbeLabel::Http429),
        ..Extra::default()
    }
}

/// The #3867 usage stand-in, with the live read labelled HTTP 429.
fn measure_429(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect();
    let m = decide_with(
        ctx,
        snap,
        reading_of(live.as_str()),
        others,
        now(),
        &live_429(),
    )?;
    keep(&m);
    Ok(m)
}

/// Finding 1: the fallback is live with no block, a plan login has room,
/// and three live reads answer 429. The first two cycles stay on the
/// fallback; the third moves to the plan login, with no read after the 429,
/// unconfirmed on its last good reading.
#[test]
fn on_the_fallback_a_run_of_429_reads_moves_to_a_plan_login_with_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    decided();
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    swapped_earlier(&f);
    c.reread = Some(counted());
    let m: MeasureFn = measure_429;
    c.measure = Some(m);
    readings(&[
        (WORK, spent()),
        (SPARE, new_window(room(5.0, 40.0))),
        (RESERVE, Probed::failed()),
    ]);
    for k in 1..=FAILED_PROBE_LIMIT {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        let (decision, ..) = decided();
        if k < FAILED_PROBE_LIMIT {
            assert_eq!(decision, Decision::Stay, "k={k} {:?}", f.logged());
            assert_ne!(got, CycleOutcome::Swapped, "k={k} {:?}", f.logged());
            assert_eq!(live_after(&f).as_deref(), Some(RESERVE), "k={k}");
            continue;
        }
        let want = Decision::Swap {
            to: n(SPARE),
            reason: Reason::FailedProbe,
        };
        assert_eq!(decision, want, "{:?}", f.logged());
        assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
        assert_eq!(swapped_to(&f).as_deref(), Some(SPARE));
        assert_eq!(reads(), 0, "{:?}", f.logged());
        assert_eq!(live_room(&f.rs), Some(false), "{:?}", f.logged());
    }
}

/// Crusty turn 4: the fallback was read near `--session-at` while no plan
/// login had room, then its reads answer 429 and a plan login regains room.
/// The swap is `projected` from the first 429, since the last known session
/// use is near the threshold. The first two cycles stay; the third moves to
/// the plan login, with no read after the 429, unconfirmed.
#[test]
fn on_the_fallback_last_read_near_the_threshold_the_third_429_moves_the_host() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    swapped_earlier(&f);
    let near = f64::from(c.settings.session_at) - 1.0;
    readings(&[
        (WORK, spent()),
        (SPARE, spent()),
        (RESERVE, new_window(room(near, 40.0))),
    ]);
    assert_ne!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{:?}",
        f.logged()
    );
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    c.reread = Some(counted());
    let m: MeasureFn = measure_429;
    c.measure = Some(m);
    readings(&[
        (WORK, spent()),
        (SPARE, new_window(room(5.0, 40.0))),
        (RESERVE, Probed::failed()),
    ]);
    for k in 1..=FAILED_PROBE_LIMIT {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert!(c.live_outlook.is_some(), "k={k} {:?}", f.logged());
        assert_eq!(reads(), 0, "k={k} {:?}", f.logged());
        if k < FAILED_PROBE_LIMIT {
            assert_ne!(got, CycleOutcome::Swapped, "k={k} {:?}", f.logged());
            assert_eq!(live_after(&f).as_deref(), Some(RESERVE), "k={k}");
            continue;
        }
        assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
        assert_eq!(swapped_to(&f).as_deref(), Some(SPARE));
        assert_eq!(live_room(&f.rs), Some(false), "{:?}", f.logged());
    }
}

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(0) };
}

fn clock() -> i64 {
    NOW.with(Cell::get)
}

/// The #3750 usage stand-in, with the live read failed and labelled HTTP
/// 429, and `spare` read with room.
fn measure_ending(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    decide_with(
        ctx,
        snap,
        Probed::failed(),
        probes,
        (ctx.now)(),
        &live_429(),
    )
}

/// Minor 2: a live login whose sign-in ends within the margin, its live
/// read answering 429, and a plan login with room: the first such cycle
/// moves the host, before the end, with no read after the 429, unconfirmed.
#[test]
fn a_login_whose_sign_in_ends_soon_is_left_while_its_reads_answer_429() {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &utc(Some(clock() + HOUR)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, measure_ending);
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(counted());
    ctx.identity_budget.reset();
    let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
    let live = e.rs.load_ledger().unwrap().unwrap().live;
    let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(live.as_deref(), Some("spare"), "{log}");
    assert_eq!(reads(), 0, "{log}");
    assert_eq!(live_room(&e.rs), Some(false), "{log}");
}

thread_local! {
    /// The decision the last measurement made, before the confirmation gate.
    static FIRST: std::cell::RefCell<Option<Decision>> = const { std::cell::RefCell::new(None) };
}

/// The live login measured at 90% of its session, over `--session-at 85`,
/// and `spare` with room on a direct reading of this cycle.
fn measure_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    let m = decide_with(
        ctx,
        snap,
        rd(90.0, 10.0, None),
        probes,
        (ctx.now)(),
        &Extra::default(),
    )?;
    FIRST.with(|f| *f.borrow_mut() = Some(m.decision.clone()));
    Ok(m)
}

/// Crusty round 3, concern 1: a measured live login over `--session-at`
/// whose sign-in ends within the margin keeps its `reason=threshold` swap,
/// which is due, where a `sign-in-end` swap would not be. The target's
/// confirming read answers 429 and the live login can still run, so the gate
/// rejects the target and the host stays (issue #3848).
#[test]
fn a_measured_threshold_swap_on_an_ending_sign_in_stays_due() {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &utc(Some(clock() + HOUR)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, measure_full);
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(|_, _, _| (Probed::failed(), Some(ProbeLabel::Http429)));
    ctx.identity_budget.reset();
    let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
    let first = FIRST.with(|f| f.borrow().clone());
    let want = Decision::Swap {
        to: n("spare"),
        reason: Reason::Threshold,
    };
    assert_eq!(first, Some(want));
    let live = e.rs.load_ledger().unwrap().unwrap().live;
    let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert_ne!(got, CycleOutcome::Swapped, "{log}");
    assert_ne!(live.as_deref(), Some("spare"), "{log}");
}

/// Puts the account of `dir`'s login in `org`, and writes its login again,
/// since the fixture's login carries the account it finds there.
fn in_org(dir: &std::path::Path, json: &std::path::Path, who: &str, org: &str) {
    let account = serde_json::json!({"oauthAccount": {"accountUuid": format!("u-{who}"),
        "emailAddress": format!("{who}@example.com"), "organizationUuid": org}});
    private(json, &account.to_string());
    login(&dir.join(CREDS));
}

/// Crusty round 3, concern 2: a live login whose sign-in ends within the
/// margin, its live reads answering 429, and one target with room, in
/// another organisation. The sign-in end move never crosses, so it finds no
/// target; the third 429 read in a row makes the failed-probe move, which
/// may, with no read after the 429, unconfirmed. Without the `live_ending`
/// exemption the 429 reads are not counted and the host stays past the end.
#[test]
fn a_login_whose_sign_in_ends_soon_with_no_sign_in_end_target_leaves_on_the_third_429() {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    in_org(
        &e.home.join(".claude"),
        &e.home.join(".claude.json"),
        "work",
        "org-source",
    );
    in_org(
        &e.root.join("spare"),
        &e.root.join("spare/.claude.json"),
        "spare",
        "org-other",
    );
    // The ledger names the live login as it now is, in its organisation.
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    let read = (super::super::cred_identity::DEFAULT_READ)(&e.home.join(".claude")).unwrap();
    l.login_identity = Some(super::super::login_identity::Identity::new(&read));
    e.rs.save_ledger(&l).unwrap();
    s.answer("live", &utc(Some(clock() + HOUR)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, measure_ending);
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(counted());
    for k in 1..=FAILED_PROBE_LIMIT {
        ctx.identity_budget.reset();
        let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
        let live = e.rs.load_ledger().unwrap().and_then(|l| l.live);
        let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
        if k < FAILED_PROBE_LIMIT {
            assert_ne!(got, CycleOutcome::Swapped, "k={k} {log}");
            assert_ne!(live.as_deref(), Some("spare"), "k={k} {log}");
            continue;
        }
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(live.as_deref(), Some("spare"), "{log}");
        assert_eq!(reads(), 0, "{log}");
        assert_eq!(live_room(&e.rs), Some(false), "{log}");
    }
}

/// The ruling reaches only the two exemptions: a live plan login whose
/// sign-in is far from its end, not the credit fallback, last read near
/// `--session-at`, its next live reads answering 429, and `spare` with room.
/// Each 429 cycle makes a `projected` swap due, which the gate judges and
/// turns into the ALERT: no read, no move, and no failed probe counted.
#[test]
fn an_ordinary_plan_login_whose_reads_answer_429_stays_with_no_read() {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    // No `$HOME` key, which would make the swap a stay before the gate. The
    // login itself is left as it is, so its identity still matches.
    let json = e.home.join(".claude.json");
    let mut home: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&json).unwrap()).unwrap();
    home.as_object_mut().unwrap().remove("primaryApiKey");
    private(&json, &home.to_string());
    s.answer("live", &utc(Some(clock() + 20 * DAY)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, |ctx, snap| {
        let near = f64::from(ctx.settings.session_at) - 1.0;
        let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
        let live = rd(near, 10.0, None);
        decide_with(ctx, snap, live, probes, (ctx.now)(), &Extra::default())
    });
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(counted());
    ctx.identity_budget.reset();
    let first = run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(first, CycleOutcome::Stayed);
    let m: MeasureFn = measure_ending;
    ctx.measure = Some(m);
    for k in 1..=FAILED_PROBE_LIMIT {
        ctx.identity_budget.reset();
        let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
        let live = e.rs.load_ledger().unwrap().and_then(|l| l.live);
        let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
        assert!(ctx.live_outlook.is_some(), "k={k} {log}");
        // The gate had a move to judge: a stay decided before it is `Stayed`.
        assert_eq!(got, CycleOutcome::Alerted, "k={k} {log}");
        assert_ne!(live.as_deref(), Some("spare"), "k={k} {log}");
        assert_eq!(reads(), 0, "k={k} {log}");
        assert_eq!(ctx.failed_live, 0, "k={k} {log}");
    }
}

/// One watch cycle on a live login whose sign-in ends within the margin,
/// measured by `measure`, with `reread` as the confirming read. The outcome,
/// checked against the login live after it, and the log.
fn ending_cycle(measure: MeasureFn, reread: RereadFn) -> (CycleOutcome, String) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &utc(Some(clock() + HOUR)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(reread);
    ctx.identity_budget.reset();
    READS.with(|r| r.set(0));
    let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
    let live = e.rs.load_ledger().unwrap().and_then(|l| l.live);
    let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
    let moved = got == CycleOutcome::Swapped;
    assert_eq!(moved, live.as_deref() == Some("spare"), "{log}");
    (got, log)
}

/// A live read only declined under an earlier 429's retry deadline sent no
/// request, so the target is read as usual. A confirming read that succeeds
/// confirms the move; one that fails for another reason than a 429 leaves the
/// host where it is, since no read of the cycle was refused.
#[test]
fn a_declined_live_read_on_an_ending_sign_in_still_reads_the_target() {
    fn declined(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
        let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
        let extra = Extra {
            live_label: Some(ProbeLabel::RetryHeld),
            ..Extra::default()
        };
        decide_with(ctx, snap, Probed::failed(), probes, (ctx.now)(), &extra)
    }
    let (got, log) = ending_cycle(declined, counted_read);
    assert_eq!(got, CycleOutcome::Swapped, "{log}");
    assert_eq!(reads(), 1, "{log}");
    let (got, log) = ending_cycle(declined, |ctx, who, left| {
        counted_read(ctx, who, left);
        (Probed::failed(), Some(ProbeLabel::Timeout))
    });
    assert_eq!(got, CycleOutcome::Alerted, "{log}");
    assert_eq!(reads(), 1, "{log}");
}

/// A live login whose sign-in is ending and whose own read succeeded can
/// still run: a 429 on the target's confirming read alone gives no
/// unconfirmed move.
#[test]
fn a_429_on_the_targets_read_alone_gives_no_move_off_an_ending_sign_in() {
    let (got, log) = ending_cycle(
        |ctx, snap| {
            let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
            let live = rd(20.0, 10.0, None);
            let m = decide_with(ctx, snap, live, probes, (ctx.now)(), &Extra::default())?;
            FIRST.with(|f| *f.borrow_mut() = Some(m.decision.clone()));
            Ok(m)
        },
        |ctx, who, left| {
            counted_read(ctx, who, left);
            (Probed::failed(), Some(ProbeLabel::Http429))
        },
    );
    let want = Decision::Swap {
        to: n("spare"),
        reason: Reason::SignInEnd,
    };
    assert_eq!(FIRST.with(|f| f.borrow().clone()), Some(want), "{log}");
    assert_eq!(got, CycleOutcome::Stayed, "{log}");
    assert_eq!(reads(), 1, "{log}");
}
