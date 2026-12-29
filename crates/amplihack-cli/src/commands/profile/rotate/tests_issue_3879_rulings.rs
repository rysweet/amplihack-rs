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
        // Issue #3962: the target was read in the cycle, so its room stands.
        assert_eq!(live_room(&f.rs), Some(true), "{:?}", f.logged());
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
    // Issue #3962: the target was read in the cycle, so its room stands.
    assert_eq!(live_room(&e.rs), Some(true), "{log}");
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
        // Issue #3962: the target was read in the cycle, so its room stands.
        assert_eq!(live_room(&e.rs), Some(true), "{log}");
    }
}

/// [`in_org`], with the home key `primaryApiKey` kept in the login's file
/// beside its account.
fn in_org_keyed(dir: &std::path::Path, json: &std::path::Path, who: &str, org: &str) {
    in_org(dir, json, who, org);
    let raw = std::fs::read_to_string(json).unwrap();
    let mut body: serde_json::Value = serde_json::from_str(&raw).unwrap();
    body["primaryApiKey"] = "SECRET-KEY-HOME".into();
    private(json, &body.to_string());
}

/// The #3750 usage stand-in with the live read failed for a reason other
/// than HTTP 429, so each failure counts, and `spare` read with room. The
/// decision is noted in [`FIRST`].
fn measure_failing(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    let extra = Extra {
        live_label: Some(ProbeLabel::Transport),
        ..Extra::default()
    };
    let at = (ctx.now)();
    let m = decide_with(ctx, snap, Probed::failed(), probes, at, &extra)?;
    FIRST.with(|f| *f.borrow_mut() = Some(m.decision.clone()));
    Ok(m)
}

/// Issue #3965, part 4: the cross-organisation fixture of
/// [`a_login_whose_sign_in_ends_soon_with_no_sign_in_end_target_leaves_on_the_third_429`]
/// with the home key kept and the live reads failing for a reason other
/// than HTTP 429. The live login's sign-in ends `end` seconds on. Runs
/// cycles up to the failed-probe limit and checks the third.
fn failed_probe_with_a_home_key(end: i64) {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    let home = (e.home.join(".claude"), e.home.join(".claude.json"));
    in_org_keyed(&home.0, &home.1, "work", "org-source");
    in_org(
        &e.root.join("spare"),
        &e.root.join("spare/.claude.json"),
        "spare",
        "org-other",
    );
    let mut l = e.rs.load_ledger().unwrap().unwrap();
    let read = (super::super::cred_identity::DEFAULT_READ)(&e.home.join(".claude")).unwrap();
    l.login_identity = Some(super::super::login_identity::Identity::new(&read));
    e.rs.save_ledger(&l).unwrap();
    s.answer("live", &utc(Some(clock() + end)));
    s.answer("spare", &utc(Some(clock() + 20 * DAY)));
    let mut ctx = ctx_with(&e, measure_failing);
    ctx.pause = |_| {};
    ctx.now = clock;
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    ctx.reread = Some(counted());
    let ending = end <= 2 * HOUR;
    for k in 1..=FAILED_PROBE_LIMIT {
        ctx.identity_budget.reset();
        let got = run_cycle(&mut ctx, Mode::Watch).unwrap();
        let live = e.rs.load_ledger().unwrap().and_then(|l| l.live);
        let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
        let first = FIRST.with(|f| f.borrow().clone());
        let key = super::super::key_check::reachable(&e.home);
        assert!(key.is_ok(), "k={k}: the home key is there: {key:?}");
        if k < FAILED_PROBE_LIMIT || !ending {
            assert_ne!(got, CycleOutcome::Swapped, "k={k} {log}");
            assert_ne!(live.as_deref(), Some("spare"), "k={k} {log}");
            assert_eq!(first, Some(Decision::Stay), "k={k} {log}");
            assert_eq!(ctx.failed_live, k, "k={k} {log}");
            continue;
        }
        let want = Decision::Swap {
            to: n("spare"),
            reason: Reason::FailedProbe,
        };
        assert_eq!(first, Some(want), "{log}");
        assert_eq!(got, CycleOutcome::Swapped, "{log}");
        assert_eq!(live.as_deref(), Some("spare"), "{log}");
    }
}

/// Issue #3965, part 4: the home key does not keep a login whose sign-in
/// ends within the margin. On the third failed live read in a row it makes
/// its failed-probe move to the login in the other organisation.
#[test]
fn the_home_key_exception_lets_an_ending_login_make_its_failed_probe_swap() {
    failed_probe_with_a_home_key(HOUR);
}

/// Issue #3965, part 4, the control: with the sign-in end twenty days out,
/// the home key keeps the login at the third failed read, the failed count
/// at the limit.
#[test]
fn the_home_key_still_keeps_a_login_far_from_its_sign_in_end_on_its_failed_probe_swap() {
    failed_probe_with_a_home_key(20 * DAY);
}

/// The ruling reaches only the two exemptions: a live plan login whose
/// sign-in is far from its end, not the credit fallback, its live reads
/// answering 429, and `spare` with room. Each cycle up to the failed-probe
/// limit stays, makes no read after the 429 and counts no failed probe.
#[test]
fn an_ordinary_plan_login_whose_reads_answer_429_stays_with_no_read() {
    NOW.with(|c| c.set(chrono::Utc::now().timestamp()));
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &utc(Some(clock() + 20 * DAY)));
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
        assert_ne!(got, CycleOutcome::Swapped, "k={k} {log}");
        assert_ne!(live.as_deref(), Some("spare"), "k={k} {log}");
        assert_eq!(reads(), 0, "k={k} {log}");
        assert_eq!(ctx.failed_live, 0, "k={k} {log}");
    }
}

/// Issue #3879 with #3962: the credit fallback is live because its plan
/// windows are full. Its 100% plan reading, a minute old when its read
/// answers 429, makes no swap due: it is left on its failed-probe move
/// alone. The same reading of a login that is not the fallback does, and so
/// does a fallback read that failed for another reason.
#[test]
fn the_credit_fallbacks_full_plan_reading_makes_no_swap_due_on_a_429() {
    use super::super::fresh::live::last_due;
    use super::super::settings::CreditFallback;
    let e = env();
    let mut c = ctx_with(&e, |_, _| unreachable!("no cycle runs"));
    let t = now();
    c.live_series.note(&n(RESERVE), t - 60, 100.0, None, t);
    let failed = Probed::failed();
    let http429 = Some((&failed, Some(ProbeLabel::Http429)));
    let other = Some((&failed, Some(ProbeLabel::Transport)));
    let due = |c: &Ctx, failed| last_due(c, &n(RESERVE), t, Some(100.0), failed).is_some();
    assert!(due(&c, http429), "not the fallback: due");
    c.settings.credit_fallback = CreditFallback::of(RESERVE);
    assert!(!due(&c, http429), "the fallback on a 429: not due");
    assert!(due(&c, other), "the fallback on another failure: due");
}
