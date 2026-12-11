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
//! the decision's target and the live login. Each move also asserts the
//! swap line the cycle wrote to the fixture's rotate log: its reason suffix
//! (`msg::serve_way`) names the live login's state and the fallback taken,
//! and is absent when the target had session room. The blocked API key
//! passes over a credit login at or above `--session-at` while a plan login
//! below 100% of both windows is eligible, and takes it when none is.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::ledger::{KEY_EXHAUSTED, OverflowBlock};
use super::super::log::msg;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::overflow::{Fallback, ServeWay, Unserving};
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

/// The `swap <from>-><to>` lines of the fixture's rotate log; the
/// `swap record not written` note is not one.
fn swap_lines(f: &Fx) -> Vec<String> {
    let log = std::fs::read_to_string(&f.rs.log).unwrap_or_default();
    let is_swap =
        |m: &str| m.starts_with("swap ") && m.split(' ').nth(1).is_some_and(|w| w.contains("->"));
    let lines = log
        .lines()
        .filter(|l| l.split_once(' ').is_some_and(|(_, m)| is_swap(m)));
    lines.map(String::from).collect()
}

/// The reason suffix of a swap line off a login that cannot serve.
const NO_ROOM: &str = "; taken without session room by the margin: ";
const CREDIT: &str = "the live credit login cannot spend";
const KEY_BLOCKED: &str = "the live API key is blocked";
const BELOW_FULL: &str = "the best plan login below 100% of both windows";
const REGAINS: &str = "no plan login is below 100%, so the one that regains first";

/// The one swap line of the cycle, onto `to`.
fn the_swap_line(f: &Fx, to: &str) -> String {
    let lines = swap_lines(f);
    assert_eq!(lines.len(), 1, "one swap line: {lines:?}");
    let line = lines[0].clone();
    assert!(line.contains(&format!("->{to} ")), "onto {to}: {line}");
    line
}

/// The swap line onto `to` ends with the suffix for `live` and `fallback`.
fn assert_reason(f: &Fx, to: &str, live: &str, fallback: &str) {
    let line = the_swap_line(f, to);
    let suffix = format!("{NO_ROOM}{live}; {fallback}");
    assert!(line.contains(&suffix), "{suffix:?} in {line}");
}

/// A blocked credit login moves to the plan login the readings give,
/// although none has session room by the margin.
fn blocked_credit_moves(readings: [Probed; 3], to: &str) -> Fx {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{TIER1}:1"));
    let _env = private_env(&f, &c);
    block_credit(&f, TIER1);
    let target = live_login(&f, to);
    let got = cycle(&f, &mut c, credit_in_use(), plans(readings));
    assert_eq!(decided(), swap_to(to), "the decision");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "{to} is live");
    f
}

/// (a) Plan logins only at 96, 97 and 98% of the session: the move is to
/// the one at 96%.
#[test]
fn a_blocked_credit_login_moves_to_the_lowest_plan_login_without_session_room() {
    let f = blocked_credit_moves([plan(97.0), plan(96.0), plan(98.0)], CREDITS);
    assert_reason(&f, CREDITS, CREDIT, BELOW_FULL);
}

/// (b) The same with one plan login at 90%: the move is to that one.
#[test]
fn a_blocked_credit_login_moves_to_a_plan_login_at_90_percent() {
    let f = blocked_credit_moves([plan(97.0), plan(96.0), plan(90.0)], SPARE);
    let line = the_swap_line(&f, SPARE);
    assert!(
        !line.contains(NO_ROOM),
        "a target with session room: {line}"
    );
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
    let f = blocked_credit_moves(readings, SPARE);
    assert_reason(&f, SPARE, CREDIT, REGAINS);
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

/// The API key, marked with `first-credits`, made live and blocked;
/// `first-credits` blocked too when `credit_blocked`.
fn key_blocked(f: &Fx, c: &Ctx, credit_blocked: bool) {
    let from = Source::Profile(n(TIER1));
    swap(&f.store, &f.rs, &c.home, from, &n(KEY), now()).unwrap();
    if credit_blocked {
        block_credit(f, TIER1);
    }
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.platform_block = Some(OverflowBlock::key(KEY_EXHAUSTED, now() - 60, now() + 3600));
    f.rs.save_ledger(&l).unwrap();
}

/// One cycle on the blocked API key with `credit` as `first-credits`'s
/// reading and the plan logins at `readings`; the move is to `to`.
fn key_moves(credit_blocked: bool, credit: Probed, readings: [Probed; 3], to: &str) -> Fx {
    let (f, mut c) = fleet(&format!("{TIER1}:1,{KEY}"));
    let _env = private_env(&f, &c);
    key_blocked(&f, &c, credit_blocked);
    let target = live_login(&f, to);
    let mut others = plans(readings);
    others.push((n(TIER1), credit));
    let got = cycle(&f, &mut c, Probed::platform(), others);
    assert_eq!(decided(), swap_to(to), "the decision");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "{to} is live");
    f
}

/// (d) The blocked API key, with plan logins at 96 and 97% and no usable
/// credit login: the move is to the one at 96%.
#[test]
fn a_blocked_api_key_moves_to_the_lowest_plan_login_without_session_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let readings = [plan(96.0), plan(97.0), plan_full_for(RESET_IN)];
    let f = key_moves(true, credit_in_use(), readings, WORK);
    assert_reason(&f, WORK, KEY_BLOCKED, BELOW_FULL);
}

/// (f) The blocked API key, every plan login at 100% of its session and no
/// usable credit login: the move is to the one that resets first.
#[test]
fn a_blocked_api_key_with_every_plan_login_full_moves_to_the_earliest_reset() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let readings = [
        plan_full_for(RESET_IN / 2),
        plan_full_for(RESET_IN / 4),
        plan_full_for(RESET_IN),
    ];
    let f = key_moves(true, credit_in_use(), readings, CREDITS);
    assert_reason(&f, CREDITS, KEY_BLOCKED, REGAINS);
}

/// A usable credit login whose session is at 96%, at or above `--session-at`.
fn credit_at_line() -> Probed {
    let reading = Reading::Measured {
        session: 96.0,
        week: 100.0,
    };
    probed(reading, 96.0, 100.0)
}

/// (g) The blocked API key, a usable credit login at 96% of its session and
/// a plan login at 96%: the plan login is taken. A credit login at or above
/// `--session-at` meets its own limit as soon as the plan login does, and
/// costs money; it is passed over while a plan login below 100% of both
/// windows is eligible, as before #1906.
#[test]
fn a_blocked_api_key_passes_over_a_credit_login_at_the_line_for_a_plan_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let readings = [plan(96.0), plan(97.0), plan_full_for(RESET_IN)];
    let f = key_moves(false, credit_at_line(), readings, WORK);
    assert_reason(&f, WORK, KEY_BLOCKED, BELOW_FULL);
}

/// (h) The same credit login with every plan login at 100%: the credit
/// login is taken, ahead of the plan login that regains first.
#[test]
fn a_blocked_api_key_takes_a_credit_login_at_the_line_when_every_plan_login_is_full() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let readings = [
        plan_full_for(RESET_IN / 2),
        plan_full_for(RESET_IN / 4),
        plan_full_for(RESET_IN),
    ];
    let f = key_moves(false, credit_at_line(), readings, TIER1);
    let line = the_swap_line(&f, TIER1);
    assert!(!line.contains(NO_ROOM), "a credit target: {line}");
}

/// `msg::serve_way` gives the suffix only for the target it was recorded
/// for. When the freshness gate's re-read moves the swap to another login,
/// that login was not chosen by the fallback, so its line has no suffix.
#[test]
fn the_serve_way_suffix_names_only_the_recorded_target() {
    let way = ServeWay {
        to: n(WORK),
        live: Unserving::KeyBlocked,
        fallback: Fallback::RegainsFirst,
    };
    let want = format!("{NO_ROOM}{KEY_BLOCKED}; {REGAINS}");
    assert_eq!(msg::serve_way(Some(&way), &n(WORK)), want);
    assert_eq!(msg::serve_way(Some(&way), &n(SPARE)), "");
    assert_eq!(msg::serve_way(None, &n(WORK)), "");
    let way = ServeWay {
        to: n(SPARE),
        live: Unserving::CreditCannotSpend,
        fallback: Fallback::BelowFull,
    };
    let want = format!("{NO_ROOM}{CREDIT}; {BELOW_FULL}");
    assert_eq!(msg::serve_way(Some(&way), &n(SPARE)), want);
}
