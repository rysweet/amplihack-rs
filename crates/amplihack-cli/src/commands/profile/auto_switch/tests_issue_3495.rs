//! Issue #3495: a readable process with `CLAUDE_CONFIG_DIR` set to a
//! profile is evidence of a session there only when it is a Claude or
//! amplihack executable, or when the profile's `sessions/<pid>.json` names
//! it. The process table is a stand-in `/proc` tree under the test's
//! temporary folder; the real `/proc` is never read.

use super::liveness::{self, Counter, Liveness};
use crate::commands::profile::name::ProfileName;
use std::fs;
use std::path::PathBuf;

#[path = "tests_issue_3601_processes.rs"]
mod tests_issue_3601_processes;

const SELF_PID: u32 = 4242;
const UID: u32 = 1000;

struct Table {
    _tmp: tempfile::TempDir,
    proc_root: PathBuf,
    root: PathBuf,
}

impl Table {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let proc_root = tmp.path().join("proc");
        let root = tmp.path().join("profiles");
        for name in ["X", "Y"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        fs::create_dir_all(proc_root.join("self")).unwrap();
        fs::write(proc_root.join("self/environ"), b"HOME=/h\0").unwrap();
        let root = root.canonicalize().unwrap();
        Self {
            _tmp: tmp,
            proc_root,
            root,
        }
    }

    /// A readable process named `comm` in `status`, with `argv`, whose
    /// `CLAUDE_CONFIG_DIR` is the profile `profile`.
    fn process(&self, pid: u32, comm: &str, argv: &[&str], profile: &str) {
        let dir = self.proc_root.join(pid.to_string());
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("status"),
            format!("Name:\t{comm}\nState:\tS (sleeping)\nUid:\t{UID}\t{UID}\t{UID}\t{UID}\n"),
        )
        .unwrap();
        let mut raw = Vec::new();
        for a in argv {
            raw.extend_from_slice(a.as_bytes());
            raw.push(0);
        }
        fs::write(dir.join("cmdline"), raw).unwrap();
        let env = format!(
            "SHELL=/bin/bash\0CLAUDE_CONFIG_DIR={}\0",
            self.root.join(profile).display()
        );
        fs::write(dir.join("environ"), env).unwrap();
    }

    fn session_file(&self, profile: &str, pid: u32) {
        let sessions = self.root.join(profile).join("sessions");
        fs::create_dir_all(&sessions).unwrap();
        fs::write(sessions.join(format!("{pid}.json")), b"{}").unwrap();
    }

    fn scan(&self) -> Liveness {
        liveness::scan_counted(&self.proc_root, &self.root, SELF_PID, UID)
    }
}

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn counter(pid: u32, exe: &str) -> Counter {
    Counter {
        pid,
        exe: exe.into(),
    }
}

#[test]
fn a_shell_with_the_variable_is_no_evidence() {
    let t = Table::new();
    t.process(100, "bash", &["-bash"], "X");
    let l = t.scan();
    assert!(!l.is_live(&n("X")));
    assert_eq!(l.counted().map(|c| c.len()), Some(0));
}

#[test]
fn a_tmux_server_with_the_variable_is_no_evidence() {
    let t = Table::new();
    t.process(101, "tmux: server", &["tmux", "new-session", "-d"], "X");
    assert!(!t.scan().is_live(&n("X")));
}

#[test]
fn an_orphaned_node_helper_with_the_variable_is_no_evidence() {
    let t = Table::new();
    t.process(102, "node", &["node", "/srv/rig/helper.js"], "X");
    assert!(!t.scan().is_live(&n("X")));
}

#[test]
fn a_claude_executable_with_the_variable_makes_the_profile_live() {
    let t = Table::new();
    t.process(100, "bash", &["-bash"], "X");
    t.process(103, "claude", &["claude", "--resume"], "X");
    let l = t.scan();
    assert!(l.is_live(&n("X")));
    assert!(!l.is_live(&n("Y")));
    assert_eq!(l.counted().unwrap().get("X"), Some(&counter(103, "claude")));
}

#[test]
fn claude_code_run_by_node_makes_the_profile_live() {
    let t = Table::new();
    t.process(
        104,
        "node",
        &[
            "node",
            "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js",
        ],
        "Y",
    );
    let l = t.scan();
    assert!(l.is_live(&n("Y")));
    assert_eq!(l.counted().unwrap()["Y"], counter(104, "node"));
}

#[test]
fn an_amplihack_launcher_with_the_variable_makes_the_profile_live() {
    let t = Table::new();
    t.process(105, "amplihack", &["/opt/bin/amplihack", "claude"], "X");
    let l = t.scan();
    assert!(l.is_live(&n("X")));
    assert_eq!(l.counted().unwrap()["X"], counter(105, "amplihack"));
}

#[test]
fn a_process_its_profile_session_file_names_makes_the_profile_live() {
    let t = Table::new();
    t.process(106, "node", &["node", "wrapper.js"], "X");
    t.session_file("X", 106);
    t.process(107, "node", &["node", "wrapper.js"], "Y");
    t.session_file("X", 107); // names 107 under the other profile only
    let l = t.scan();
    assert!(l.is_live(&n("X")));
    assert!(!l.is_live(&n("Y")));
    assert_eq!(l.counted().unwrap()["X"], counter(106, "node"));
}

#[test]
fn a_session_file_under_a_symlinked_sessions_folder_names_nothing() {
    let t = Table::new();
    let shared = t._tmp.path().join("shared-sessions");
    fs::create_dir_all(&shared).unwrap();
    fs::write(shared.join("108.json"), b"{}").unwrap();
    std::os::unix::fs::symlink(&shared, t.root.join("X").join("sessions")).unwrap();
    t.process(108, "node", &["node", "wrapper.js"], "X");
    assert!(!t.scan().is_live(&n("X")));
}

#[test]
fn the_lowest_pid_that_counts_is_recorded() {
    let t = Table::new();
    t.process(300, "claude", &["claude"], "X");
    t.process(200, "bash", &["-bash"], "X");
    t.process(250, "amplihack", &["amplihack"], "X");
    assert_eq!(t.scan().counted().unwrap()["X"], counter(250, "amplihack"));
}

#[test]
fn the_plain_scan_gives_the_same_profiles_without_the_record() {
    let t = Table::new();
    t.process(100, "bash", &["-bash"], "Y");
    t.process(103, "claude", &["claude"], "X");
    let plain = liveness::scan(&t.proc_root, &t.root, SELF_PID, UID);
    assert_eq!(plain, Liveness::Known(["X".to_string()].into()));
    assert_eq!(plain.counted(), None);
}
