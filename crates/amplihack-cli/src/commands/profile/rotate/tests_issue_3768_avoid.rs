//! Issue #3768: while a step waits on a model, the rotator does not move
//! onto a credit login whose record names that model when another usable
//! credit login has no such record.
//!
//! The real `run_cycle` runs on the #3504 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, with the credit logins
//! `first-credits` (tier 1, live), `team-credits` (tier 2) and
//! `more-credits` (tier 3). A step's spend limit on tier 1, handed to the
//! cycle as an event, is the swap point. The usage source is a stand-in
//! (`Ctx.measure`) that hands fixed readings and this cycle's events to the
//! real decision, and the entry-call check is a stub that accepts every
//! login but tier 1 and keeps the logins it was asked about.
//! `--overflow-ignores-model-week` names Fable, so the per-model rule
//! of #3689 does not already pass over a login with a Fable record. A step
//! waiting on Fable is stood in for by a marker this test process holds
//! (`model_wait::hold`), as a waiting step does. The tests assert on the
//! login made live and the stub's calls.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Probed, Reading};
use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::settings::ModelSet;
use super::super::spend_blocks::model_wait;
use super::super::step_block::note_limit;
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{TIER1, live_login, probed, tier1_live};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, CallFault, ENV_CREDENTIAL_VARS};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::limit_model::LimitModel;
use std::sync::Mutex;
use std::time::Duration;

const MORE: &str = "more-credits";
const DAY: i64 = 86_400;

static CHECKED: Mutex<Vec<ProfileName>> = Mutex::new(Vec::new());

fn stub(_: &Ctx, who: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    if who.as_str() == TIER1 {
        return CallAnswer::Declined;
    }
    CHECKED.lock().unwrap().push(who.clone());
    CallAnswer::Accepted
}

/// As [`stub`], with tier 3 answering `MORE_ANSWER`, and every call kept.
static MORE_ANSWER: Mutex<CallAnswer> = Mutex::new(CallAnswer::Declined);

fn stub_more(_: &Ctx, who: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    if who.as_str() == TIER1 {
        return CallAnswer::Declined;
    }
    CHECKED.lock().unwrap().push(who.clone());
    if who.as_str() == MORE {
        return *MORE_ANSWER.lock().unwrap();
    }
    CallAnswer::Accepted
}

fn checked() -> Vec<ProfileName> {
    std::mem::take(&mut *CHECKED.lock().unwrap())
}

fn reading(session: f64, week: f64) -> Probed {
    probed(Reading::Measured { session, week }, session, week)
}

/// Tier 1 full, tiers 2 and 3 with room; every other login out of room.
fn two_with_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let pick = |who: &ProfileName| match who.as_str() {
        TIER1 => reading(100.0, 95.0),
        CREDITS => reading(10.0, 40.0),
        MORE => reading(20.0, 40.0),
        _ => probed(Reading::EXHAUSTED, 100.0, 100.0),
    };
    let live = live_name(&snap.live).map_or_else(|| reading(100.0, 100.0), pick);
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), pick(c)))
        .collect();
    let extra = Extra {
        limited: ctx.limited.clone(),
        ..Extra::default()
    };
    decide_with(ctx, snap, live, others, now(), &extra)
}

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

/// Three credit logins, tier 1 live and spent, the stub check installed.
fn start() -> (Fx, Ctx) {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2,{MORE}:3"));
    f.store.add(&n(MORE)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-more", "emailAddress": "more@example.com"}});
    private(
        &f.root.join(MORE).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(MORE).join(CREDS));
    c.call_check = Some(stub);
    c.settings.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
    c.settings.overflow_wait = 300;
    c.measure = Some(two_with_room);
    checked();
    (f, c)
}

/// A credit record of a Fable limit on `who`, met ten minutes ago and
/// ending in twenty days.
fn fable_record(f: &Fx, who: &str) {
    let mut l = f.rs.load_ledger().unwrap().unwrap_or_default();
    let at = now() - 600;
    let rec = ModelLimit {
        at,
        until: at + 20 * DAY,
        stated: true,
        credit: true,
    };
    assert!(model_limit::insert(&mut l, &n(who), LimitModel::Fable, rec, at).unwrap());
    f.rs.save_ledger(&l).unwrap();
}

/// Runs one cycle after a spend limit on tier 1, and returns which of
/// tier 2 and tier 3 is live.
fn moved_to(f: &Fx, c: &mut Ctx) -> Option<&'static str> {
    note_limit(&f.root, &n(TIER1), now() - 60, None, LimitKind::Spend);
    let (tier2, tier3) = (live_login(f, CREDITS), live_login(f, MORE));
    assert_eq!(run_cycle(c, Mode::Watch).unwrap(), CycleOutcome::Swapped);
    let home = f.home_login();
    if home == tier2 {
        Some(CREDITS)
    } else if home == tier3 {
        Some(MORE)
    } else {
        None
    }
}

#[test]
fn without_a_waiting_step_a_fable_record_does_not_change_the_target() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS));
    assert_eq!(checked(), vec![n(CREDITS)]);
}

#[test]
fn a_step_waiting_on_fable_sends_the_move_to_the_credit_login_without_a_record() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    let _waiting = model_wait::hold(&f.rs, LimitModel::Fable).expect("marker written");
    assert_eq!(moved_to(&f, &mut c), Some(MORE));
    assert_eq!(checked(), vec![n(MORE)], "the chosen login gets its call");
}

#[test]
fn when_every_credit_login_has_a_record_the_target_is_unchanged() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    fable_record(&f, MORE);
    let _waiting = model_wait::hold(&f.rs, LimitModel::Fable).expect("marker written");
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS));
}

#[test]
fn a_step_waiting_on_another_model_does_not_change_the_target() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    let _waiting = model_wait::hold(&f.rs, LimitModel::Opus).expect("marker written");
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS));
}

#[test]
fn a_finished_wait_no_longer_changes_the_target() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    drop(model_wait::hold(&f.rs, LimitModel::Fable).expect("marker written"));
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS));
}

#[test]
fn a_marker_whose_process_has_ended_is_not_counted_and_is_removed() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    fable_record(&f, CREDITS);
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    child.wait().unwrap();
    let dir = f.rs.dir.join(model_wait::DIR);
    std::fs::create_dir_all(&dir).unwrap();
    let stale = dir.join(format!("{pid}-1-0"));
    private(&stale, &format!(r#"{{"pid":{pid},"model":"Fable"}}"#));
    let unreadable = dir.join("1-2-0");
    private(&unreadable, "not a marker");
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS));
    assert!(!stale.exists());
    assert!(!unreadable.exists());
}

/// Tier 2 holds a Fable record a step waits on, so the move goes to tier 3
/// first; tier 3's entry call answers `answer`. Tier 2 is then the only
/// usable credit login left, so the cycle moves onto it after its own call.
fn record_holder_taken_once_the_other_is_not_entered(answer: CallAnswer) {
    let (f, mut c) = start();
    let _env = private_env(&f, &c);
    *MORE_ANSWER.lock().unwrap() = answer;
    c.call_check = Some(stub_more);
    fable_record(&f, CREDITS);
    let _waiting = model_wait::hold(&f.rs, LimitModel::Fable).expect("marker written");
    assert_eq!(moved_to(&f, &mut c), Some(CREDITS), "{answer:?}");
    assert_eq!(
        checked(),
        vec![n(MORE), n(CREDITS)],
        "tier 3 is called first, then the record holder gets its own call"
    );
}

#[test]
fn a_declined_alternative_leaves_the_record_holder_eligible() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    record_holder_taken_once_the_other_is_not_entered(CallAnswer::Declined);
}

#[test]
fn an_unanswered_alternative_leaves_the_record_holder_eligible() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    record_holder_taken_once_the_other_is_not_entered(CallAnswer::Unanswered(CallFault::Deadline));
}
