//! Issue #3495: a process with `CLAUDE_CONFIG_DIR` set to a profile makes
//! that profile `session running` only when it is a Claude or amplihack
//! executable, or when the profile's `sessions/<pid>.json` names it. A
//! profile skipped as `session running` names the process that made it
//! live, once for each change of that process. Wired from `prelude.rs`.
//!
//! The process table is a stand-in `/proc` tree under the test's temporary
//! folder, installed on the test thread with `override_proc_root` and read
//! by the real scan (`ctx.scan = scan_system`). Its processes carry the real
//! uid in `status` and pids above `pid_max`, so none is this test's own
//! process. The profile root and HOME are private temporary folders
//! (`tests_issue_2910_fixture`). Nothing reads the real `/proc`, the real
//! profile root or any login.

use crate::commands::agent::procfs::override_proc_root;
use crate::commands::profile::auto_switch::kit::{Counter, State, scan_system};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, fleet, name, stub,
};
use crate::commands::profile::rotate::identify::Skip;
use crate::commands::profile::rotate::log::{Sink, open_or_warn};
use crate::commands::profile::rotate::observe::{Snap, snapshot};
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use std::fs;
use std::path::{Path, PathBuf};

#[path = "tests_issue_3601_sessions.rs"]
mod tests_issue_3601_sessions;
#[path = "tests_issue_3728_call.rs"]
mod tests_issue_3728_call;
#[path = "tests_issue_3733_cycle.rs"]
mod tests_issue_3733_cycle;
#[path = "tests_issue_3885_pointer.rs"]
mod tests_issue_3885_pointer;
#[path = "tests_issue_3987_pointer.rs"]
mod tests_issue_3987_pointer;
#[path = "tests_issue_3988_widened.rs"]
mod tests_issue_3988_widened;

/// The first pid of the stand-in processes: above the largest `pid_max`
/// (2^22), so it is never this test's own process.
const PID: u32 = 4_300_001;

/// A stand-in `/proc` under the test's temporary folder.
struct Table {
    _tmp: tempfile::TempDir,
    root: PathBuf,
}

impl Table {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("proc");
        fs::create_dir_all(root.join("self")).unwrap();
        fs::write(root.join("self/environ"), b"HOME=/stand-in\0").unwrap();
        Self { _tmp: tmp, root }
    }

    /// A readable process named `comm` in `status`, with `argv` and
    /// `CLAUDE_CONFIG_DIR` set to the profile `profile` of `f`.
    fn process(&self, f: &Fleet, pid: u32, comm: &str, argv: &[&str], profile: &str) {
        write_process(&self.root, pid, comm, argv, &f.e.root.join(profile));
    }
}

/// [`Table::process`] in the stand-in `/proc` at `root`, with
/// `CLAUDE_CONFIG_DIR` set to `config`.
fn write_process(root: &Path, pid: u32, comm: &str, argv: &[&str], config: &Path) {
    // SAFETY: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let dir = root.join(pid.to_string());
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("status"),
        format!("Name:\t{comm}\nState:\tS (sleeping)\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\n"),
    )
    .unwrap();
    let mut raw = Vec::new();
    for a in argv {
        raw.extend_from_slice(a.as_bytes());
        raw.push(0);
    }
    fs::write(dir.join("cmdline"), raw).unwrap();
    let env = format!("TERM=screen\0CLAUDE_CONFIG_DIR={}\0", config.display());
    fs::write(dir.join("environ"), env).unwrap();
}

/// A context that reads sessions through the real scan of the stand-in table.
/// A cycle context with the real process scan, on a host where no link
/// can be made (issue #3988): only there does a session skip its profile.
fn scanning(f: &Fleet) -> Ctx {
    let mut ctx = ctx_with(&f.e, stub);
    ctx.scan = scan_system;
    ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
    ctx
}

/// The accepted-call check a real cycle makes on a credit login before a
/// move to it or a pointer at it (issue #3997, R5): every call is accepted.
fn accepted(
    _: &Ctx,
    _: &crate::commands::profile::ProfileName,
    _: bool,
    _: std::time::Duration,
) -> crate::commands::profile::usage_cmd::CallAnswer {
    crate::commands::profile::usage_cmd::CallAnswer::Accepted
}

fn snap_of(ctx: &Ctx) -> Snap {
    snapshot(ctx, &State::new(ctx.store.root()).unwrap()).unwrap()
}

fn running(snap: &Snap, who: &str) -> bool {
    snap.skips
        .iter()
        .any(|(n, s)| *n == name(who) && *s == Skip::NoLink)
}

/// The shell and tmux server left from an earlier launch pinned to `busy`,
/// and three orphaned `node` helpers, as on the host of the issue.
fn leftovers(f: &Fleet, t: &Table) {
    t.process(f, PID, "bash", &["-bash"], "busy");
    t.process(
        f,
        PID + 1,
        "tmux: server",
        &["tmux", "new-session", "-d"],
        "busy",
    );
    for i in 0..3 {
        t.process(f, PID + 2 + i, "node", &["node", "qa-helper.js"], "busy");
    }
}

#[test]
fn a_shell_a_tmux_server_and_helpers_with_the_variable_leave_the_profile_a_candidate() {
    let f = fleet(&["busy", "free1"], &[]);
    let t = Table::new();
    leftovers(&f, &t);
    let _proc = override_proc_root(&t.root);
    let snap = snap_of(&scanning(&f));
    assert!(!running(&snap, "busy"), "{:?}", snap.skips);
    assert!(
        snap.candidates.contains(&name("busy")),
        "{:?}",
        snap.candidates
    );
    assert!(snap.counted.is_empty(), "{:?}", snap.counted);
}

#[test]
fn a_claude_session_with_the_variable_makes_the_profile_session_running() {
    let f = fleet(&["busy", "free1"], &[]);
    let t = Table::new();
    leftovers(&f, &t);
    t.process(&f, PID + 10, "claude", &["claude", "--resume"], "busy");
    let _proc = override_proc_root(&t.root);
    let snap = snap_of(&scanning(&f));
    assert!(running(&snap, "busy"), "{:?}", snap.skips);
    assert!(!running(&snap, "free1"), "{:?}", snap.skips);
    assert_eq!(
        snap.counted.get("busy"),
        Some(&Counter {
            pid: PID + 10,
            exe: "claude".into()
        })
    );
}

#[test]
fn an_amplihack_launcher_with_the_variable_makes_the_profile_session_running() {
    let f = fleet(&["busy", "free1"], &[]);
    let t = Table::new();
    t.process(&f, PID, "amplihack", &["amplihack", "claude"], "busy");
    let _proc = override_proc_root(&t.root);
    let snap = snap_of(&scanning(&f));
    assert!(running(&snap, "busy"), "{:?}", snap.skips);
    assert_eq!(snap.counted["busy"].pid, PID);
}

/// The lines `log_skips` wrote that name `pid`.
fn naming(f: &Fleet, pid: u32) -> usize {
    let pid = pid.to_string();
    f.log()
        .lines()
        .filter(|l| l.split_whitespace().any(|w| w == pid))
        .count()
}

#[test]
fn the_skip_names_the_counting_process_once_for_each_change() {
    let f = fleet(&["busy", "free1"], &[]);
    let mut ctx = scanning(&f);
    let mut out = Sink::new(open_or_warn(&f.e.rs.log, &f.e.rs.log1), false, true);

    let first = Table::new();
    leftovers(&f, &first);
    first.process(&f, PID + 10, "claude", &["claude"], "busy");
    let snap = {
        let _proc = override_proc_root(&first.root);
        snap_of(&ctx)
    };
    super::log_skips(&mut ctx, &mut out, &snap);
    super::log_skips(&mut ctx, &mut out, &snap);
    assert_eq!(naming(&f, PID + 10), 1, "named once: {}", f.log());
    assert_eq!(ctx.counted_notes.len(), 1);
    for leftover in PID..PID + 5 {
        assert_eq!(naming(&f, leftover), 0, "{leftover}: {}", f.log());
    }

    // The session ends and another starts on the same profile.
    let second = Table::new();
    second.process(&f, PID + 20, "claude", &["claude"], "busy");
    let snap = {
        let _proc = override_proc_root(&second.root);
        snap_of(&ctx)
    };
    super::log_skips(&mut ctx, &mut out, &snap);
    super::log_skips(&mut ctx, &mut out, &snap);
    assert_eq!(naming(&f, PID + 20), 1, "the new process: {}", f.log());
    assert_eq!(naming(&f, PID + 10), 1, "not named again: {}", f.log());
}
