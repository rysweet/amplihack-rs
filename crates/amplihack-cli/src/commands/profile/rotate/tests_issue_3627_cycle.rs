//! Issue #3627: the rotator enters a credit login only after a call on it is
//! accepted, a spend-limit answer keeps a credit login out until a later
//! call on it is accepted, and a step's limit block is written for the login
//! the attempt started on, unless the host login moved while it ran (#3783).
//!
//! The real `run_cycle` runs on the #3504 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, with the stand-in credit
//! logins `first-credits` (tier 1) and `team-credits` (tier 2), and
//! `first-credits` made live by the real swap. `HOME` points at the
//! fixture's home, and `AMPLIHACK_HOME`, `CODEX_HOME` and every credential
//! variable are removed. The usage source is a stand-in (`Ctx.measure`) that
//! hands the test's readings to the real decision, and the accepted-call
//! check is a stub (`Ctx.call_check`) that counts its calls: no login is
//! read, no `claude` starts and no request is made. One test runs the real
//! measure step instead (`measure_and_decide`), reading usage directly,
//! which never starts `claude`, with the test guard refusing every request.
//!
//! Some tests add a third credit login, `more-credits` (tier 3), so that a
//! declined call on tier 2 sends the decision on to another credit login.
//! The check under the lock (`credit_entry::hold`) is called directly on a
//! decision the real `decide_with` made, because the revalidation that
//! reaches it needs the state to change while the cycle measures.
//!
//! The last tests read, after real cycles, what ends a step's spend-limit
//! wait on a credit login (`limit_wait::credit_block`): a block past its
//! end, a step with no rotator running, and a block handed to a busy
//! rotator.
//!
//! The tests assert on the outcome, the live login, the blocks `profile
//! overflow list` reads, the swap record, the stub's calls, the login and
//! cause kept for a call for a standing block that got no answer, and how a
//! step's wait reads the block. One test reads the rotate log, for the line
//! the module itself makes for a call that got no answer; none checks the
//! wording of a line.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::Decision;
use super::super::decide::Probed;
use super::super::decide::Reading;
use super::super::decide::target_seen::Extra;
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::spend_blocks::{call_check, credit_entry};
use super::super::step_block::{handoff, note_limit_block, note_unattributed};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{TIER1, listed, live_login, probed, tier1_live};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::limit_wait::Waiter;
use crate::commands::profile::limit_wait::claude_args::ClaudeArgs;
use crate::commands::profile::limit_wait::credit_block::CreditBlock;
use crate::commands::profile::limit_wait::fingerprint::Watch;
use crate::commands::profile::limit_wait::settings::WaitSettings;
use crate::commands::profile::limit_wait::wait::BlockEnd;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, CallFault, ENV_CREDENTIAL_VARS};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::rotator_status::swap_record::{
    SWAP_FILE, SwapReading, SwapRecord, read_swap, rotate_dir,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::sync::Mutex;

/// What the stub check answers, and the logins other than tier 1 it was
/// asked about. Tier 1 stands for a login that met its spend limit: its
/// calls are declined and not counted. `more-credits` answers
/// `MORE_ANSWER` when that is set, and `ANSWER` otherwise.
static ANSWER: Mutex<CallAnswer> = Mutex::new(CallAnswer::Declined);
static MORE_ANSWER: Mutex<Option<CallAnswer>> = Mutex::new(None);
static CHECKED: Mutex<Vec<ProfileName>> = Mutex::new(Vec::new());

fn stub(_: &Ctx, who: &ProfileName, _live: bool, _: std::time::Duration) -> CallAnswer {
    if who.as_str() == TIER1 {
        return CallAnswer::Declined;
    }
    CHECKED.lock().unwrap().push(who.clone());
    if who.as_str() == MORE
        && let Some(a) = *MORE_ANSWER.lock().unwrap()
    {
        return a;
    }
    *ANSWER.lock().unwrap()
}

fn answer(a: CallAnswer) {
    *ANSWER.lock().unwrap() = a;
}

fn checked() -> Vec<ProfileName> {
    std::mem::take(&mut *CHECKED.lock().unwrap())
}

/// A login with `session` percent used and the week at 40%.
fn below(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 40.0,
    };
    probed(reading, session, 40.0)
}

/// A login at 100% of both windows.
fn out() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 100.0)
}

/// Tier 1 at 100% of its session window, with no spend limit seen.
fn full() -> Probed {
    let reading = Reading::Measured {
        session: 100.0,
        week: 95.0,
    };
    probed(reading, 100.0, 95.0)
}

/// The real decision with tier 1 read as `tier1`, tier 2 as `tier2` and
/// every other login out of room, whichever login is live, and with the
/// cycle's accepted calls as `measure_and_decide` gathers them.
fn decide_on(
    ctx: &Ctx,
    snap: &Snap,
    tier1: Probed,
    tier2: Probed,
) -> Result<Measurement, ProfileError> {
    decide_all(ctx, snap, tier1, tier2, out())
}

/// [`decide_on`], with tier 3 (`more-credits`) read as `tier3`.
fn decide_all(
    ctx: &Ctx,
    snap: &Snap,
    tier1: Probed,
    tier2: Probed,
    tier3: Probed,
) -> Result<Measurement, ProfileError> {
    let pick = |who: &ProfileName| {
        if who.as_str() == TIER1 {
            tier1.clone()
        } else if who.as_str() == CREDITS {
            tier2.clone()
        } else if who.as_str() == MORE {
            tier3.clone()
        } else {
            out()
        }
    };
    let live = live_name(&snap.live).map_or_else(out, pick);
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), pick(c)))
        .collect();
    let extra = Extra {
        accepted: call_check::for_cycle(ctx, snap).accepted,
        ..Extra::default()
    };
    decide_with(ctx, snap, live, others, now(), &extra)
}

/// Tier 1 full, tier 2 with room. A full session window alone is not a limit
/// on a credit login; with tier 1 blocked ([`tier1_spent`]) the cycle reaches
/// the swap point and moves to tier 2.
fn tier1_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, full(), below(10.0))
}

/// Tier 1 below its session limit: the cycle stays.
fn tier1_below(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, below(40.0), below(10.0))
}

/// A step on live tier 1 met its spend limit a minute ago: the swap point.
fn tier1_spent(f: &Fx) {
    note_limit_block(&f.root, &n(TIER1), now() - 60, None, LimitKind::Spend);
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

/// The fixture with both credit logins marked, tier 1 live, and the stub
/// check installed with `a` as its answer.
fn start(a: CallAnswer) -> (Fx, Ctx) {
    start_with(&format!("{TIER1}:1,{CREDITS}:2"), a)
}

/// [`start`], with `overflow` as the `overflow=` order.
fn start_with(overflow: &str, a: CallAnswer) -> (Fx, Ctx) {
    let (f, mut c) = tier1_live(overflow);
    c.call_check = Some(stub);
    answer(a);
    *MORE_ANSWER.lock().unwrap() = None;
    checked();
    (f, c)
}

fn cycle(c: &mut Ctx, measure: MeasureFn, mode: Mode) -> CycleOutcome {
    c.measure = Some(measure);
    c.settings.overflow_wait = 300;
    run_cycle(c, mode).unwrap()
}

/// Whether tier 2, whose login file was `tier2` before the cycles, is the
/// login in `~/.claude`.
fn tier2_live(f: &Fx, tier2: Option<u64>) -> bool {
    f.home_login() == tier2
}

/// Dates the block on `who` two minutes back, as if the cycles after it ran
/// minutes later.
fn written_earlier(f: &Fx, who: &str) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    let b = l.overflow_blocked.get_mut(who).expect("a block");
    b.at -= 120;
    f.rs.save_ledger(&l).unwrap();
}

/// The login the rotator's swap record shows live.
fn swapped_to(f: &Fx) -> Option<String> {
    read_swap(&f.root, now()).map(|r| r.live_login)
}

#[test]
fn a_credit_login_whose_entry_call_is_declined_is_not_entered() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let tier2 = live_login(&f, CREDITS);
    cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(checked(), vec![n(CREDITS)], "one call, on tier 2");
    assert!(!tier2_live(&f, tier2), "tier 2 is not entered");
    assert_ne!(swapped_to(&f).as_deref(), Some(CREDITS));
    assert_eq!(listed(&f, CREDITS), None, "a declined call writes no block");
}

#[test]
fn a_credit_login_whose_entry_call_is_accepted_is_entered() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let tier2 = live_login(&f, CREDITS);
    let got = cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(checked(), vec![n(CREDITS)], "one call, on tier 2");
    assert!(tier2_live(&f, tier2), "tier 2 is live");
    assert_eq!(swapped_to(&f).as_deref(), Some(CREDITS));
}

#[test]
fn a_spend_limit_answer_keeps_a_credit_login_out_until_a_call_on_it_is_accepted() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::SpendLimit { reset: None });
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let tier2 = live_login(&f, CREDITS);
    cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(checked(), vec![n(CREDITS)]);
    assert!(listed(&f, CREDITS).is_some(), "the spend limit is blocked");
    assert!(!tier2_live(&f, tier2));
    // The cycles below run minutes later; the test runs them in one second.
    written_earlier(&f, CREDITS);
    // Later cycles read tier 2 with room, and its calls are declined.
    answer(CallAnswer::Declined);
    for _ in 0..2 {
        cycle(&mut c, tier1_full, Mode::Watch);
        assert_eq!(checked(), vec![n(CREDITS)], "one call for the block");
        assert!(listed(&f, CREDITS).is_some(), "the block stands");
        assert!(!tier2_live(&f, tier2), "tier 2 is not entered");
    }
    // A call on it is accepted: the block ends and the cycle enters it,
    // with no second call.
    answer(CallAnswer::Accepted);
    let got = cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(checked(), vec![n(CREDITS)], "one call in the cycle");
    assert_eq!(listed(&f, CREDITS), None, "the block ended");
    assert_eq!(got, CycleOutcome::Swapped);
    assert!(tier2_live(&f, tier2));
    assert_eq!(swapped_to(&f).as_deref(), Some(CREDITS));
}

#[test]
fn a_step_spend_limit_on_a_credit_login_that_is_not_live_blocks_it() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let tier2 = live_login(&f, CREDITS);
    c.call_check = None;
    note_limit_block(&f.root, &n(CREDITS), now() - 60, None, LimitKind::Spend);
    let until = listed(&f, CREDITS);
    assert!(until.is_some(), "written although tier 2 is not live");
    // Tier 2's probe shows room in both windows; that does not end it.
    cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(listed(&f, CREDITS), until, "the block stands");
    assert!(!tier2_live(&f, tier2));
}

#[test]
fn a_cycle_below_the_swap_point_or_a_dry_run_makes_no_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    let tier1 = f.home_login();
    let got = cycle(&mut c, tier1_below, Mode::Watch);
    assert_eq!(got, CycleOutcome::Stayed);
    assert!(checked().is_empty(), "no call below the swap point");
    tier1_spent(&f);
    cycle(&mut c, tier1_full, Mode::DryRun);
    assert!(checked().is_empty(), "no call in a dry run");
    assert_eq!(f.home_login(), tier1, "nothing moved");
}

// --- A credit login's reading neither blocks it nor leaves it out ---------------------

/// Tier 1 full, tier 2 at 100% of both windows.
fn tier2_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, full(), out())
}

/// Tier 1 full, tier 2's usage page matched a spend-limit phrase: the probe
/// reports `spend_limit`, which reads as failed with the windows it saw.
fn tier2_spend_page(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let page = Probed {
        reading: Reading::Failed,
        spend_limit: true,
        ..out()
    };
    decide_on(ctx, snap, full(), page)
}

/// The two readings of tier 2 that are not a limit on a credit login.
const TIER2_READINGS: [MeasureFn; 2] = [tier2_full, tier2_spend_page];

#[test]
fn a_live_credit_login_at_a_full_session_window_is_not_blocked_and_moves_to_tier_2() {
    // Issue #3728: a live credit login at its session limit is judged as a
    // plan login is and left for the next credit login with room.
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    let tier2 = live_login(&f, CREDITS);
    let got = cycle(&mut c, tier1_full, Mode::Watch);
    assert_eq!(got, CycleOutcome::Swapped);
    assert_eq!(
        listed(&f, TIER1),
        None,
        "a full session blocks no credit login"
    );
    assert_eq!(checked(), vec![n(CREDITS)], "one call, on tier 2");
    assert_eq!(f.home_login(), tier2, "tier 2 is live");
}

#[test]
fn a_credit_login_read_as_full_or_spent_is_entered_when_its_call_is_accepted() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for measure in TIER2_READINGS {
        let (f, mut c) = start(CallAnswer::Accepted);
        let _env = private_env(&f, &c);
        tier1_spent(&f);
        let tier2 = live_login(&f, CREDITS);
        let got = cycle(&mut c, measure, Mode::Watch);
        assert_eq!(got, CycleOutcome::Swapped);
        assert_eq!(checked(), vec![n(CREDITS)], "one call, on tier 2");
        assert!(tier2_live(&f, tier2), "tier 2 is live");
        assert_eq!(swapped_to(&f).as_deref(), Some(CREDITS));
        assert_eq!(
            listed(&f, CREDITS),
            None,
            "a reading blocks no credit login"
        );
    }
}

#[test]
fn a_credit_login_read_as_full_or_spent_is_kept_out_when_its_call_is_not_accepted() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for measure in TIER2_READINGS {
        let (f, mut c) = start(CallAnswer::Declined);
        let _env = private_env(&f, &c);
        tier1_spent(&f);
        let tier2 = live_login(&f, CREDITS);
        cycle(&mut c, measure, Mode::Watch);
        assert_eq!(checked(), vec![n(CREDITS)], "one call, on tier 2");
        assert!(!tier2_live(&f, tier2), "tier 2 is not entered");
        assert_eq!(listed(&f, CREDITS), None, "the reading writes no block");
        // A spend-limit answer to the call blocks it.
        answer(CallAnswer::SpendLimit { reset: None });
        cycle(&mut c, measure, Mode::Watch);
        assert_eq!(checked(), vec![n(CREDITS)]);
        assert!(listed(&f, CREDITS).is_some(), "the declined call blocks it");
        assert!(!tier2_live(&f, tier2));
    }
}

// --- Which login a step's block is written for ---------------------------------------

fn record(from: &str, to: &str, at: i64) -> SwapRecord {
    SwapRecord {
        from_org: None,
        to_org: None,
        affinity: None,
        seq: 1,
        live_login: to.into(),
        from_login: from.into(),
        swapped_at: at,
        reading: SwapReading {
            session: 10,
            week: 10,
            measured_at: at - 30,
        },
        overflow: None,
        no_room_models: Vec::new(),
        rotator_plan_move: false,
        rotator_credit_move: false,
    }
}

/// Writes the rotator's swap record under `root`, private, as it does.
fn write_record(root: &std::path::Path, rec: &SwapRecord) {
    let dir = rotate_dir(root);
    fs::create_dir_all(&dir).unwrap();
    for d in [root.join(".auto-switch.d"), dir.clone()] {
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let file = dir.join(SWAP_FILE);
    fs::write(&file, serde_json::to_vec(rec).unwrap()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
}

/// A `$HOME/.claude` step's waiter on the profile root of `f`, with `home`
/// as its HOME.
fn home_waiter(f: &Fx, home: &std::path::Path) -> Waiter {
    let watch = Watch::new(Some(&f.store), None, None, Some(home));
    Waiter::new(
        Some(WaitSettings { enabled: true }),
        watch,
        ClaudeArgs {
            print: true,
            prompt: true,
        },
        Box::new(|| false),
    )
}

#[test]
fn an_attempt_that_ends_after_a_swap_blocks_no_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.last_cycle = None;
    f.rs.save_ledger(&l).unwrap();
    let t = now();
    write_record(&f.root, &record(WORK, TIER1, t - 600));
    let mut w = home_waiter(&f, &c.home);
    w.note_attempt_login(None);
    // The rotator swaps to `work` while the attempt runs; the attempt then
    // meets a limit.
    write_record(&f.root, &record(TIER1, WORK, now()));
    // Issue #3783: the session took the login swapped in, so the limit
    // cannot be booked to the starting login.
    let login = w.refused_profile(None);
    assert_eq!(login, Some(Err(n(TIER1))), "the login cannot be told");
    // Book the answer as `auto_switch::rerun` does, so a regression to an
    // `Ok` answer writes a block and fails the checks below.
    match login.expect("the start login is named") {
        Ok(login) => note_limit_block(&f.root, &login, t, Some(t + 3600), LimitKind::Session),
        Err(began) => note_unattributed(&f.root, &began, t, LimitKind::Session),
    }
    assert_eq!(listed(&f, TIER1), None, "the starting login is not blocked");
    assert_eq!(listed(&f, WORK), None, "nor is the login swapped in");
}

#[test]
fn an_attempt_whose_starting_login_cannot_be_told_blocks_nothing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.last_cycle = None;
    l.live = None;
    f.rs.save_ledger(&l).unwrap();
    // Neither the ledger nor a swap record shows the live login.
    let _ = fs::remove_file(rotate_dir(&f.root).join(SWAP_FILE));
    let mut w = home_waiter(&f, &c.home);
    w.note_attempt_login(None);
    write_record(&f.root, &record(TIER1, WORK, now() - 1));
    assert_eq!(w.refused_profile(None), None, "no login to block");
}

// --- Two credit candidates, and the check under the lock -------------------------------

/// A third credit login, marked at tier 3 by [`start_three`].
const MORE: &str = "more-credits";

/// Tier 1 full, tiers 2 and 3 with room.
fn two_with_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_all(ctx, snap, full(), below(10.0), below(20.0))
}

/// The fixture with `more-credits`, an OAuth login of its own, marked as a
/// third credit login after tier 2. `work` stays the plan login, at 100%.
fn start_three(a: CallAnswer) -> (Fx, Ctx) {
    let (f, c) = start_with(&format!("{TIER1}:1,{CREDITS}:2,{MORE}:3"), a);
    f.store.add(&n(MORE)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-more", "emailAddress": "more@example.com"}});
    private(
        &f.root.join(MORE).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(MORE).join(CREDS));
    (f, c)
}

#[test]
fn a_declined_credit_login_sends_the_decision_to_the_next_credit_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_three(CallAnswer::Declined);
    *MORE_ANSWER.lock().unwrap() = Some(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let (tier2, tier3) = (live_login(&f, CREDITS), live_login(&f, MORE));
    let got = cycle(&mut c, two_with_room, Mode::Watch);
    assert_eq!(
        checked(),
        vec![n(CREDITS), n(MORE)],
        "tier 2, declined, then tier 3, each once"
    );
    assert_eq!(got, CycleOutcome::Swapped);
    assert!(!tier2_live(&f, tier2), "tier 2 is not entered");
    assert_eq!(f.home_login(), tier3, "tier 3 is live");
    assert_eq!(swapped_to(&f).as_deref(), Some(MORE));
}

#[test]
fn each_credit_login_is_called_at_most_once_in_a_cycle() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for a in [
        CallAnswer::Declined,
        CallAnswer::SpendLimit { reset: None },
        CallAnswer::Unanswered(CallFault::Deadline),
    ] {
        let (f, mut c) = start_three(a);
        let _env = private_env(&f, &c);
        tier1_spent(&f);
        let tier1 = f.home_login();
        let got = cycle(&mut c, two_with_room, Mode::Watch);
        assert_eq!(
            checked(),
            vec![n(CREDITS), n(MORE)],
            "{a:?}: one call on each, and the cycle ends"
        );
        assert_ne!(got, CycleOutcome::Swapped, "{a:?}");
        assert_eq!(f.home_login(), tier1, "{a:?}: nothing moved");
    }
}

/// Issue #3627: which logins are credit logins is read from the snapshot
/// the decision used. A settings file that reads as corrupt after the
/// snapshot was taken does not let a move onto a credit login skip its call.
fn settings_torn_then_tier1_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let file = ctx.store.root().join(".auto-switch");
    fs::write(&file, "this is not a setting\n").unwrap();
    tier1_full(ctx, snap)
}

#[test]
fn settings_that_turn_unreadable_during_the_cycle_do_not_skip_the_call() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let tier2 = live_login(&f, CREDITS);
    cycle(&mut c, settings_torn_then_tier1_full, Mode::Watch);
    assert_eq!(checked(), vec![n(CREDITS)], "the call is still made");
    assert!(!tier2_live(&f, tier2), "tier 2 is not entered");
}

/// The decision a cycle reaches with tier 1 spent: a move to tier 2.
fn move_to_tier2(f: &Fx, c: &Ctx) -> (Snap, Measurement) {
    let state = crate::commands::profile::auto_switch::kit::State::new(&f.root).unwrap();
    let snap = super::super::observe::snapshot(c, &state).unwrap();
    let m = tier1_full(c, &snap).unwrap();
    assert!(
        matches!(&m.decision, Decision::Swap { to, .. } if to.as_str() == CREDITS),
        "{:?}",
        m.decision
    );
    (snap, m)
}

#[test]
fn a_move_reached_under_the_lock_onto_an_unchecked_credit_login_stays() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let (snap, m) = move_to_tier2(&f, &c);
    let held = credit_entry::hold(&c, &snap, Box::new(m));
    assert_eq!(
        held.decision,
        Decision::Stay,
        "no call is made under the lock"
    );
    assert!(held.tag.is_none());
    assert!(checked().is_empty(), "and none was made");
}

#[test]
fn a_move_under_the_lock_onto_an_accepted_credit_login_goes_ahead() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let (snap, mut m) = move_to_tier2(&f, &c);
    m.seen.extra.accepted.insert(n(CREDITS), now());
    let before = m.decision.clone();
    let held = credit_entry::hold(&c, &snap, Box::new(m));
    assert_eq!(held.decision, before, "its call was accepted this cycle");
}

#[test]
fn hold_changes_nothing_for_a_dry_run_or_without_a_check() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Accepted);
    let _env = private_env(&f, &c);
    tier1_spent(&f);
    let (snap, m) = move_to_tier2(&f, &c);
    let before = m.decision.clone();
    c.read_only = true;
    let m = credit_entry::hold(&c, &snap, Box::new(m));
    assert_eq!(m.decision, before, "a dry run");
    c.read_only = false;
    c.call_check = None;
    let m = credit_entry::hold(&c, &snap, m);
    assert_eq!(m.decision, before, "no check installed");
}

// --- A call made for a standing block that gets no answer -----------------------------

#[test]
fn a_call_for_a_standing_block_that_gets_no_answer_is_kept_with_its_cause() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let faults = [
        CallFault::NoClaude,
        CallFault::ProfileRefused,
        CallFault::StartFailed,
        CallFault::Deadline,
    ];
    let unanswered = faults.map(|f| (CallAnswer::Unanswered(f), vec![(n(CREDITS), f)]));
    let answered =
        [CallAnswer::Declined, CallAnswer::SpendLimit { reset: None }].map(|a| (a, vec![]));
    for (a, want) in unanswered.into_iter().chain(answered) {
        let (f, c) = start(a);
        let _env = private_env(&f, &c);
        note_limit_block(&f.root, &n(CREDITS), now() - 60, None, LimitKind::Spend);
        let state = crate::commands::profile::auto_switch::kit::State::new(&f.root).unwrap();
        let snap = super::super::observe::snapshot(&c, &state).unwrap();
        let calls = call_check::for_cycle(&c, &snap);
        assert_eq!(checked(), vec![n(CREDITS)], "{a:?}: one call for the block");
        assert!(calls.accepted.is_empty(), "{a:?}: no call was accepted");
        assert_eq!(calls.unanswered, want, "{a:?}: the login and the cause");
        assert!(listed(&f, CREDITS).is_some(), "{a:?}: the block stands");
    }
}

// --- What ends a credit login's spend-limit wait, read after real cycles ---------------

const DAY: i64 = 86_400;

/// The wait of a step under the inherited credit profile `team-credits`
/// (tier 2), on the profile root of `f`, with `home` as its HOME.
fn credit_waiter(f: &Fx, home: &std::path::Path) -> Waiter {
    let watch = Watch::new(Some(&f.store), Some(&n(CREDITS)), None, Some(home));
    Waiter::new(
        Some(WaitSettings { enabled: true }),
        watch,
        ClaudeArgs {
            print: true,
            prompt: true,
        },
        Box::new(|| false),
    )
}

/// Holds `.rotator/lock` under the profile root, as a running rotator does
/// (`rotate::daemon::running`). A cycle refuses to run while the test holds
/// it, so it is dropped before any cycle.
fn rotator_running(f: &Fx) -> fs::File {
    use std::os::fd::AsRawFd;
    let lock = f.root.join(".rotator").join("lock");
    private(&lock, "");
    let holder = fs::File::open(&lock).unwrap();
    // SAFETY: `holder` is an open descriptor for the life of this call.
    let got = unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(got, 0, "the test holds the rotator's lock");
    holder
}

/// The auto-switch settings file with rotation on or off, and the order
/// [`start`] marks.
fn rotation(f: &Fx, on: bool) {
    let word = if on { "on" } else { "off" };
    let body = format!("enabled={word}\noverflow={TIER1}:1,{CREDITS}:2\n");
    private(&f.root.join(".auto-switch"), &body);
}

/// The wait for the block on tier 2, as a step's wait reads it.
fn tier2_wait(f: &Fx) -> CreditBlock {
    CreditBlock::new(f.root.clone(), n(CREDITS))
}

#[test]
fn a_block_past_its_end_with_no_call_accepted_ends_the_wait_at_the_cycle() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    let until = now() + 2;
    note_limit_block(
        &f.root,
        &n(CREDITS),
        now() - 60,
        Some(until),
        LimitKind::Spend,
    );
    assert_eq!(listed(&f, CREDITS), Some(until), "the step's block");
    let mut wait = tier2_wait(&f);
    assert_eq!(wait.ended(), None, "the wait's baseline");
    // The block reaches its own end with no call on the login accepted.
    while now() < until {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    cycle(&mut c, tier1_below, Mode::Watch);
    assert!(checked().is_empty(), "no call for a block that has ended");
    assert_eq!(listed(&f, CREDITS), None, "it no longer stands");
    assert_eq!(wait.ended(), Some(BlockEnd::Ended), "the wait ends");
}

#[test]
fn with_no_rotator_running_an_inherited_credit_step_takes_the_plan_login_wait() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = start(CallAnswer::Declined);
    let _env = private_env(&f, &c);
    rotation(&f, true);
    note_limit_block(&f.root, &n(CREDITS), now() - 60, None, LimitKind::Spend);
    assert!(listed(&f, CREDITS).is_some(), "the step's block stands");
    let w = credit_waiter(&f, &c.home);
    assert!(!w.credit_wait_can_end(), "no rotator would lift it");
    let held = rotator_running(&f);
    assert!(w.credit_wait_can_end(), "a running rotator would");
    drop(held);
    assert!(!w.credit_wait_can_end(), "the rotator stopped");
}

#[test]
fn a_block_handed_to_a_busy_rotator_ends_the_wait_when_a_call_lifts_it() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    // The rotator applies the hand-off in the cycle that lifts it, or in an
    // earlier one whose call is declined.
    for declined_first in [false, true] {
        let (f, mut c) = start(CallAnswer::Declined);
        let _env = private_env(&f, &c);
        rotation(&f, true);
        let held = rotator_running(&f);
        assert!(credit_waiter(&f, &c.home).credit_wait_can_end());
        // The rotator holds the lock past the step's wait for it, so the
        // step hands its block on.
        let at = now() - 60;
        assert!(handoff::hand_on(
            &f.rs,
            &n(CREDITS),
            at,
            at + DAY,
            LimitKind::Spend
        ));
        assert_eq!(listed(&f, CREDITS), None, "not yet in the ledger");
        let mut wait = tier2_wait(&f);
        assert_eq!(wait.ended(), None, "the wait's baseline: the hand-off");
        drop(held);
        rotation(&f, false);
        if declined_first {
            cycle(&mut c, tier1_below, Mode::Watch);
            assert_eq!(checked(), vec![n(CREDITS)], "one call for the block");
            assert!(listed(&f, CREDITS).is_some(), "applied, and it stands");
            assert_eq!(wait.ended(), None, "the wait goes on");
        }
        answer(CallAnswer::Accepted);
        cycle(&mut c, tier1_below, Mode::Watch);
        assert_eq!(checked(), vec![n(CREDITS)], "one call for the block");
        assert_eq!(listed(&f, CREDITS), None, "the accepted call lifted it");
        let got = wait.ended();
        assert_eq!(
            got,
            Some(BlockEnd::Lifted),
            "declined first: {declined_first}"
        );
    }
}

#[test]
fn a_real_cycle_logs_a_lift_call_that_got_no_answer() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let faults = [
        CallFault::NoClaude,
        CallFault::ProfileRefused,
        CallFault::StartFailed,
        CallFault::Deadline,
    ];
    let unanswered = faults.map(|f| (CallAnswer::Unanswered(f), Some(f)));
    let answered =
        [CallAnswer::Declined, CallAnswer::SpendLimit { reset: None }].map(|a| (a, None));
    for (a, want) in unanswered.into_iter().chain(answered) {
        let (f, mut c) = start(a);
        let mut env = private_env(&f, &c);
        // The real measure step reads usage directly, which never starts
        // `claude`, and the test guard refuses every request it would make.
        env.assign("AMPLIHACK_PROFILE_USAGE_PROBE", "direct");
        env.assign("AMPLIHACK_TEST_HOME_GUARD", "1");
        env.clear("AMPLIHACK_PROFILE_USAGE_API_BASE");
        env.clear("AMPLIHACK_PROFILE_USAGE_TOKEN_URL");
        note_limit_block(&f.root, &n(CREDITS), now() - 60, None, LimitKind::Spend);
        c.measure = None;
        c.settings.overflow_wait = 300;
        run_cycle(&mut c, Mode::Watch).unwrap();
        assert_eq!(checked(), vec![n(CREDITS)], "{a:?}: one call for the block");
        let logged = f.logged();
        for fault in faults {
            let line = call_check::not_lifted(&n(CREDITS), fault);
            let times = logged.iter().filter(|l| **l == line).count();
            let expected = usize::from(want == Some(fault));
            assert_eq!(times, expected, "{a:?}: the line for {fault:?}");
        }
        assert!(listed(&f, CREDITS).is_some(), "{a:?}: the block stands");
    }
}
