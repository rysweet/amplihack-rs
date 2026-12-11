//! Issue #3765: a spent live plan login moves onto a marked credit login
//! while the only other plan login is short of `--session-at` minus
//! `--margin`, and so has no session room a swap target needs. With tier 1
//! occupied by a running session, the move takes tier 2. A plan login with
//! session room is still taken ahead of credits.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, a stand-in ledger, and
//! `work` live as a plan login. `spare` is a second plan login,
//! `first-credits` is marked at tier 1, `team-credits` at tier 2 and the
//! API key after them. `HOME` points at the fixture's home for the run, and
//! `AMPLIHACK_HOME`, `CODEX_HOME` and every credential variable are
//! removed. The usage source is a stand-in (`Ctx.measure`) that hands the
//! test's readings to the real decision; the freshness gate's re-read
//! returns the same readings. The liveness scan is a stand-in too. No login
//! is read, no `claude` starts and no request is made.
//!
//! Settings are `--session-at 95 --margin 3 --week-at 90
//! --target-week-max 95 --overflow-wait 300`; every plan reset is four
//! hours away, except in (d) and (e), where `spare`'s session reset is
//! inside the wait or has passed. Each test asserts the decision and the
//! plan logins that held overflow; none pins the wording of a message.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::identify::Skip;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::overflow::Hold;
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{TIER1, live_login, probed};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{Liveness, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::test_support::{EnvGuard, env_lock};
use std::collections::BTreeSet;
use std::sync::Mutex;
use std::time::Duration;

/// The second plan login.
const SPARE: &str = "spare";
/// The API-key profile of the #1804 fixture.
const KEY: &str = "api-key";

/// The live login's reading and the others' readings for the cycle, which
/// the stand-in usage source and the freshness gate's re-read return.
static LIVE: Mutex<Option<Probed>> = Mutex::new(None);
static OTHERS: Mutex<Vec<(ProfileName, Probed)>> = Mutex::new(Vec::new());
/// A decision and the plan logins that held overflow with it.
type Decided = (Decision, Vec<(ProfileName, Hold)>);

/// The decision of the last cycle and the plan logins that held overflow.
static DECIDED: Mutex<Option<Decided>> = Mutex::new(None);
/// The logins the last cycle's snapshot skipped, and why.
static SKIPS: Mutex<Vec<(ProfileName, Skip)>> = Mutex::new(Vec::new());
/// The logins the last cycle read again, in order.
static REREADS: Mutex<Vec<ProfileName>> = Mutex::new(Vec::new());
/// A fresh reading the re-read returns for one login in place of its stored
/// one.
static FRESH: Mutex<Option<(ProfileName, Probed)>> = Mutex::new(None);

/// A login with `session` percent used and the week at 10%.
fn at(session: f64) -> Probed {
    if session >= 100.0 {
        return probed(Reading::EXHAUSTED, 100.0, 10.0);
    }
    let reading = Reading::Measured {
        session,
        week: 10.0,
    };
    probed(reading, session, 10.0)
}

/// Hands the test's readings to the real decision. Like the real usage
/// source, it reads no login the snapshot skipped, such as one a session
/// runs on; those skips are kept for the test.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(WORK)), "work is live");
    let live = LIVE.lock().unwrap().clone().expect("the live reading");
    let mut others = OTHERS.lock().unwrap().clone();
    others.retain(|(who, _)| !snap.skips.iter().any(|(n, _)| n == who));
    *SKIPS.lock().unwrap() = snap.skips.clone();
    let m = decide_measured(ctx, snap, live, others, now())?;
    *DECIDED.lock().unwrap() = Some((m.decision.clone(), m.overflow_held.clone()));
    Ok(m)
}

fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    REREADS.lock().unwrap().push(who.clone());
    if let Some((n, p)) = FRESH.lock().unwrap().clone()
        && &n == who
    {
        return (p, None);
    }
    let others = OTHERS.lock().unwrap();
    let p = others
        .iter()
        .find(|(n, _)| n == who)
        .map(|(_, p)| p.clone());
    (p.expect("a login the decision read"), None)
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

/// Adds the OAuth login `name` to the fixture's profile root.
fn add(f: &Fx, name: &str) {
    f.store.add(&n(name)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": format!("u-{name}"), "emailAddress": format!("{name}@example.com")}});
    private(
        &f.root.join(name).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(name).join(CREDS));
}

/// `work` live, `spare` a second plan login, `first-credits` at tier 1,
/// `team-credits` at tier 2 and the API key after them.
fn fleet() -> (Fx, Ctx) {
    let f = fx_credits();
    add(&f, TIER1);
    add(&f, SPARE);
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={TIER1}:1,{CREDITS}:2,{KEY}\n"),
    );
    let c = f.ctx(|_| panic!("no login check: the API key is not a target"));
    (f, c)
}

/// The readings of the other logins: `spare` at `spare`, both credit
/// logins with room and the API key.
fn others(spare: f64) -> Vec<(ProfileName, Probed)> {
    vec![
        (n(SPARE), at(spare)),
        (n(CREDITS), at(10.0)),
        (n(TIER1), at(10.0)),
        (n(KEY), Probed::platform()),
    ]
}

/// One watch cycle with `work` spent and `others` as the readings.
fn cycle(c: &mut Ctx, others: Vec<(ProfileName, Probed)>) -> CycleOutcome {
    *DECIDED.lock().unwrap() = None;
    REREADS.lock().unwrap().clear();
    *LIVE.lock().unwrap() = Some(at(100.0));
    *OTHERS.lock().unwrap() = others;
    c.measure = Some(measure);
    c.reread = Some(reread);
    c.settings.session_at = 95;
    c.settings.margin = 3;
    c.settings.week_at = 90;
    c.settings.target_week_max = 95;
    c.settings.overflow_wait = 300;
    run_cycle(c, Mode::Watch).unwrap()
}

/// [`others`] with `spare` at `session`% and its session resetting at
/// `reset`.
fn others_resetting(session: f64, reset: i64) -> Vec<(ProfileName, Probed)> {
    let mut o = others(session);
    let spare = &mut o[0].1;
    if let Some(w) = spare.windows.session.as_mut() {
        w.resets_at = Some(reset);
    }
    o
}

fn decided() -> Decided {
    DECIDED.lock().unwrap().clone().expect("a decision")
}

fn onto(who: &str, reason: Reason) -> Decision {
    Decision::Swap { to: n(who), reason }
}

/// (a) `spare` at 94% has no session room: the cycle moves onto tier 1,
/// and `spare` holds nothing.
#[test]
fn a_plan_login_short_of_the_margin_leaves_the_move_onto_credits() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet();
    let _env = private_env(&f, &c);
    let tier1 = live_login(&f, TIER1);
    let got = cycle(&mut c, others(94.0));
    let (d, held) = decided();
    assert_eq!(d, onto(TIER1, Reason::OverflowIn), "the decision");
    assert!(
        !held.contains(&(n(SPARE), Hold::Target)),
        "spare holds no tier: {held:?}"
    );
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), tier1, "tier 1 is live");
}

/// (b) As (a), with a session running on tier 1: the move takes tier 2.
/// The readings are those of (a), so the running session alone sets the
/// two cases apart.
#[test]
fn a_session_on_tier_1_leaves_the_move_to_tier_2() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet();
    let _env = private_env(&f, &c);
    c.scan = |_| Liveness::Known(BTreeSet::from([TIER1.to_string()]));
    let tier2 = live_login(&f, CREDITS);
    let got = cycle(&mut c, others(94.0));
    assert!(
        SKIPS
            .lock()
            .unwrap()
            .contains(&(n(TIER1), Skip::SessionRunning)),
        "tier 1 is skipped for its session"
    );
    assert_eq!(
        decided().0,
        onto(CREDITS, Reason::OverflowIn),
        "the decision"
    );
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), tier2, "tier 2 is live");
}

/// (c) `spare` at 92% has session room: the cycle swaps to it, not onto
/// credits.
#[test]
fn a_plan_login_with_session_room_is_taken_ahead_of_credits() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet();
    let _env = private_env(&f, &c);
    let spare = live_login(&f, SPARE);
    let got = cycle(&mut c, others(92.0));
    let Decision::Swap { to, reason } = decided().0 else {
        panic!("a swap: {:?}", decided().0);
    };
    assert_eq!(to, n(SPARE), "the target");
    assert_ne!(reason, Reason::OverflowIn, "a plan move");
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), spare, "spare is live");
}

/// (d) `spare` at 94%, in the margin band, with its session reset inside
/// `--overflow-wait`: it regains session room at that reset, as a login at
/// 96% would, so it holds overflow and the cycle does not move onto credits.
#[test]
fn a_margin_band_login_resetting_within_the_wait_holds_overflow() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet();
    let _env = private_env(&f, &c);
    *FRESH.lock().unwrap() = None;
    let work = f.home_login();
    let got = cycle(&mut c, others_resetting(94.0, now() + 120));
    let (d, held) = decided();
    assert!(
        held.contains(&(n(SPARE), Hold::ResetsInWait)),
        "spare holds overflow until its reset: {held:?}"
    );
    assert_ne!(d, onto(TIER1, Reason::OverflowIn), "no move onto tier 1");
    assert_ne!(d, onto(CREDITS, Reason::OverflowIn), "no move onto tier 2");
    assert_ne!(got, CycleOutcome::Swapped, "the cycle stays");
    assert_eq!(f.home_login(), work, "work is still live");
}

/// (e) `spare` at 94%, in the margin band, with a stored session reset that
/// has passed: the reading is out of date (#3558), so the cycle reads
/// `spare` again before it spends credits. The fresh reading shows a new
/// session at 5%, and the cycle takes `spare`.
#[test]
fn a_margin_band_login_with_a_passed_reset_is_read_again() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet();
    let _env = private_env(&f, &c);
    *FRESH.lock().unwrap() = Some((n(SPARE), at(5.0)));
    let spare = live_login(&f, SPARE);
    let got = cycle(&mut c, others_resetting(94.0, now() - 60));
    *FRESH.lock().unwrap() = None;
    assert!(
        REREADS.lock().unwrap().contains(&n(SPARE)),
        "spare is read again: {:?}",
        REREADS.lock().unwrap()
    );
    // The stand-in usage source records the first decision only, which
    // counts `spare` as unknown; the decision on the fresh reading is seen
    // in the outcome and the live login.
    let (_, held) = decided();
    assert!(
        held.contains(&(n(SPARE), Hold::NotMeasured)),
        "spare is unknown until it is read: {held:?}"
    );
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), spare, "spare is live, not a credit login");
}
