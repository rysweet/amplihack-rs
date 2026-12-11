//! Issue #3568: a usage-limit message from a step on the live credit login
//! blocks it until the stated reset, and the same cycle leaves it by the
//! usual target rule; with no eligible plan login, it moves to the plan login
//! that regains capacity first. The block ends early once the accepted-call
//! check shows a call accepted. A credit login that is not live still gets no
//! block (what remains of the issue #3537 exemption).
//!
//! The real step writer (`note_limit_block`) and the real `run_cycle` run on
//! the #3504 cycle fixture: a private HOME and profile root under the test's
//! temporary folder, with `first-credits` marked as a credit login and made
//! live by the real swap. `HOME` points at the fixture's home for the run,
//! and `AMPLIHACK_HOME`, `CODEX_HOME` and every credential variable are
//! removed. The usage source is a stand-in (`Ctx.measure`) that hands the
//! test's readings to the real decision, and the accepted-call check is a
//! stub (`Ctx.call_check`): no login is read, no `claude` starts and no
//! request is made.
//!
//! The tests assert on the decision, the outcome, the live login and the
//! blocks `profile overflow list` reads. None reads a log line.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::spend_blocks::call_check;
use super::super::step_block::{handoff, note_limit_block};
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, WORK, n};
use super::tests_issue_3504_cycle::{
    RESET_IN, TIER1, listed, live_login, probed, swapped_earlier, tier1_live,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::log::Sink;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

const DAY: i64 = 86_400;

/// The decision of the last cycle, and the logins the stub check was asked
/// about, with whether each was live.
static DECIDED: Mutex<Option<Decision>> = Mutex::new(None);
static CHECKED: Mutex<Vec<(ProfileName, bool)>> = Mutex::new(Vec::new());
static CALLS: AtomicUsize = AtomicUsize::new(0);
/// The plan logins' readings of the last decision, which the freshness
/// gate's re-read returns.
static READINGS: Mutex<Vec<(ProfileName, Probed)>> = Mutex::new(Vec::new());

/// The live credit login as it read when its sessions stood at the weekly
/// notice: session empty, week full, no spend limit.
fn credit_at_notice() -> Probed {
    let reading = Reading::Measured {
        session: 0.0,
        week: 100.0,
    };
    probed(reading, 0.0, 100.0)
}

/// A plan login with `session` percent used and the week at 40%.
fn plan(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 40.0,
    };
    probed(reading, session, 40.0)
}

/// A plan login at 100% of its session window, which resets in `secs`.
fn plan_full_for(secs: i64) -> Probed {
    let mut p = probed(Reading::EXHAUSTED, 100.0, 40.0);
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(now() + secs);
    }
    p
}

/// The real decision on the live credit login and the two plan logins
/// `work` and `team-credits`, with the cycle's accepted calls as
/// `measure_and_decide` gathers them; the decision is kept for the test.
fn decide(
    ctx: &Ctx,
    snap: &Snap,
    work: Probed,
    other: Probed,
) -> Result<Measurement, ProfileError> {
    assert_eq!(
        live_name(&snap.live),
        Some(&n(TIER1)),
        "the credit login is live"
    );
    let extra = Extra {
        accepted: call_check::for_cycle(ctx, snap).accepted,
        ..Extra::default()
    };
    let others = vec![(n(WORK), work), (n(CREDITS), other)];
    *READINGS.lock().unwrap() = others.clone();
    let m = decide_with(ctx, snap, credit_at_notice(), others, now(), &extra)?;
    *DECIDED.lock().unwrap() = Some(m.decision.clone());
    Ok(m)
}

/// Both plan logins at or above `--session-at` and below 100%.
fn plans_near(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide(ctx, snap, plan(90.0), plan(92.0))
}

/// `team-credits` below `--session-at`, `work` above it.
fn one_plan_below(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide(ctx, snap, plan(90.0), plan(10.0))
}

/// Both plan logins at 100%; `team-credits` resets first.
fn plans_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide(
        ctx,
        snap,
        plan_full_for(RESET_IN),
        plan_full_for(RESET_IN / 2),
    )
}

/// The freshness gate's re-read of a move's target: the reading the
/// decision had, taken again now.
fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    let readings = READINGS.lock().unwrap();
    let p = readings
        .iter()
        .find(|(n, _)| n == who)
        .map(|(_, p)| p.clone());
    (p.expect("a target the decision read"), None)
}

fn accepted(_: &Ctx, who: &ProfileName, live: bool, _: Duration) -> CallAnswer {
    CALLS.fetch_add(1, Ordering::SeqCst);
    CHECKED.lock().unwrap().push((who.clone(), live));
    CallAnswer::Accepted
}

fn declined(_: &Ctx, who: &ProfileName, live: bool, _: Duration) -> CallAnswer {
    CALLS.fetch_add(1, Ordering::SeqCst);
    CHECKED.lock().unwrap().push((who.clone(), live));
    CallAnswer::Declined
}

/// The private environment of every test here: `HOME` at the fixture's
/// home, the profile root at its root, and nothing inherited that could
/// point a read elsewhere.
fn private_env(f: &Fx, c: &Ctx) -> EnvGuard {
    let mut g = EnvGuard::set([
        ("HOME", c.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.root.to_str().unwrap()),
    ]);
    for var in ["AMPLIHACK_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    g
}

/// The step's weekly-limit message on `who`, met a minute before the
/// cycle and stating a reset three days on; returns that reset.
fn weekly_notice(f: &Fx, who: &str) -> i64 {
    let at = now() - 60;
    let reset = at + 3 * DAY;
    note_limit_block(&f.root, &n(who), at, Some(reset), LimitKind::Weekly);
    reset
}

fn cycle(f: &Fx, c: &mut Ctx, measure: MeasureFn) -> (CycleOutcome, Option<Decision>) {
    *DECIDED.lock().unwrap() = None;
    swapped_earlier(f);
    c.measure = Some(measure);
    c.reread = Some(reread);
    c.settings.session_at = 85;
    c.settings.week_at = 90;
    c.settings.target_week_max = 95;
    c.settings.overflow_wait = 300;
    let got = run_cycle(c, Mode::Watch).unwrap();
    (got, DECIDED.lock().unwrap().clone())
}

fn swap_to(who: &str) -> Option<Decision> {
    Some(Decision::Swap {
        to: n(who),
        reason: Reason::OverflowOut,
    })
}

#[test]
fn a_weekly_notice_on_the_live_credit_login_blocks_it_and_the_cycle_leaves_it() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let reset = weekly_notice(&f, TIER1);
    assert_eq!(
        listed(&f, TIER1),
        Some(reset),
        "blocked until the stated reset"
    );
    // Repeated notices leave the one block as it is.
    weekly_notice(&f, TIER1);
    assert_eq!(listed(&f, TIER1), Some(reset));
    // Issue #1906, rule 1: the way off is a plan login with session room.
    let other = live_login(&f, CREDITS);
    let (got, decided) = cycle(&f, &mut c, one_plan_below);
    assert_eq!(decided, swap_to(CREDITS), "the plan login with room");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), other, "the plan login is live");
    assert_eq!(
        listed(&f, TIER1),
        Some(reset),
        "the credit login stays blocked"
    );
}

#[test]
fn with_a_plan_login_below_session_at_the_decision_is_that_plan_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let reset = weekly_notice(&f, TIER1);
    let other = live_login(&f, CREDITS);
    let (got, decided) = cycle(&f, &mut c, one_plan_below);
    assert_eq!(decided, swap_to(CREDITS));
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), other);
    assert_eq!(listed(&f, TIER1), Some(reset));
}

/// Issue #3568 moved a blocked credit login to the best plan login at or
/// above `--session-at`, else to the one that regains first. Issue #1906,
/// rule 1 (the maintainer's ruling of 11 December 01:37Z): every move onto
/// a plan login needs session room, at or below 85 minus the margin here,
/// so the cycle raised the ALERT. Issue #3758 changed this expectation back
/// and kept the fixtures: the blocked credit login declines every call, so
/// rule 1 is set aside off it. With both plan logins at 90% and 92% the move
/// is to the best of them, `work`; with both at 100%, to the one that
/// regains first, `team-credits`. The block stands.
#[test]
fn with_no_plan_login_with_session_room_a_blocked_credit_login_still_moves() {
    for (measure, to) in [(plans_near as MeasureFn, WORK), (plans_full, CREDITS)] {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
        let _env = private_env(&f, &c);
        let reset = weekly_notice(&f, TIER1);
        let other = live_login(&f, to);
        let (got, decided) = cycle(&f, &mut c, measure);
        assert_eq!(decided, swap_to(to), "{to}");
        assert_eq!(got, CycleOutcome::Swapped);
        assert_eq!(f.home_login(), other, "{to} is live");
        assert_eq!(listed(&f, TIER1), Some(reset));
    }
}

#[test]
fn a_blocked_credit_login_whose_call_is_accepted_is_unblocked_and_kept() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    weekly_notice(&f, TIER1);
    let tier1 = f.home_login();
    CHECKED.lock().unwrap().clear();
    c.call_check = Some(accepted);
    // No plan login has room, so only an ended block keeps the login live.
    let (got, decided) = cycle(&f, &mut c, plans_full);
    assert_eq!(listed(&f, TIER1), None, "the block ended");
    assert_eq!(decided, Some(Decision::Stay), "the credit login is usable");
    assert_eq!(got, CycleOutcome::Stayed);
    assert_eq!(f.home_login(), tier1);
    assert_eq!(*CHECKED.lock().unwrap(), vec![(n(TIER1), true)]);
}

#[test]
fn a_blocked_credit_login_whose_call_is_declined_stays_blocked_and_is_left() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let reset = weekly_notice(&f, TIER1);
    CHECKED.lock().unwrap().clear();
    c.call_check = Some(declined);
    // Issue #1906: `team-credits` at 10% has session room, so it is the way off.
    let (got, decided) = cycle(&f, &mut c, one_plan_below);
    assert_eq!(listed(&f, TIER1), Some(reset), "the block stands");
    assert_eq!(decided, swap_to(CREDITS));
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(*CHECKED.lock().unwrap(), vec![(n(TIER1), true)]);
}

#[test]
fn no_call_is_made_without_a_block_or_in_a_dry_run() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let before = CALLS.load(Ordering::SeqCst);
    c.call_check = Some(declined);
    let (got, _) = cycle(&f, &mut c, plans_full);
    assert_eq!(
        got,
        CycleOutcome::Stayed,
        "an unblocked credit login is kept"
    );
    assert_eq!(CALLS.load(Ordering::SeqCst), before, "no block, no call");
    weekly_notice(&f, TIER1);
    c.measure = Some(plans_full);
    run_cycle(&mut c, Mode::DryRun).unwrap();
    assert_eq!(
        CALLS.load(Ordering::SeqCst),
        before,
        "a dry run makes no call"
    );
}

#[test]
fn a_weekly_notice_on_a_credit_login_that_is_not_live_writes_no_block() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    // `team-credits` is a second credit login; `first-credits` is live.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let _env = private_env(&f, &c);
    weekly_notice(&f, CREDITS);
    assert_eq!(
        listed(&f, CREDITS),
        None,
        "the #3537 exemption still covers it"
    );
    let tier1 = f.home_login();
    let (got, decided) = cycle(&f, &mut c, plans_full);
    assert_eq!(decided, Some(Decision::Stay), "the decision is unchanged");
    assert_eq!(got, CycleOutcome::Stayed);
    assert_eq!(f.home_login(), tier1);
}

#[test]
fn a_handed_on_block_for_the_live_credit_login_is_applied() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let _env = private_env(&f, &c);
    let at = now();
    for who in [TIER1, CREDITS] {
        assert!(handoff::hand_on(
            &f.rs,
            &n(who),
            at,
            at + DAY,
            LimitKind::Weekly
        ));
    }
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&f.rs, at + 1, &mut out);
    assert_eq!(
        listed(&f, TIER1),
        Some(at + DAY),
        "the live credit login's is applied"
    );
    assert_eq!(listed(&f, CREDITS), None, "the other credit login's is not");
    assert!(handoff::pending(&f.rs).is_empty());
}
