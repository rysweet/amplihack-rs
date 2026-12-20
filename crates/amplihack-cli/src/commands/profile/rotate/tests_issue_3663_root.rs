//! Issue #3663, part 2: a step hands its limit to the running rotator, under
//! the root that rotator reads (issue #3997: as a one-time event in its
//! hand-off folder). A step whose own root has no ledger and no running
//! rotator follows `~/.amplihack/rotate-root` when the rotator recorded
//! there runs, by the rule `rotate status` and `rotate stop` use
//! (`control::locate`). Wired from `tests_issue_3663_cycle.rs`.
//!
//! The running rotator is a pid file and a stand-in `/proc` entry whose
//! argv is a rotator's under this test binary's own name, read through the
//! thread's `override_proc_root`, as the daemon and #2820 tests do. No
//! process is started or signalled.

use crate::commands::agent::procfs::override_proc_root;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::root_config::{ROTATE_ROOT_FILE, config_dir, save};
use crate::commands::profile::rotate::control::ledger_root_in;
use crate::commands::profile::rotate::ledger::{RotateLedger, RotateState};
use crate::commands::profile::rotate::log::Sink;
use crate::commands::profile::rotate::step_block::{handoff, note_limit};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const NOW: i64 = 1_800_000_000;
/// Above the largest `pid_max` (2^22), so never this test's own process.
const PID: u32 = 4_200_101;

/// A private temporary folder holding a HOME, two profile roots and a
/// stand-in `/proc`.
struct Host {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    step_root: PathBuf,
    rotator_root: PathBuf,
    proc: PathBuf,
}

fn private_dir(path: &Path) {
    fs::create_dir_all(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn host() -> Host {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let [home, step_root, rotator_root, proc] =
        ["home", "step-root", "rotator-root", "proc"].map(|d| tmp.path().join(d));
    for d in [&home, &step_root, &rotator_root, &proc] {
        private_dir(d);
    }
    Host {
        _tmp: tmp,
        home,
        step_root,
        rotator_root,
        proc,
    }
}

impl Host {
    /// A rotate ledger under `root` with `work` live, as a rotator leaves it.
    fn ledger(&self, root: &Path) -> RotateState {
        let rs = RotateState::new(root);
        rs.ensure().unwrap();
        rs.save_ledger(&RotateLedger {
            live: Some("work".into()),
            ..RotateLedger::default()
        })
        .unwrap();
        rs
    }

    /// A rotator under `root` that the state check verifies as running: a
    /// pid file naming `pid` and a stand-in process with a rotator's argv
    /// under this binary's name.
    fn running(&self, root: &Path, pid: u32) {
        let rs = RotateState::new(root);
        rs.ensure().unwrap();
        fs::write(&rs.pid, format!("{pid}\n")).unwrap();
        fs::set_permissions(&rs.pid, fs::Permissions::from_mode(0o600)).unwrap();
        let exe = std::env::current_exe().unwrap();
        let dir = self.proc.join(pid.to_string());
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

    /// `~/.amplihack/rotate-root`, as `rotate start` records it.
    fn record(&self, root: &Path) {
        let dir = config_dir(&self.home);
        private_dir(&dir);
        save(&dir.join(ROTATE_ROOT_FILE), root).unwrap();
    }

    /// The root the step's rule picks, then the step's own writer under it.
    fn step_limit(&self, kind: LimitKind) -> PathBuf {
        let root = ledger_root_in(&self.step_root, Some(&self.home));
        let work = ProfileName::parse("work").unwrap();
        note_limit(&root, &work, NOW, Some(NOW + 3_600), kind);
        root
    }
}

/// The kind of the limit event on `work` a cycle under `root` reads, if any.
fn event(root: &Path) -> Option<&'static str> {
    let rs = RotateState::new(root);
    let mut out = Sink::new(None, false, true);
    let work = ProfileName::parse("work").unwrap();
    handoff::apply_pending(&rs, NOW + 1, &mut out)
        .get(&work)
        .copied()
}

#[test]
fn a_step_under_a_root_with_no_ledger_hands_on_to_the_recorded_rotator() {
    let h = host();
    let _proc = override_proc_root(&h.proc);
    h.ledger(&h.rotator_root);
    h.running(&h.rotator_root, PID);
    h.record(&h.rotator_root);
    for kind in [LimitKind::Session, LimitKind::Weekly] {
        let rs = RotateState::new(&h.rotator_root);
        rs.save_ledger(&RotateLedger {
            live: Some("work".into()),
            ..RotateLedger::default()
        })
        .unwrap();
        let root = h.step_limit(kind);
        assert_eq!(
            root, h.rotator_root,
            "{kind:?}: the step follows the record"
        );
        assert!(event(&h.rotator_root).is_some(), "{kind:?}: handed on");
        assert!(
            !RotateState::new(&h.step_root).ledger.exists(),
            "{kind:?}: no ledger is created under the step's own root"
        );
    }
}

#[test]
fn a_record_whose_rotator_is_not_running_keeps_the_steps_root() {
    let h = host();
    let _proc = override_proc_root(&h.proc);
    h.ledger(&h.rotator_root);
    h.record(&h.rotator_root);
    // A pid file whose process is gone: stale, not running.
    let rs = RotateState::new(&h.rotator_root);
    fs::write(&rs.pid, format!("{PID}\n")).unwrap();
    fs::set_permissions(&rs.pid, fs::Permissions::from_mode(0o600)).unwrap();
    let root = h.step_limit(LimitKind::Session);
    assert_eq!(root, h.step_root);
    assert_eq!(event(&h.rotator_root), None, "a stale record gets no event");
    assert!(!RotateState::new(&h.step_root).ledger.exists());
}

#[test]
fn a_rotator_running_under_the_steps_own_root_keeps_that_root() {
    let h = host();
    let _proc = override_proc_root(&h.proc);
    h.ledger(&h.step_root);
    h.running(&h.step_root, PID);
    h.ledger(&h.rotator_root);
    h.running(&h.rotator_root, PID + 1);
    h.record(&h.rotator_root);
    let root = h.step_limit(LimitKind::Session);
    assert_eq!(root, h.step_root);
    assert!(event(&h.step_root).is_some());
    assert_eq!(event(&h.rotator_root), None);
}

#[test]
fn no_record_and_no_home_keep_the_steps_root() {
    let h = host();
    let _proc = override_proc_root(&h.proc);
    h.ledger(&h.rotator_root);
    h.running(&h.rotator_root, PID);
    assert_eq!(ledger_root_in(&h.step_root, Some(&h.home)), h.step_root);
    h.record(&h.rotator_root);
    assert_eq!(ledger_root_in(&h.step_root, None), h.step_root);
}

#[test]
fn a_waiter_keeps_the_root_it_resolved_for_the_rest_of_the_step() {
    use crate::commands::profile::ProfileStore;
    use crate::commands::profile::limit_wait::Waiter;
    use crate::commands::profile::limit_wait::claude_args::ClaudeArgs;
    use crate::commands::profile::limit_wait::fingerprint::Watch;
    use crate::commands::profile::limit_wait::settings::WaitSettings;
    use crate::test_support::{EnvGuard, env_lock};
    let h = host();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::set([("HOME", h.home.to_str().unwrap())]);
    let _proc = override_proc_root(&h.proc);
    h.ledger(&h.rotator_root);
    h.running(&h.rotator_root, PID);
    h.record(&h.rotator_root);
    let store = ProfileStore::new(h.step_root.clone());
    let watch = Watch::new(Some(&store), None, None, Some(&h.home));
    let args = ClaudeArgs {
        print: true,
        prompt: true,
    };
    let enabled = Some(WaitSettings { enabled: true });
    let waiter = Waiter::new(enabled, watch, args, Box::new(|| false));
    assert_eq!(waiter.ledger_root(), Some(h.rotator_root.clone()));
    // The recorded rotator stops while the step runs: the step keeps the
    // ledger it already reads and writes.
    fs::remove_file(RotateState::new(&h.rotator_root).pid).unwrap();
    assert_eq!(ledger_root_in(&h.step_root, Some(&h.home)), h.step_root);
    assert_eq!(waiter.ledger_root(), Some(h.rotator_root.clone()));
}
