//! Issue #3758: off a live login that cannot serve (a credit login that
//! cannot spend, or the blocked API key), when no plan login has session
//! room by the margin, the rotator takes the best plan login below 100% of
//! both windows, else the plan login that regains first. A working credit
//! login keeps the session-room rule of #1906 and stays.
//!
//! The real `run_cycle` runs on the #3504 and #1804 cycle fixtures: a
//! private HOME and profile root under the test's temporary folder, with
//! `first-credits` marked as a credit login and made live by the real swap.
//! A third plan login, `spare`, joins `work` and `team-credits`. `HOME`
//! points at the fixture's home for the run, and `AMPLIHACK_HOME`,
//! `CODEX_HOME` and every credential variable are removed. The usage source
//! is a stand-in (`Ctx.measure`) that hands the test's readings to the real
//! decision; the freshness gate's re-read returns the same readings. No
//! login is read, no `claude` starts and no request is made.
//!
//! Settings are `--session-at 95 --margin 3`. Each test asserts the outcome,
//! the decision's target and the live login. None reads a log line.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::ledger::{KEY_EXHAUSTED, OverflowBlock};
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::swap::{Source, swap};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{
    RESET_IN, TIER1, live_login, probed, swapped_earlier, tier1_live,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::test_support::{EnvGuard, env_lock};
use std::sync::Mutex;
use std::time::Duration;

/// The third plan login.
const SPARE: &str = "spare";
/// The API-key profile of the #1804 fixture.
const KEY: &str = "api-key";

/// The live login's reading and the others' readings for the next cycle,
/// which the stand-in usage source and the freshness gate's re-read return.
static LIVE: Mutex<Option<Probed>> = Mutex::new(None);
static OTHERS: Mutex<Vec<(ProfileName, Probed)>> = Mutex::new(Vec::new());
/// The decision of the last cycle.
static DECIDED: Mutex<Option<Decision>> = Mutex::new(None);

/// A plan login with `session` percent used and the week at 10%.
fn plan(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 10.0,
    };
    probed(reading, session, 10.0)
}

/// A plan login at 100% of its session window, which resets in `secs`.
fn plan_full_for(secs: i64) -> Probed {
    let mut p = probed(Reading::EXHAUSTED, 100.0, 10.0);
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(now() + secs);
    }
    p
}

/// A credit login in use: session empty, plan week full, no spend limit.
fn credit_in_use() -> Probed {
    let reading = Reading::Measured {
        session: 0.0,
        week: 100.0,
    };
    probed(reading, 0.0, 100.0)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert!(live_name(&snap.live).is_some(), "a profile is live");
    let live = LIVE.lock().unwrap().clone().expect("the live reading");
    let others = OTHERS.lock().unwrap().clone();
    let m = decide_measured(ctx, snap, live, others, now())?;
    *DECIDED.lock().unwrap() = Some(m.decision.clone());
    Ok(m)
}

fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    let others = OTHERS.lock().unwrap();
    let p = others
        .iter()
        .find(|(n, _)| n == who)
        .map(|(_, p)| p.clone());
    (p.expect("a target the decision read"), None)
}

/// The private environment of every test here.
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

/// `first-credits` live, marked with `overflow`, and `spare` stored as a
/// third plan login.
fn fleet(overflow: &str) -> (Fx, Ctx) {
    let (f, c) = tier1_live(overflow);
    f.store.add(&n(SPARE)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-spare", "emailAddress": "spare@example.com"}});
    private(
        &f.root.join(SPARE).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(SPARE).join(CREDS));
    (f, c)
}

/// A spend block on the credit login `who`, from now to the month's end:
/// it cannot spend.
fn block_credit(f: &Fx, who: &str) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    let block = OverflowBlock {
        kind: Some("spend_limit".into()),
        ..OverflowBlock::spend_limit(now())
    };
    l.overflow_blocked.insert(who.into(), block);
    f.rs.save_ledger(&l).unwrap();
}

/// The plan logins `work`, `team-credits` and `spare` at `plans`.
fn plans(plans: [Probed; 3]) -> Vec<(ProfileName, Probed)> {
    [WORK, CREDITS, SPARE]
        .into_iter()
        .map(n)
        .zip(plans)
        .collect()
}

/// One watch cycle with `live` and `others` as the readings.
fn cycle(f: &Fx, c: &mut Ctx, live: Probed, others: Vec<(ProfileName, Probed)>) -> CycleOutcome {
    *DECIDED.lock().unwrap() = None;
    *LIVE.lock().unwrap() = Some(live);
    *OTHERS.lock().unwrap() = others;
    swapped_earlier(f);
    c.measure = Some(measure);
    c.reread = Some(reread);
    c.settings.session_at = 95;
    c.settings.margin = 3;
    c.settings.week_at = 90;
    c.settings.target_week_max = 95;
    c.settings.overflow_wait = 300;
    run_cycle(c, Mode::Watch).unwrap()
}

fn decided() -> Option<Decision> {
    DECIDED.lock().unwrap().clone()
}

fn swap_to(who: &str) -> Option<Decision> {
    Some(Decision::Swap {
        to: n(who),
        reason: Reason::OverflowOut,
    })
}

/// A blocked credit login moves to the plan login the readings give,
/// although none has session room by the margin.
fn blocked_credit_moves(readings: [Probed; 3], to: &str) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    block_credit(&f, TIER1);
    let target = live_login(&f, to);
    let got = cycle(&f, &mut c, credit_in_use(), plans(readings));
    assert_eq!(decided(), swap_to(to), "the decision");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "{to} is live");
}

/// (a) Plan logins only at 96, 97 and 98% of the session: the move is to
/// the one at 96%.
#[test]
fn a_blocked_credit_login_moves_to_the_lowest_plan_login_without_session_room() {
    blocked_credit_moves([plan(97.0), plan(96.0), plan(98.0)], CREDITS);
}

/// (b) The same with one plan login at 90%: the move is to that one.
#[test]
fn a_blocked_credit_login_moves_to_a_plan_login_at_90_percent() {
    blocked_credit_moves([plan(97.0), plan(96.0), plan(90.0)], SPARE);
}

/// (e) Every plan login at 100% of its session, with different resets: the
/// move is to the one that resets first.
#[test]
fn a_blocked_credit_login_with_every_plan_login_full_moves_to_the_earliest_reset() {
    let readings = [
        plan_full_for(RESET_IN),
        plan_full_for(RESET_IN / 2),
        plan_full_for(RESET_IN / 4),
    ];
    blocked_credit_moves(readings, SPARE);
}

/// (c) A working credit login, with no block, keeps the session-room rule:
/// with every plan login at 96% it stays.
#[test]
fn a_working_credit_login_with_plan_logins_at_96_percent_stays() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    let tier1 = f.home_login();
    let readings = plans([plan(96.0), plan(96.0), plan(96.0)]);
    let got = cycle(&f, &mut c, credit_in_use(), readings);
    assert_eq!(decided(), Some(Decision::Stay), "the decision");
    assert_eq!(got, CycleOutcome::Stayed);
    assert_eq!(f.home_login(), tier1, "the credit login stays live");
}

/// (d) The blocked API key, with plan logins at 96 and 97% and no usable
/// credit login: the move is to the one at 96%.
#[test]
fn a_blocked_api_key_moves_to_the_lowest_plan_login_without_session_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{TIER1}:1,{KEY}"));
    let _env = private_env(&f, &c);
    let from = Source::Profile(n(TIER1));
    swap(&f.store, &f.rs, &c.home, from, &n(KEY), now()).unwrap();
    block_credit(&f, TIER1);
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.platform_block = Some(OverflowBlock::key(KEY_EXHAUSTED, now() - 60, now() + 3600));
    f.rs.save_ledger(&l).unwrap();
    let work = live_login(&f, WORK);
    let mut others = plans([plan(96.0), plan(97.0), plan(100.0)]);
    others[2].1 = plan_full_for(RESET_IN);
    others.push((n(TIER1), credit_in_use()));
    let got = cycle(&f, &mut c, Probed::platform(), others);
    assert_eq!(decided(), swap_to(WORK), "the decision");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), work, "work is live");
}
