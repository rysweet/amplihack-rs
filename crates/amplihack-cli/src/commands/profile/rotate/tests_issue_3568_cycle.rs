//! Issue #3568: a usage-limit message from a step on the live credit login
//! leaves it without room, and the cycle that reads it leaves the login by
//! the usual target rule; with no eligible plan login, it moves to the plan
//! login that regains capacity first. A credit login that is not live gets
//! no event (what remains of the issue #3537 exemption). Issue #3997: the
//! limit is a one-time event, handed to the next cycle, never a stored mark.
//!
//! The real step writer (`note_limit`) and the real `run_cycle` run on the
//! #3504 cycle fixture: a private HOME and profile root under the test's
//! temporary folder, with `first-credits` marked as a credit login and made
//! live by the real swap. `HOME` points at the fixture's home for the run,
//! and `AMPLIHACK_HOME`, `CODEX_HOME` and every credential variable are
//! removed. The usage source is a stand-in (`Ctx.measure`) that hands the
//! test's readings to the real decision: no login is read, no `claude`
//! starts and no request is made.
//!
//! The tests assert on the decision, the outcome, the live login and the
//! hand-off folder. None reads a log line.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::spend_blocks::WEEK_LIMIT;
use super::super::step_block::{handoff, note_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, WORK, n};
use super::tests_issue_3504_cycle::{
    RESET_IN, TIER1, live_login, probed, swapped_earlier, tier1_live,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::log::Sink;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use std::sync::Mutex;
use std::time::Duration;

const DAY: i64 = 86_400;

/// The decision of the last cycle.
static DECIDED: Mutex<Option<Decision>> = Mutex::new(None);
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
/// `work` and `team-credits`, with the cycle's limit events as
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
        limited: ctx.limited.clone(),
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
/// cycle and stating a reset three days on.
fn weekly_notice(f: &Fx, who: &str) {
    let at = now() - 60;
    note_limit(&f.root, &n(who), at, Some(at + 3 * DAY), LimitKind::Weekly);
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
fn a_weekly_notice_on_the_live_credit_login_is_an_event_and_the_cycle_leaves_it() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    weekly_notice(&f, TIER1);
    assert_eq!(handoff::pending(&f.rs).len(), 1, "one hand-off");
    // Issue #1906, rule 1: the way off is a plan login with session room.
    let other = live_login(&f, CREDITS);
    let (got, decided) = cycle(&f, &mut c, one_plan_below);
    assert_eq!(decided, swap_to(CREDITS), "the plan login with room");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), other, "the plan login is live");
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the event was read once"
    );
}

/// Issue #3568 moved a credit login with no room to the best plan login at
/// or above `--session-at`, else to the one that regains first. Issue
/// #1906, rule 1 (the maintainer's ruling of 11 December 01:37Z): every
/// move onto a plan login needs session room, at or below 85 minus the
/// margin here, so the cycle raised the ALERT. Issue #3758 changed this
/// expectation back: rule 1 is set aside off a credit login that cannot
/// serve. With both plan logins at 90% and 92% the move is to the best of
/// them, `work`; with both at 100%, to the one that regains first,
/// `team-credits`.
#[test]
fn with_no_plan_login_with_session_room_a_limited_credit_login_still_moves() {
    for (measure, to) in [(plans_near as MeasureFn, WORK), (plans_full, CREDITS)] {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
        let _env = private_env(&f, &c);
        weekly_notice(&f, TIER1);
        let other = live_login(&f, to);
        let (got, decided) = cycle(&f, &mut c, measure);
        assert_eq!(decided, swap_to(to), "{to}");
        assert_eq!(got, CycleOutcome::Swapped);
        assert_eq!(f.home_login(), other, "{to} is live");
    }
}

#[test]
fn the_next_cycle_without_an_event_keeps_the_credit_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let tier1 = f.home_login();
    // No plan login has room and no event names the credit login.
    let (got, decided) = cycle(&f, &mut c, plans_full);
    assert_eq!(decided, Some(Decision::Stay), "the credit login is usable");
    assert_eq!(got, CycleOutcome::Stayed);
    assert_eq!(f.home_login(), tier1);
}

#[test]
fn a_weekly_notice_on_a_credit_login_that_is_not_live_is_no_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    // `team-credits` is a second credit login; `first-credits` is live.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let _env = private_env(&f, &c);
    weekly_notice(&f, CREDITS);
    assert!(
        handoff::pending(&f.rs).is_empty(),
        "the #3537 exemption still covers it"
    );
    let tier1 = f.home_login();
    let (got, decided) = cycle(&f, &mut c, plans_full);
    assert_eq!(decided, Some(Decision::Stay), "the decision is unchanged");
    assert_eq!(got, CycleOutcome::Stayed);
    assert_eq!(f.home_login(), tier1);
}

#[test]
fn a_handed_on_event_for_the_live_credit_login_is_read() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let _env = private_env(&f, &c);
    let at = now();
    for who in [TIER1, CREDITS] {
        assert!(handoff::hand_on(
            &f.rs,
            &n(who),
            at,
            Some(at + DAY),
            WEEK_LIMIT
        ));
    }
    let mut out = Sink::new(None, false, true);
    let events = handoff::apply_pending(&f.rs, at + 1, &mut out);
    assert_eq!(
        events.get(&n(TIER1)),
        Some(&WEEK_LIMIT),
        "the live credit login's is read"
    );
    assert!(
        !events.contains_key(&n(CREDITS)),
        "the other credit login's is not"
    );
    assert!(handoff::pending(&f.rs).is_empty());
}
