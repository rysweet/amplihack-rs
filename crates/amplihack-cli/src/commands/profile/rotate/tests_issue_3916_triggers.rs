//! Issue #3916: the points that write the approvals into every config
//! folder. The rotator writes after every cycle that is not a dry run, the
//! first one at start among them, so a pair a running session dropped
//! comes back at the next cycle with that session's other keys kept.
//! `profile add` and a hand `profile switch` that moves a login write too.
//! With the setting off nothing is written. A busy state lock is one line,
//! and the next cycle writes.

#[cfg(target_os = "linux")]
use super::super::super::cycle::Ctx;
use super::super::super::cycle::CycleOutcome;
use super::super::super::hook_heal;
#[cfg(target_os = "linux")]
use super::super::super::switch::{Switched, switch_live};
#[cfg(target_os = "linux")]
use super::super::super::tests::tests_issue_3777_cycle::{FIRST, approved, fleet, private_env};
#[cfg(target_os = "linux")]
use super::super::super::tests_issue_1804_cycle::{CREDITS, Fx, n as fx_n};
use super::tests_issue_3916_fixture::{A, B, Host, host, key, n, pairs_of, private, setting};
use super::{
    APPROVED_MOVES, Skip, SkipLog, after_command, after_failed_cycle, at_sign_in, skip_line,
    sync_locked,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::expected;
use crate::commands::profile::rotate::cycle::{Mode, run_cycle};
use crate::commands::profile::rotate::identify::Account;
#[cfg(target_os = "linux")]
use crate::commands::profile::sign_in_end::Claude;
#[cfg(target_os = "linux")]
use crate::test_support::env_lock;
use std::time::Duration;

/// Three profiles over two organizations.
fn three(h: &Host) -> Vec<String> {
    h.profile("p1", Some("acct-1"), Some(A));
    h.profile("p2", Some("acct-2"), Some(B));
    h.profile("p3", Some("acct-3"), Some(A));
    h.credit(&["p3"]);
    vec![key("acct-1", A), key("acct-2", B), key("acct-3", A)]
}

/// The production after-cycle step, for an outcome that heals no hooks.
fn after_cycle(h: &Host, ctx: &super::super::super::cycle::Ctx) {
    let _ = h;
    hook_heal::after_cycle(CycleOutcome::Skipped, ctx);
}

#[test]
fn the_first_cycle_at_start_writes_every_folder() {
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    after_cycle(&h, &h.ctx());
    for dir in h.folders() {
        assert_eq!(h.moves(&dir), pairs_of(&keys), "{}", dir.display());
    }
    assert_eq!(h.counts(), vec![vec![6, 0]; 4], "one line a folder");
}

#[test]
fn a_pair_a_session_drops_comes_back_at_the_next_cycle() {
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    let ctx = h.ctx();
    after_cycle(&h, &ctx);
    let file = h.dir("p1").join(".claude.json");
    let mut v = h.json(&h.dir("p1"));
    let dropped = pairs_of(&keys)[0].clone();
    v[APPROVED_MOVES].as_object_mut().unwrap().remove(&dropped);
    v["writtenBySession"] = serde_json::json!(7);
    private(&file, &v.to_string());
    after_cycle(&h, &ctx);
    assert_eq!(h.moves(&h.dir("p1")), pairs_of(&keys));
    assert_eq!(
        h.json(&h.dir("p1"))["writtenBySession"],
        serde_json::json!(7)
    );
    assert_eq!(h.counts().last(), Some(&vec![1, 5]), "only p1 wrote again");
    assert_eq!(h.counts().len(), 5);
}

/// Drops one pair from `p1`'s file, as a session's own rewrite may.
fn drop_a_pair(h: &Host, keys: &[String]) {
    let mut v = h.json(&h.dir("p1"));
    let moves = v[APPROVED_MOVES].as_object_mut().unwrap();
    moves.remove(&pairs_of(keys)[0]).unwrap();
    private(&h.dir("p1").join(".claude.json"), &v.to_string());
}

/// The real cycle fails: `.rotator/lock` is a folder here, which it refuses.
#[test]
fn a_cycle_that_fails_still_puts_back_a_dropped_pair() {
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    let mut ctx = h.ctx();
    after_cycle(&h, &ctx);
    drop_a_pair(&h, &keys);
    std::fs::create_dir_all(h.store.root().join(".rotator/lock")).unwrap();
    let failed = run_cycle(&mut ctx, Mode::Watch).unwrap_err();
    assert!(matches!(failed, ProfileError::RotateRefused(_)));
    after_failed_cycle(&ctx, &failed);
    assert_eq!(h.moves(&h.dir("p1")), pairs_of(&keys));
}

#[test]
fn a_cycle_stopped_by_the_external_rotator_writes_no_config() {
    use fs4::fs_std::FileExt;
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    let mut ctx = h.ctx();
    after_cycle(&h, &ctx);
    drop_a_pair(&h, &keys);
    let before = std::fs::read(h.dir("p1").join(".claude.json")).unwrap();
    let lock = h.store.root().join(".rotator/lock");
    private(&lock, "");
    let held = std::fs::File::open(&lock).unwrap();
    assert!(FileExt::try_lock_exclusive(&held).unwrap());
    let failed = run_cycle(&mut ctx, Mode::Watch).unwrap_err();
    assert!(matches!(failed, ProfileError::RotatePrototypeRunning));
    after_failed_cycle(&ctx, &failed);
    let after = std::fs::read(h.dir("p1").join(".claude.json")).unwrap();
    assert_eq!(after, before);
}

#[test]
fn a_dry_run_or_the_setting_off_writes_nothing() {
    let _env = setting(None);
    let h = host();
    three(&h);
    let before = std::fs::read(h.home.join(".claude.json")).unwrap();
    let mut ctx = h.ctx();
    ctx.read_only = true;
    after_cycle(&h, &ctx);
    ctx.read_only = false;
    ctx.settings.approve_account_moves = false;
    after_cycle(&h, &ctx);
    drop(_env);
    let _env = setting(Some("0"));
    h.profile("p4", Some("acct-4"), Some(B));
    at_sign_in(&h.store, &h.home);
    after_command(&h.store, Some(&h.home));
    assert_eq!(std::fs::read(h.home.join(".claude.json")).unwrap(), before);
    for dir in h.folders() {
        assert!(h.moves(&dir).is_empty(), "{}", dir.display());
    }
    assert!(h.approval_lines().is_empty());
}

#[test]
fn a_busy_state_lock_is_one_line_and_the_next_cycle_writes() {
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    let ctx = h.ctx();
    let state = State::new(h.store.root()).unwrap();
    let held = state.lock().unwrap();
    let skips = SkipLog::default();
    sync_locked(&ctx.rs, &h.store, &h.home, &skips, Duration::ZERO);
    assert!(h.moves(&h.home).is_empty());
    assert_eq!(h.approval_lines(), vec![skip_line(Skip::Busy)]);
    drop(held);
    after_cycle(&h, &ctx);
    assert_eq!(h.moves(&h.home), pairs_of(&keys));
}

#[test]
fn profile_add_writes_every_folder() {
    let _env = setting(None);
    let h = host();
    let keys = three(&h);
    let mut g = crate::test_support::EnvGuard::set([("HOME", h.home.to_str().unwrap())]);
    g.assign("AMPLIHACK_CLAUDE_PROFILE_ROOT", h.store.root());
    let add = crate::commands::profile::ProfileCommands::Add { name: "p9".into() };
    crate::commands::profile::run_profile(add).unwrap();
    for name in ["p1", "p2", "p3"] {
        assert_eq!(h.moves(&h.dir(name)), pairs_of(&keys), "{name}");
    }
    assert_eq!(h.moves(&h.home), pairs_of(&keys));
}

#[test]
fn a_new_account_signed_in_reaches_a_folder_whose_config_never_knew_it() {
    let _env = setting(None);
    let h = host();
    let mut keys = three(&h);
    after_cycle(&h, &h.ctx());
    h.store.add(&n("p5")).unwrap();
    let b = super::tests_issue_3916_fixture::block(Some("acct-5"), Some(B));
    let body = serde_json::json!({"oauthAccount": b.clone()}).to_string();
    private(&h.dir("p5").join(".claude.json"), &body);
    let account = Account::from_block(&b).unwrap();
    let state = State::new(h.store.root()).unwrap();
    expected::record(&state, &n("p5"), &account).unwrap();
    at_sign_in(&h.store, &h.home);
    keys.push(key("acct-5", B));
    for dir in h.folders() {
        assert_eq!(h.moves(&dir), pairs_of(&keys), "{}", dir.display());
    }
}

/// The #3777 fixture, `FIRST` live and `CREDITS` stored, with both accounts
/// recorded and no pair written yet.
#[cfg(target_os = "linux")]
fn two_recorded() -> (Fx, Ctx) {
    let (f, c) = fleet("api-key");
    let state = State::new(&f.root).unwrap();
    for name in [FIRST, CREDITS] {
        let block = serde_json::json!({"accountUuid": format!("u-{name}"),
            "organizationUuid": "org-1", "emailAddress": "person@example.com"});
        let a = Account::from_block(&block).unwrap();
        expected::record(&state, &fx_n(name), &a).unwrap();
    }
    assert!(
        approved(&c).is_empty(),
        "the fixture's hand swap wrote none"
    );
    (f, c)
}

/// Both directions between the accounts of [`two_recorded`].
#[cfg(target_os = "linux")]
fn both_ways() -> Vec<String> {
    pairs_of(&[
        "login:u-first:org-1".to_string(),
        format!("login:u-{CREDITS}:org-1"),
    ])
}

/// A hand `profile switch` that moves a login writes every folder: `$HOME`,
/// the incoming profile's and the outgoing one's. The #3777 fixture runs on
/// Linux only.
#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_writes_every_folder() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = two_recorded();
    let _env = private_env(&f, &c);
    let got = switch_live(&f.store, &c.home, &fx_n(CREDITS), Claude::Host).unwrap();
    assert!(matches!(got, Ok(Switched::Moved { .. })));
    let want = both_ways();
    assert_eq!(approved(&c), want);
    for name in [FIRST, CREDITS] {
        let raw = std::fs::read(f.root.join(name).join(".claude.json")).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let mut got: Vec<String> = v[APPROVED_MOVES]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        got.sort();
        assert_eq!(got, want, "{name}");
    }
}

/// The login moved and the pin could not be written: the move still counts.
#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_that_fails_after_the_move_writes_the_pairs() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = two_recorded();
    let _env = private_env(&f, &c);
    std::fs::create_dir(&f.rs.pin).unwrap();
    private(&f.rs.pin.join("blocker"), "x");
    let got = switch_live(&f.store, &c.home, &fx_n(CREDITS), Claude::Host).unwrap();
    assert!(got.is_err(), "a write after the swap failed");
    assert_eq!(approved(&c), both_ways());
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_that_moves_nothing_writes_no_pair() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = two_recorded();
    let _env = private_env(&f, &c);
    let before = std::fs::read(c.home.join(".claude.json")).unwrap();
    let got = switch_live(&f.store, &c.home, &fx_n(FIRST), Claude::Host).unwrap();
    assert!(matches!(got, Ok(Switched::AlreadyLive(_))));
    assert_eq!(std::fs::read(c.home.join(".claude.json")).unwrap(), before);
    assert!(approved(&c).is_empty());
}
