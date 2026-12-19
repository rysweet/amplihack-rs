//! Issues #3755 and #3997: a declined `$HOME/.claude` step whose spend limit
//! applies to the live overflow login hands that login's limit to the
//! running rotator, under its root, and the next cycle leaves it. A step
//! that hands on nothing says why. Wired from `tests.rs`.
//!
//! The rotator root is the #1804 cycle fixture's (a private HOME and profile
//! root under the test's temporary folder, `first-credits` made live by the
//! real swap). The step's own profile root is a second folder beside it. The
//! running rotator is a pid file and a stand-in `/proc` entry read through
//! the thread's `override_proc_root`, and `~/.amplihack/rotate-root` names
//! the fixture's root, as `rotate start` records it. The step's attempt is
//! not run: the test takes the Waiter through the calls the supervisor
//! makes (`note_attempt_login` before launch, `refused_profile` and the
//! writer after the limit). The usage source is a stand-in. No login is
//! read, no `claude` starts and no request is made. The tests assert on the
//! hand-offs, the ledger, the live login and the outcome; they pin no
//! wording.

use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::decide::{Probed, Reading};
use super::super::ledger::{RotateLedger, RotateState};
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::step_block::{
    SAID, handoff, note_limit, note_no_kind, note_no_login, note_unattributed,
};
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, WORK, n};
use super::tests_issue_3504_cycle::{TIER1, live_login, probed, swapped_earlier, tier1_live};
use crate::commands::agent::procfs::override_proc_root;
use crate::commands::profile::ProfileError;
use crate::commands::profile::ProfileStore;
use crate::commands::profile::attempt::Output;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::limit_wait::Waiter;
use crate::commands::profile::limit_wait::claude_args::ClaudeArgs;
use crate::commands::profile::limit_wait::fingerprint::Watch;
use crate::commands::profile::limit_wait::settings::WaitSettings;
use crate::commands::profile::root_config::{ROTATE_ROOT_FILE, config_dir, save};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

/// Above the largest `pid_max` (2^22), so never this test's own process.
const PID: u32 = 4_203_755;
pub(super) const DAY: i64 = 86_400;

fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

/// The step's own profile root and the stand-in `/proc`, beside the fixture.
pub(super) struct Side {
    _tmp: tempfile::TempDir,
    pub(super) step_root: PathBuf,
    pub(super) proc: PathBuf,
}

pub(super) fn side() -> Side {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let step_root = tmp.path().join("step-root");
    let proc = tmp.path().join("proc");
    private_dir(&step_root);
    private_dir(&proc);
    Side {
        _tmp: tmp,
        step_root,
        proc,
    }
}

/// A rotator under `root` that the state check reads as running.
pub(super) fn running(root: &Path, proc: &Path) {
    let rs = RotateState::new(root);
    rs.ensure().unwrap();
    fs::write(&rs.pid, format!("{PID}\n")).unwrap();
    fs::set_permissions(&rs.pid, fs::Permissions::from_mode(0o600)).unwrap();
    let exe = std::env::current_exe().unwrap();
    let dir = proc.join(PID.to_string());
    fs::create_dir_all(&dir).unwrap();
    let mut argv = Vec::new();
    for a in [
        exe.to_str().unwrap(),
        "profile",
        "rotate",
        "watch",
        "--spawned",
    ] {
        argv.extend_from_slice(a.as_bytes());
        argv.push(0);
    }
    fs::write(dir.join("cmdline"), argv).unwrap();
}

/// `~/.amplihack/rotate-root` naming `root`.
pub(super) fn record(home: &Path, root: &Path) {
    let dir = config_dir(home);
    private_dir(&dir);
    save(&dir.join(ROTATE_ROOT_FILE), root).unwrap();
}

/// `HOME` at the fixture's home, the profile root at the rotator's root,
/// and nothing inherited that could point a read elsewhere.
pub(super) fn private_env(home: &Path, root: &Path) -> EnvGuard {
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

/// A `$HOME/.claude` step's Waiter under `step_root`, with the start login
/// read as the supervisor reads it before launch.
pub(super) fn step(step_root: &Path, home: &Path) -> Waiter {
    let store = ProfileStore::new(step_root.to_path_buf());
    let watch = Watch::new(Some(&store), None, None, Some(home));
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

/// A harness's spend-limit message, as a declined step's stderr carries it.
pub(super) const SPEND_TEXT: &str = "You've hit your org's monthly spend limit \u{b7} run /usage-credits to raise it, or visit claude.ai/admin-settings/usage\n";

/// The number of limit hand-offs waiting under the fixture's root that name
/// `name`.
pub(super) fn handed(f: &Fx, name: &str) -> usize {
    let prefix = format!("{name}.");
    handoff::pending(&f.rs)
        .iter()
        .filter(|p| p.starts_with(&prefix))
        .count()
}

/// What `auto_switch::rerun` does with a step declined by a spend limit: the
/// limit is read from the harness's own text, as `attempts` reads it, and
/// the login the attempt started on is handed to the rotator under the root
/// the step reads, with `until`, the reset the rerun hands over.
fn spend_limit(w: &Waiter, until: i64) -> PathBuf {
    let lim = Output::failed_with(SPEND_TEXT)
        .usage_limited(now())
        .expect("the spend-limit text is read as a usage limit");
    let (kind, _) = lim.block.expect("a kind for the limit");
    assert_eq!(kind, LimitKind::Spend, "the text is read as a spend limit");
    let root = w.ledger_root().expect("a ledger root");
    let login = w
        .refused_profile(None)
        .expect("a login to name")
        .expect("the login the attempt started on");
    note_limit(&root, &login, now(), Some(until), kind);
    root
}

/// Tier 1 below its thresholds; `team-credits`, tier 2, with room; `work`
/// at 100% of its session.
fn tier1_below(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let at = |s: f64, w: f64| {
        probed(
            Reading::Measured {
                session: s,
                week: w,
            },
            s,
            w,
        )
    };
    let work: Probed = probed(Reading::EXHAUSTED, 100.0, 100.0);
    let others = vec![(n(WORK), work), (n(CREDITS), at(10.0, 40.0))];
    decide_measured(ctx, snap, at(40.0, 40.0), others, now())
}

/// The fixture with tier 1 live and marked tier 1, `team-credits` tier 2,
/// its rotator running under the fixture's root and recorded there.
pub(super) fn host() -> (Fx, Ctx, Side) {
    let (f, c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let s = side();
    running(&f.root, &s.proc);
    record(&c.home, &f.root);
    (f, c, s)
}

#[cfg(target_os = "linux")]
#[test]
fn a_spend_limit_on_the_live_overflow_login_reaches_the_rotators_ledger_and_the_cycle_leaves_it() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c, s) = host();
    let _env = private_env(&c.home, &f.root);
    let _proc = override_proc_root(&s.proc);
    // The step's own root has no rotate ledger: before #3755 the step read
    // no start login there and wrote nothing.
    assert!(!RotateState::new(&s.step_root).ledger.exists());
    let identity = f.rs.load_ledger().unwrap().unwrap().login_identity;
    let w = step(&s.step_root, &c.home);
    let until = now() + 3 * DAY;
    let root = spend_limit(&w, until);
    assert_eq!(root, f.root, "the step follows the running rotator");
    assert_eq!(handed(&f, TIER1), 1, "tier 1's limit is handed on");
    assert!(
        !RotateState::new(&s.step_root).ledger.exists(),
        "no ledger is created under the step's own root"
    );
    // The next cycle reads the event and leaves the credit login for tier 2. The
    // stand-in rotator process is taken away first: the cycle under test is
    // the rotator, and reads the real `/proc` for sessions on its logins.
    // A ledger saved while a rotator runs that cannot be told to be this
    // binary is saved for older readers, without the login identity
    // (`for_older_readers`); the stand-in has no `exe` link, so the
    // identity the fixture seeded is put back for the cycle.
    drop(_proc);
    fs::remove_file(RotateState::new(&f.root).pid).unwrap();
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.login_identity = identity;
    f.rs.save_ledger(&l).unwrap();
    swapped_earlier(&f);
    let tier2 = live_login(&f, CREDITS);
    c.measure = Some(tier1_below);
    c.settings.overflow_wait = 300;
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), tier2, "tier 2 is live");
    assert_eq!(handed(&f, TIER1), 0, "the event is read once and removed");
}

#[cfg(target_os = "linux")]
#[test]
fn a_stale_record_under_the_steps_own_root_does_not_take_the_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c, s) = host();
    let _env = private_env(&c.home, &f.root);
    let _proc = override_proc_root(&s.proc);
    // The step's root keeps a ledger naming another login, with no rotator
    // running there: the event still names the login the running rotator
    // recorded as live.
    let rs = RotateState::new(&s.step_root);
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger {
        live: Some(WORK.into()),
        ..RotateLedger::default()
    })
    .unwrap();
    let w = step(&s.step_root, &c.home);
    // The wait's mark and its `account=` lines name the same login too.
    assert_eq!(w.mark().as_deref(), Some(TIER1), "the wait names tier 1");
    spend_limit(&w, now() + 3 * DAY);
    assert_eq!(handed(&f, TIER1), 1, "tier 1's limit is handed on");
    assert_eq!(handed(&f, WORK), 0, "the stale login is not named");
    assert!(
        handoff::pending(&rs).is_empty(),
        "nothing under the step's root"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_step_on_a_single_root_still_hands_on_its_start_login() {
    // No rotator recorded elsewhere: the store root is the ledger root, and
    // the start login is read there, as before #3755.
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let _env = private_env(&c.home, &f.root);
    let w = step(&f.root, &c.home);
    assert_eq!(w.ledger_root(), Some(f.root.clone()));
    spend_limit(&w, now() + 3 * DAY);
    assert_eq!(handed(&f, TIER1), 1);
}

/// Runs `body` and returns the stderr lines the step writers wrote on this
/// thread meanwhile.
pub(super) fn stderr_of(body: impl FnOnce()) -> Vec<String> {
    SAID.with(|s| s.borrow_mut().clear());
    body();
    SAID.with(|s| s.borrow_mut().drain(..).collect())
}

#[cfg(target_os = "linux")]
#[test]
fn a_step_with_no_login_to_name_says_so_on_stderr_and_not_in_the_rotate_log() {
    // Issue #3763: these lines stay off the rotate log.
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&c.home, &f.root);
    let before = f.logged().len();
    let lines = stderr_of(|| note_no_login(LimitKind::Spend));
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(f.logged().len(), before, "{:?}", f.logged());
    assert!(handoff::pending(&f.rs).is_empty(), "nothing is handed on");
    let lines = stderr_of(note_no_kind);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(f.logged().len(), before, "{:?}", f.logged());
}

#[cfg(target_os = "linux")]
#[test]
fn a_step_with_no_ledger_says_so_on_stderr() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let s = side();
    // No ledger anywhere: nothing is written and stderr says so, for each
    // path that hands on nothing.
    let lines = stderr_of(|| {
        note_no_login(LimitKind::Spend);
        note_no_kind();
        note_unattributed(&s.step_root, &n(TIER1), now(), LimitKind::Spend);
        note_limit(
            &s.step_root,
            &n(TIER1),
            now(),
            Some(now() + DAY),
            LimitKind::Spend,
        );
    });
    assert_eq!(lines.len(), 4, "{lines:?}");
    let rs = RotateState::new(&s.step_root);
    assert!(!rs.ledger.exists());
    assert!(handoff::pending(&rs).is_empty());
}

/// Issue #3997: each step's limit is its own event; a second step on the
/// same login hands on a second file, and the ledger is never written.
#[cfg(target_os = "linux")]
#[test]
fn a_second_step_on_the_same_login_hands_on_its_own_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, c) = tier1_live(&format!("{TIER1}:1"));
    let _env = private_env(&c.home, &f.root);
    let ledger = fs::read(&f.rs.ledger).unwrap();
    let at = now();
    for i in 0..2 {
        note_limit(&f.root, &n(TIER1), at + i, Some(at + DAY), LimitKind::Spend);
    }
    assert_eq!(handed(&f, TIER1), 2);
    assert_eq!(fs::read(&f.rs.ledger).unwrap(), ledger);
}
