//! Issue #3783: a `$HOME/.claude` step whose host login moved while its
//! attempt ran, or whose live login cannot be read at the limit, hands no
//! limit event to the rotator for the login it started on and writes the
//! unattributed line instead. A step whose login did not move hands its
//! limit on as before (issue #3997: a one-time event).
//! Wired from `tests.rs`.
//!
//! The host is the #3504 cycle fixture: a private HOME and profile root
//! under the test's temporary folder, `first-credits` (tier 1) made live by
//! the real swap, and a stand-in rotate ledger. `HOME` points at the
//! fixture's home, and `AMPLIHACK_HOME`, `CODEX_HOME` and every credential
//! variable are removed. The step's attempt is not run: the test takes the
//! real Waiter through the calls the supervisor makes (`note_attempt_login`
//! before launch, `refused_profile` after the limit) and hands the answer to
//! the real writers as `auto_switch::rerun` does. The limit is read by the
//! real reader from a stand-in weekly-limit message whose reset is days
//! away. A move is made by a stand-in swap record or by the ledger's live
//! login. No login is read, no `claude` starts and no request is made. The
//! tests assert on the hand-offs waiting, the answer and the number of rotate-log
//! lines; none checks wording.

use super::super::ledger::{RotateLedger, RotateState};
use super::super::step_block::{handoff, note_unattributed, note_window_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, n};
use super::tests_issue_3504_cycle::{TIER1, tier1_live};
use super::tests_issue_3755_block::{host as split_host, step};
use crate::commands::agent::procfs::override_proc_root;
use crate::commands::profile::attempt::{Limited, Output};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::limit_wait::Waiter;
use crate::commands::profile::limit_wait::claude_args::ClaudeArgs;
use crate::commands::profile::limit_wait::fingerprint::{Watch, login_under};
use crate::commands::profile::limit_wait::settings::WaitSettings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::rotator_status::swap_record::{
    SWAP_FILE, SwapReading, SwapRecord, rotate_dir,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// `HOME` at the fixture's home, the profile root at the fixture's root,
/// and nothing inherited that could point a read elsewhere.
fn private_env(home: &Path, root: &Path) -> EnvGuard {
    let mut g = EnvGuard::set([
        ("HOME", home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", root.to_str().unwrap()),
    ]);
    for var in ["AMPLIHACK_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    g
}

/// The host: tier 1 live, tier 1 and `team-credits` marked credit logins.
fn host() -> (Fx, std::path::PathBuf) {
    let (f, c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    (f, c.home.clone())
}

/// A `$HOME/.claude` step's Waiter on the fixture's root, with the start
/// login read as the supervisor reads it before launch.
fn started(f: &Fx, home: &Path) -> Waiter {
    let watch = Watch::new(Some(&f.store), None, None, Some(home));
    let args = ClaudeArgs {
        print: true,
        prompt: true,
    };
    let mut w = Waiter::new(
        Some(WaitSettings { enabled: true }),
        watch,
        args,
        Box::new(|| false),
    );
    w.note_attempt_login(None);
    w
}

/// A harness's weekly-limit message with its reset three days away.
fn weekly_limit() -> Limited {
    let reset = chrono::Utc::now() + chrono::Duration::days(3);
    let text = format!(
        "You've hit your weekly limit \u{b7} resets {} (UTC)\n",
        reset.format("%b %-d, %-I%P")
    );
    let lim = Output::failed_with(&text)
        .usage_limited(now())
        .expect("the weekly-limit text is read as a usage limit");
    assert_eq!(lim.block.map(|(k, _)| k), Some(LimitKind::Weekly));
    assert!(lim.model.is_none(), "the limit names no model");
    lim
}

/// What `auto_switch::rerun` does with the step's answer for a limit that
/// names no model: a limit event for the login, or the unattributed line.
fn book(root: &Path, refused: &Result<ProfileName, ProfileName>, lim: &Limited) {
    let (kind, until) = lim.block.expect("a limit kind for the limit");
    let at = now();
    match refused {
        Ok(login) => note_window_limit(root, login, at, until, kind, lim.window),
        Err(began) => note_unattributed(root, began, at, kind),
    }
}

/// Writes the rotator's swap record under `root`, private, as it does.
fn write_record(root: &Path, from: &str, to: &str, at: i64) {
    let rec = SwapRecord {
        from_org: None,
        to_org: None,
        affinity: None,
        seq: 2,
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
    };
    let dir = rotate_dir(root);
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join(SWAP_FILE);
    fs::write(&file, serde_json::to_vec(&rec).unwrap()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
}

/// Whether a limit event for `who` waits for the next cycle under `f`.
fn handed_on(f: &Fx, who: &str) -> bool {
    let prefix = format!("{who}.");
    handoff::pending(&f.rs)
        .iter()
        .any(|n| n.starts_with(&prefix))
}

/// Sets the ledger's live login, as a swap or `profile switch` records it.
fn ledger_live(f: &Fx, live: Option<&str>) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.live = live.map(Into::into);
    f.rs.save_ledger(&l).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_limit_with_no_move_during_the_attempt_is_handed_on_for_the_start_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, home) = host();
    let _env = private_env(&home, &f.root);
    let w = started(&f, &home);
    let lim = weekly_limit();
    let refused = w.refused_profile(None).expect("a login to name");
    assert_eq!(refused, Ok(n(TIER1)), "the start login");
    book(&f.root, &refused, &lim);
    assert!(handed_on(&f, TIER1), "an event for tier 1");
    assert!(!handed_on(&f, CREDITS));
}

#[cfg(target_os = "linux")]
#[test]
fn a_swap_record_written_during_the_attempt_hands_on_no_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, home) = host();
    let _env = private_env(&home, &f.root);
    let w = started(&f, &home);
    let live_before = login_under(&f.root);
    // The host login moves to the credit login while the attempt runs. The
    // record is written in the start second at the latest, from the start
    // login, so it counts whether or not the clock has moved on.
    write_record(&f.root, TIER1, CREDITS, now());
    assert_eq!(
        login_under(&f.root),
        live_before,
        "the live key read at the limit is unchanged"
    );
    let lim = weekly_limit();
    let refused = w.refused_profile(None).expect("a login to name");
    assert_eq!(refused, Err(n(TIER1)), "the limit is not booked to tier 1");
    let lines = f.logged().len();
    book(&f.root, &refused, &lim);
    assert_eq!(f.logged().len(), lines + 1, "one unattributed line");
    assert!(!handed_on(&f, TIER1), "no event for tier 1");
    assert!(!handed_on(&f, CREDITS), "nor for the login moved in");
}

#[cfg(target_os = "linux")]
#[test]
fn a_different_live_login_at_the_limit_hands_on_no_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, home) = host();
    let _env = private_env(&home, &f.root);
    let w = started(&f, &home);
    // A `profile switch` that writes no swap record: only the ledger's live
    // login shows the move.
    ledger_live(&f, Some(CREDITS));
    let lim = weekly_limit();
    let refused = w.refused_profile(None);
    assert_eq!(refused, Some(Err(n(TIER1))));
    let lines = f.logged().len();
    book(&f.root, &refused.unwrap(), &lim);
    assert_eq!(f.logged().len(), lines + 1, "one unattributed line");
    assert!(!handed_on(&f, TIER1), "no event for tier 1");
    assert!(!handed_on(&f, CREDITS), "nor for the live login");
}

#[cfg(target_os = "linux")]
#[test]
fn a_live_login_that_cannot_be_read_at_the_limit_hands_on_no_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, home) = host();
    let _env = private_env(&home, &f.root);
    // The swap that made tier 1 live, recorded before the start.
    write_record(&f.root, CREDITS, TIER1, now() - 600);
    let w = started(&f, &home);
    // After the start, neither the ledger nor a swap record names a login.
    ledger_live(&f, None);
    fs::remove_file(rotate_dir(&f.root).join(SWAP_FILE)).unwrap();
    assert_eq!(login_under(&f.root), None, "no live login to read");
    let lim = weekly_limit();
    let refused = w.refused_profile(None).expect("the start login is named");
    assert!(refused.is_err(), "the login cannot be told");
    let lines = f.logged().len();
    book(&f.root, &refused, &lim);
    assert_eq!(f.logged().len(), lines + 1, "one unattributed line");
    assert!(!handed_on(&f, TIER1), "no event for tier 1");
    assert!(!handed_on(&f, CREDITS));
}

#[cfg(target_os = "linux")]
#[test]
fn a_swap_under_the_running_rotators_root_hands_on_no_event_on_a_split_root() {
    // The #3755 split: the step's store root is not the running rotator's
    // root, and the start login is read under the rotator's root. The move
    // check must read there too. The step's own root records tier 1 as live
    // and has no swap record, so a check read under it would see no move.
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c, s) = split_host();
    let _env = private_env(&c.home, &f.root);
    let _proc = override_proc_root(&s.proc);
    let rs = RotateState::new(&s.step_root);
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger {
        live: Some(TIER1.into()),
        ..RotateLedger::default()
    })
    .unwrap();
    let w = step(&s.step_root, &c.home);
    assert_eq!(w.ledger_root().as_deref(), Some(f.root.as_path()));
    write_record(&f.root, TIER1, CREDITS, now());
    let lim = weekly_limit();
    let refused = w.refused_profile(None);
    assert_eq!(refused, Some(Err(n(TIER1))), "the move is seen");
    let lines = f.logged().len();
    book(&f.root, &refused.unwrap(), &lim);
    assert_eq!(f.logged().len(), lines + 1, "one unattributed line");
    assert!(!handed_on(&f, TIER1), "no event for tier 1");
    assert!(!handed_on(&f, CREDITS));
}
