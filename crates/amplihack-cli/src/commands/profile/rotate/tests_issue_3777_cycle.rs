//! Issue #3777: a rotator move between plan logins writes Claude Code's
//! "don't ask again" choice for that move in `~/.claude.json`. Issue #3884
//! turned it on by default, with the rotator's `approve_account_moves`
//! setting as the off switch, and writes both directions of every pair
//! among the plan logins recorded in the incoming login's organization. A
//! hand switch and a move onto an overflow login write no such choice.
//!
//! The real `run_cycle` runs on the #1804 fixture: a private HOME and
//! profile root under the test's temporary folder. `first` is a third plan
//! login, made live by a hand swap from `work`. Every login has an account
//! and an organization. The usage source is a stand-in (`Ctx.measure`) that
//! hands the test's readings to the real decision. No login is read, no
//! `claude` starts and no request is made.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading};
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::swap::{Source, swap};
use super::super::swap_finish::account_moves::{APPROVED_MOVES, SETTING_VAR};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{live_login, probed, swapped_earlier};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::test_support::{EnvGuard, env_lock};
use std::sync::Mutex;
use std::time::Duration;

pub(in crate::commands::profile::rotate) const FIRST: &str = "first";
pub(super) const ORG: &str = "org-1";

static LIVE: Mutex<Option<Probed>> = Mutex::new(None);
static OTHERS: Mutex<Vec<(ProfileName, Probed)>> = Mutex::new(Vec::new());
static DECIDED: Mutex<Option<Decision>> = Mutex::new(None);

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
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

/// The fixture's private environment, with [`SETTING_VAR`] unset. The
/// cycle reads its own settings, not this variable.
pub(in crate::commands::profile::rotate) fn private_env(f: &Fx, c: &Ctx) -> EnvGuard {
    let mut g = EnvGuard::set([
        ("HOME", c.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.root.to_str().unwrap()),
    ]);
    g.clear(SETTING_VAR);
    for var in ["AMPLIHACK_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    g
}

/// The account of profile `name`, with an organization, and its login
/// seeded from it.
fn stored(f: &Fx, name: &str) {
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": format!("u-{name}"),
        "organizationUuid": ORG,
        "emailAddress": format!("{name}@example.com")}});
    private(
        &f.root.join(name).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(name).join(CREDS));
}

fn key(from: &str, to: &str) -> String {
    format!("login:u-{from}:{ORG}>login:u-{to}:{ORG}")
}

/// The approved moves in the fixture's `~/.claude.json`.
pub(in crate::commands::profile::rotate) fn approved(c: &Ctx) -> Vec<String> {
    let raw = std::fs::read(c.home.join(".claude.json")).unwrap();
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    let mut keys: Vec<String> = v
        .get(APPROVED_MOVES)
        .and_then(serde_json::Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    keys.sort();
    keys
}

/// `first` live by a hand swap from `work`, with `overflow` as the marks.
pub(in crate::commands::profile::rotate) fn fleet(overflow: &str) -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(FIRST)).unwrap();
    stored(&f, FIRST);
    stored(&f, CREDITS);
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={overflow}\n"),
    );
    let c = f.ctx(|_| panic!("no login check"));
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(WORK)),
        &n(FIRST),
        now(),
    )
    .unwrap();
    (f, c)
}

pub(super) fn cycle(
    f: &Fx,
    c: &mut Ctx,
    live: Probed,
    others: Vec<(ProfileName, Probed)>,
) -> CycleOutcome {
    *DECIDED.lock().unwrap() = None;
    *LIVE.lock().unwrap() = Some(live);
    *OTHERS.lock().unwrap() = others;
    swapped_earlier(f);
    c.measure = Some(measure);
    c.reread = Some(reread);
    c.settings.session_at = 95;
    c.settings.margin = 3;
    c.settings.overflow_wait = 300;
    run_cycle(c, Mode::Watch).unwrap()
}

pub(super) fn at(session: f64, week: f64) -> Probed {
    probed(Reading::Measured { session, week }, session, week)
}

pub(super) fn full() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 10.0)
}

#[test]
fn a_hand_switch_holds_no_choice_and_a_rotator_move_between_plan_logins_does() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    assert_eq!(
        approved(&c),
        Vec::<String>::new(),
        "the hand switch holds none"
    );
    let target = live_login(&f, CREDITS);
    let others = vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))];
    let got = cycle(&f, &mut c, full(), others);
    assert!(
        matches!(DECIDED.lock().unwrap().clone(), Some(Decision::Swap { to, .. }) if to == n(CREDITS)),
        "the rotator moves onto the plan login {CREDITS}"
    );
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "{CREDITS} is live");
    assert_eq!(approved(&c), vec![key(FIRST, CREDITS), key(CREDITS, FIRST)]);
    assert!(
        swap_record(&f).rotator_plan_move,
        "the record says the rotator moved between plan logins"
    );
}

#[test]
fn with_the_off_switch_a_rotator_move_between_plan_logins_writes_and_logs_nothing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    c.settings.approve_account_moves = false;
    let target = live_login(&f, CREDITS);
    let others = vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    assert_eq!(f.home_login(), target, "the swap itself goes on");
    assert_eq!(approved(&c), Vec::<String>::new());
    assert!(
        swap_record(&f).rotator_plan_move,
        "the record does not depend on the setting"
    );
    assert!(
        !rotate_log(&f).contains(APPROVED_MOVES),
        "{}",
        rotate_log(&f)
    );
}

/// Issue #3916: a move onto an overflow login approves its pairs like any
/// other; it is still no plan move for the `move-resume` hook.
#[test]
fn a_rotator_move_onto_an_overflow_login_approves_its_pairs() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{CREDITS}:1,api-key"));
    let _env = private_env(&f, &c);
    let target = live_login(&f, CREDITS);
    let others = vec![(n(WORK), full()), (n(CREDITS), at(0.0, 10.0))];
    let got = cycle(&f, &mut c, full(), others);
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(
        f.home_login(),
        target,
        "the overflow login {CREDITS} is live"
    );
    assert_eq!(approved(&c), vec![key(FIRST, CREDITS), key(CREDITS, FIRST)]);
    assert!(
        !swap_record(&f).rotator_plan_move,
        "a move onto an overflow login is not a plan move"
    );
}

/// The swap record the cycle wrote, for the `move-resume` hook.
pub(super) fn swap_record(f: &Fx) -> amplihack_utils::rotator_status::swap_record::SwapRecord {
    let raw = std::fs::read(f.rs.dir.join("swap.json")).expect("the cycle wrote a swap record");
    serde_json::from_slice(&raw).unwrap()
}

/// The rotate log of the fixture, as one string.
fn rotate_log(f: &Fx) -> String {
    std::fs::read_to_string(&f.rs.log).unwrap_or_default()
}

/// Records `name` as holding `u-<name>` in [`ORG`], as `profile login` does.
fn recorded(f: &Fx, name: &str) {
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::rotate::identify::Account;
    let block = serde_json::json!({"accountUuid": format!("u-{name}"),
        "organizationUuid": ORG, "emailAddress": format!("{name}@example.com")});
    let account = Account::from_block(&block).unwrap();
    let state = State::new(&f.root).unwrap();
    crate::commands::profile::expected::record(&state, &n(name), &account).unwrap();
}

#[test]
fn a_held_move_is_logged_as_counts_and_a_hand_switch_logs_none() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    assert!(
        !rotate_log(&f).contains(APPROVED_MOVES),
        "the hand switch logs no approval"
    );
    let others = vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    assert_eq!(count_lines(&f), vec![vec![2, 0]]);
    let log = rotate_log(&f);
    assert!(!log.contains("login:u-"), "no account id is logged: {log}");
}

/// The numbers on each rotate log line that names [`APPROVED_MOVES`],
/// after the line's time.
pub(super) fn count_lines(f: &Fx) -> Vec<Vec<usize>> {
    f.logged()
        .iter()
        .filter(|l| l.contains(APPROVED_MOVES))
        .map(|l| {
            l.split(|c: char| !c.is_ascii_digit())
                .filter(|s| !s.is_empty())
                .map(|s| s.parse().unwrap())
                .collect()
        })
        .collect()
}

#[test]
fn every_pair_among_recorded_plan_logins_is_added_and_no_other_pair_is_touched() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    recorded(&f, WORK);
    recorded(&f, FIRST);
    recorded(&f, CREDITS);
    // A session started on `work` that a person moved to `first` by hand,
    // and one started on a login that no profile records.
    let stranger = format!("login:u-stranger:{ORG}>login:u-{FIRST}:{ORG}");
    let path = c.home.join(".claude.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v[APPROVED_MOVES] = serde_json::json!({key(WORK, FIRST): true, stranger.clone(): true});
    private(&path, &v.to_string());
    let others = vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    let got = approved(&c);
    for (from, to) in [
        (WORK, FIRST),
        (FIRST, WORK),
        (WORK, CREDITS),
        (CREDITS, WORK),
        (FIRST, CREDITS),
        (CREDITS, FIRST),
    ] {
        assert!(got.contains(&key(from, to)), "{from}>{to}: {got:?}");
    }
    assert!(got.contains(&stranger), "an existing pair is kept: {got:?}");
    assert_eq!(got.len(), 7, "{got:?}");
    assert!(
        !got.iter().any(
            |k| k.starts_with("login:u-stranger") && k.ends_with(&format!("u-{CREDITS}:{ORG}"))
        ),
        "a login that no plan profile records gets no new pair: {got:?}"
    );
    assert_eq!(count_lines(&f), vec![vec![5, 1]], "{}", rotate_log(&f));
}
