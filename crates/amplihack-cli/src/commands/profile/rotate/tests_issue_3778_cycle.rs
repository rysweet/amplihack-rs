//! Issue #3778: a credit login whose usage probe failed stays a candidate
//! for the move onto overflow, and the accepted-call check before the move
//! (`credit_entry`) decides, as the rule of #3627 says.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: a private HOME and
//! profile root under the test's temporary folder. The plan login `work` is
//! live and spent, the plan login `spare` is spent too, and three logins
//! are marked: the credit logins `first-credits` (tier 1) and
//! `team-credits` (tier 2), and the API key `api-key`. `HOME` points at the
//! fixture's home, and `AMPLIHACK_HOME`, `CODEX_HOME` and every credential
//! variable are removed. The usage source is a stand-in (`Ctx.measure`)
//! that hands the test's readings to the real decision with the cycle's
//! limit events the prelude read, and the accepted-call check is a stub (`Ctx.call_check`)
//! that counts its calls. The ledger and the swap record are the real ones
//! under the fixture root. No login is read, no `claude` starts and no
//! request is made.
//!
//! One test starts on the API key: a first cycle with every credit call
//! declined moves onto it, and the next cycle leaves it for a credit login
//! whose probe failed, through the freshness gate and the entry call.
//!
//! The tests assert on the outcome, the live login, the swap record, the
//! stub's calls, the hand-off folder, and the unknown
//! plan logins the decision names. None checks the wording of a line. The
//! last test checks that the rotate log carries the line the cycle builds
//! (`credit_why::line`) for each credit login whose probe failed, and how
//! often; it compares with that function's output, not with fixed text.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Probed, Reading};
use super::super::ledger::RotateState;
use super::super::measure::ProbeLabel;
use super::super::measure::probe_reading::credit_why;
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::step_block::{handoff, note_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{TIER1, live_login, probed, swapped_earlier};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS, Probe};
use crate::commands::profile::usage_direct::reason;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::rotator_status::swap_record::read_swap;
use std::sync::Mutex;
use std::time::Duration;

/// The marked API-key profile of the #1804 fixture.
const KEY: &str = "api-key";
/// A second plan login, spent unless a test says otherwise.
const SPARE: &str = "spare";

/// The stub's answer for each login; a login not listed is declined.
static ANSWERS: Mutex<Vec<(String, CallAnswer)>> = Mutex::new(Vec::new());
/// The logins the stub was asked about, in order.
static CALLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The readings the stand-in usage source hands to the decision.
static READINGS: Mutex<Vec<(String, Probed)>> = Mutex::new(Vec::new());
/// The unknown plan logins and the logins that held the API key back, as
/// the last decision named them.
static NAMED: Mutex<(Vec<ProfileName>, Vec<ProfileName>)> = Mutex::new((Vec::new(), Vec::new()));

fn stub(_: &Ctx, who: &ProfileName, _live: bool, _: std::time::Duration) -> CallAnswer {
    // Issue #3997: a move onto the API key makes the same call. The key here
    // serves, and its call is not counted.
    if who.as_str() == KEY {
        return CallAnswer::Accepted;
    }
    CALLED.lock().unwrap().push(who.to_string());
    ANSWERS
        .lock()
        .unwrap()
        .iter()
        .find(|(n, _)| n == who.as_str())
        .map_or(CallAnswer::Declined, |(_, a)| *a)
}

fn answers(list: &[(&str, CallAnswer)]) {
    *ANSWERS.lock().unwrap() = list.iter().map(|(n, a)| (n.to_string(), *a)).collect();
}

fn called() -> Vec<String> {
    std::mem::take(&mut *CALLED.lock().unwrap())
}

/// A login at 100% of both windows, resetting beyond `--overflow-wait`.
fn spent() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 100.0)
}

/// Sets the readings: both credit logins read `failed` with no spend limit,
/// the API key reads `key`, `spare` reads `spare` and `work` is spent.
fn readings(key: Probed, spare: Probed) {
    let failed = Probed::failed();
    assert!(!failed.spend_limit);
    *READINGS.lock().unwrap() = vec![
        (WORK.into(), spent()),
        (SPARE.into(), spare),
        (TIER1.into(), failed.clone()),
        (CREDITS.into(), failed),
        (KEY.into(), key),
    ];
}

fn reading_of(who: &ProfileName) -> Probed {
    READINGS
        .lock()
        .unwrap()
        .iter()
        .find(|(n, _)| n == who.as_str())
        .map(|(_, p)| p.clone())
        .unwrap_or_else(|| panic!("no reading set for {who}"))
}

/// The stand-in usage source: the test's readings, decided on by the real
/// decision with the limit events the cycle's prelude read. The live
/// login is `work`, spent, or the API key with its synthetic reading.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = if snap.platform_live() {
        Probed::platform()
    } else {
        assert_eq!(live_name(&snap.live), Some(&n(WORK)), "work is live");
        spent()
    };
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), reading_of(c)))
        .collect();
    let extra = Extra {
        limited: ctx.limited.clone(),
        ..Extra::default()
    };
    let m = decide_with(ctx, snap, live, others, now(), &extra)?;
    *NAMED.lock().unwrap() = (m.unknown_plan.clone(), m.key_held.clone());
    Ok(m)
}

/// The #1804 fixture with `spare` and `first-credits` added, both credit
/// logins and the API key marked, and the stub check installed. `key_ok`
/// says whether the API key's login check passes.
fn start(key_ok: bool) -> (Fx, Ctx) {
    let f = fx_credits();
    for (who, uuid) in [(SPARE, "u-spare"), (TIER1, "u-first")] {
        f.store.add(&n(who)).unwrap();
        let account = serde_json::json!({"oauthAccount": {
            "accountUuid": uuid, "emailAddress": format!("{who}@example.com")}});
        private(&f.root.join(who).join(".claude.json"), &account.to_string());
        login(&f.root.join(who).join(CREDS));
    }
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={TIER1}:1,{CREDITS}:2,{KEY}\n"),
    );
    let mut c = if key_ok {
        f.ctx(|_| Ok("fake"))
    } else {
        f.ctx(|_| Err("fake failure".into()))
    };
    c.call_check = Some(stub);
    c.settings.overflow_wait = 300;
    let measure: MeasureFn = measure;
    c.measure = Some(measure);
    answers(&[]);
    called();
    readings(Probed::platform(), spent());
    (f, c)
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

/// The login the rotator's swap record shows live.
fn swapped_to(f: &Fx) -> Option<String> {
    read_swap(&f.root, now()).map(|r| r.live_login)
}

/// A step's spend limit on `who`, a minute ago, handed to the next cycle.
fn limited(f: &Fx, who: &str) {
    note_limit(&f.root, &n(who), now() - 60, None, LimitKind::Spend);
}

/// Whether no hand-off waits for a cycle.
fn none_pending(f: &Fx) -> bool {
    handoff::pending(&RotateState::new(&f.root)).is_empty()
}

#[test]
fn a_failed_credit_probe_with_an_accepted_call_moves_onto_tier_1() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(false);
    let _env = private_env(&f, &c);
    answers(&[(TIER1, CallAnswer::Accepted)]);
    let tier1 = live_login(&f, TIER1);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(called(), vec![TIER1.to_string()], "one call, on tier 1");
    assert_eq!(f.home_login(), tier1, "tier 1 is live");
    assert_eq!(swapped_to(&f).as_deref(), Some(TIER1));
}

#[test]
fn a_declined_call_on_tier_1_moves_onto_tier_2() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(false);
    let _env = private_env(&f, &c);
    answers(&[
        (TIER1, CallAnswer::Declined),
        (CREDITS, CallAnswer::Accepted),
    ]);
    let (tier1, tier2) = (live_login(&f, TIER1), live_login(&f, CREDITS));
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(called(), vec![TIER1.to_string(), CREDITS.to_string()]);
    assert_ne!(f.home_login(), tier1, "tier 1 is not entered");
    assert_eq!(f.home_login(), tier2, "tier 2 is live");
    assert_eq!(swapped_to(&f).as_deref(), Some(CREDITS));
}

#[test]
fn with_every_credit_call_declined_no_credit_login_is_entered() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for tier1 in [CallAnswer::Declined, CallAnswer::SpendLimit { reset: None }] {
        let (f, mut c) = start(false);
        let _env = private_env(&f, &c);
        answers(&[(TIER1, tier1), (CREDITS, CallAnswer::Declined)]);
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert_ne!(got, CycleOutcome::Swapped, "{:?}", f.logged());
        assert_eq!(called(), vec![TIER1.to_string(), CREDITS.to_string()]);
        assert_eq!(f.home_login(), Some(f.live), "work stays live");
        assert_eq!(swapped_to(&f), None, "no swap");
        assert!(none_pending(&f), "a declined call hands nothing on");
    }
}

/// Off the API key (`overflow-out`), a credit login whose probe failed is
/// not rejected by the freshness gate for having no reading: the entry call
/// decides, as it does for a move onto credits from a plan login.
#[test]
fn off_the_api_key_a_failed_credit_probe_with_an_accepted_call_is_entered() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(true);
    let _env = private_env(&f, &c);
    // Cycle 1: every credit call declined, so the cycle moves onto the key.
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(called(), vec![TIER1.to_string(), CREDITS.to_string()]);
    assert_eq!(swapped_to(&f).as_deref(), Some(KEY), "the API key is live");
    // Cycle 2, on the key, every credit probe still failed: tier 1 accepts.
    swapped_earlier(&f);
    answers(&[(TIER1, CallAnswer::Accepted)]);
    let tier1 = live_login(&f, TIER1);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(called(), vec![TIER1.to_string()], "one call, on tier 1");
    assert_eq!(f.home_login(), tier1, "tier 1 is live: {log:?}");
    assert_eq!(swapped_to(&f).as_deref(), Some(TIER1));
}

/// Off the API key, a failed credit login whose call is declined is not
/// entered, and with every credit call declined the key stays live.
#[test]
fn off_the_api_key_failed_credit_logins_with_declined_calls_keep_the_key() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(true);
    let _env = private_env(&f, &c);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(swapped_to(&f).as_deref(), Some(KEY), "the API key is live");
    let key_login = f.home_login();
    called();
    swapped_earlier(&f);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_ne!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(called(), vec![TIER1.to_string(), CREDITS.to_string()]);
    assert_eq!(f.home_login(), key_login, "the key stays live: {log:?}");
    assert_eq!(swapped_to(&f).as_deref(), Some(KEY));
}

#[test]
fn an_api_key_whose_probe_failed_is_not_moved_onto() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for credits_limited in [false, true] {
        let (f, mut c) = start(true);
        let _env = private_env(&f, &c);
        readings(Probed::failed(), spent());
        if credits_limited {
            limited(&f, TIER1);
            limited(&f, CREDITS);
        }
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        let log = f.logged();
        assert_ne!(got, CycleOutcome::Swapped, "{credits_limited}: {log:?}");
        assert_eq!(f.home_login(), Some(f.live), "work stays live: {log:?}");
        assert_eq!(swapped_to(&f), None, "{credits_limited}: no swap");
        assert!(none_pending(&f), "the cycle read its events: {log:?}");
    }
}

#[test]
fn a_plan_login_whose_probe_failed_still_holds_the_api_key() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(true);
    let _env = private_env(&f, &c);
    readings(Probed::platform(), Probed::failed());
    limited(&f, TIER1);
    limited(&f, CREDITS);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_ne!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), Some(f.live), "work stays live: {log:?}");
    assert_eq!(swapped_to(&f), None, "no swap onto the API key");
    let (unknown, key_held) = NAMED.lock().unwrap().clone();
    assert_eq!(unknown, vec![n(SPARE)], "spare is unknown");
    assert_eq!(key_held, vec![n(SPARE)], "spare holds the API key");
}

/// Issue #3778, item 2: the reason a credit login's probe failed reaches the
/// rotate log once per run of failures, and a plan login's does not.
#[test]
fn a_failed_credit_probe_writes_its_reason_to_the_log_once() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(false);
    let _env = private_env(&f, &c);
    answers(&[
        (TIER1, CallAnswer::Declined),
        (CREDITS, CallAnswer::Declined),
    ]);
    readings(Probed::platform(), Probed::failed());
    // What the cycle's reads note: the usage endpoint's answer with no plan
    // window for both credit logins, and the same for the plan login.
    let credits_on = Probe::direct_error(reason::CREDITS_ON);
    for who in [TIER1, CREDITS, SPARE] {
        c.probe_whys.note(&n(who), &credits_on);
    }
    let why = format!("direct read: {}", reason::CREDITS_ON);
    let lines = |who: &str| {
        let want = credit_why::line(&n(who), &why);
        f.logged().iter().filter(|l| **l == want).count()
    };
    for round in 1..=2 {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert_ne!(got, CycleOutcome::Swapped, "{:?}", f.logged());
        assert_eq!(lines(TIER1), 1, "round {round}: {:?}", f.logged());
        assert_eq!(lines(CREDITS), 1, "round {round}: {:?}", f.logged());
        assert_eq!(lines(SPARE), 0, "a plan login has no such line");
        called();
    }
    // A read that succeeds ends the run, so the next failure is written again.
    readings(Probed::platform(), Probed::failed());
    READINGS.lock().unwrap()[2].1 = spent();
    run_cycle(&mut c, Mode::Watch).unwrap();
    READINGS.lock().unwrap()[2].1 = Probed::failed();
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(lines(TIER1), 2, "{:?}", f.logged());
    assert_eq!(lines(CREDITS), 1, "{:?}", f.logged());
}

/// The production re-read notes its outcome, as this stand-in does: a
/// failed read of a credit login, for the reason the usage endpoint gives.
fn reread_fails(ctx: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    ctx.probe_whys
        .note(who, &Probe::direct_error(reason::CREDITS_ON));
    (Probed::failed(), None)
}

/// Issue #3778: the reason a re-read of a credit login failed reaches the
/// rotate log after the gate's lines, though the cycle line saw a reading.
#[test]
fn a_failed_reread_of_a_credit_login_writes_its_reason_to_the_log() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(false);
    let _env = private_env(&f, &c);
    answers(&[(TIER1, CallAnswer::Accepted)]);
    // Tier 1 has a carried reading with room, so the gate reads it again.
    let kept = Reading::Measured {
        session: 10.0,
        week: 10.0,
    };
    READINGS.lock().unwrap()[2].1 = Probed {
        carried: true,
        ..probed(kept, 10.0, 10.0)
    };
    c.reread = Some(reread_fails);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    let want = credit_why::line(&n(TIER1), &format!("direct read: {}", reason::CREDITS_ON));
    let at = |p: &dyn Fn(&String) -> bool| log.iter().position(p);
    let why = at(&|l| *l == want).unwrap_or_else(|| panic!("no reason line: {log:?}"));
    let cycle = at(&|l| l.starts_with("cycle ")).expect("a cycle line");
    assert!(cycle < why, "the reason follows the cycle line: {log:?}");
    assert_eq!(log.iter().filter(|l| **l == want).count(), 1, "{log:?}");
}
