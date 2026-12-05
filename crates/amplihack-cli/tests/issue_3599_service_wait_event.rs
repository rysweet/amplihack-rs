//! Issue #3599: the event that ends a goal-loop run's wait for its model
//! service, with the real `amplihack` binary.
//!
//! A run waits with `recipe guidance harness-wait --harness <h>`. Another
//! run's agent step records that its model service answered when its
//! PostToolUse hook runs `recipe guidance deliver`. The test plays the
//! second step by running `deliver` as the hook binary does, with the hook
//! event and the harness in its environment. Each test uses a private `HOME`
//! and work root, with `AMPLIHACK_HOME` and `CODEX_HOME` unset.
//!
//! The assertions read exit statuses and the JSON event the wait prints.
//! None compares the wording of a message.

#![cfg(unix)]

use crate::isolated_amplihack::isolated;
use crate::support::amplihack_bin::amplihack_bin;
use crate::support::wait::{
    Drained, kill_and_reap, output_within, spawn_once, tail_of, wait_child, wait_until_explained,
};
use std::fs;
#[cfg(target_os = "linux")]
use std::io::Write;
#[cfg(target_os = "linux")]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// A started `harness-wait` and its output, read from the start.
struct Running {
    child: Child,
    out: Drained,
}

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    work_root: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().expect("tempdir");
        let home = tmp.path().join("home");
        let work_root = tmp.path().join("work");
        for dir in [&home, &work_root] {
            fs::create_dir(dir).expect("mkdir");
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).expect("chmod");
        }
        Self {
            _tmp: tmp,
            home,
            work_root,
        }
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut cmd = isolated(amplihack_bin());
        cmd.args(args)
            .env("HOME", &self.home)
            .env("AMPLIHACK_WORK_ROOT", &self.work_root)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env_remove("AMPLIHACK_RUN_GUIDANCE_DIRS")
            .env_remove("AMPLIHACK_GUIDANCE_STEP_ID")
            .env_remove("AMPLIHACK_HOOK_EVENT")
            .env_remove("AMPLIHACK_AGENT_BINARY")
            .stdin(Stdio::null());
        cmd
    }

    /// Starts a wait and returns once `armed` wake FIFOs, its own included,
    /// are armed for `harness`.
    fn start_wait(&self, harness: &str, armed: usize) -> Running {
        let mut cmd = self.cmd(&["recipe", "guidance", "harness-wait", "--harness", harness]);
        cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = spawn_once("harness-wait", &mut cmd);
        // Read from the start: a first run in a fresh HOME writes before it
        // arms, and a full pipe would stop it before the FIFO (#3637).
        let out = Drained::start(&mut child);
        self.until_armed(harness, armed, child, out)
    }

    /// Returns `child` once `armed` wake FIFOs are armed for `harness`, or
    /// fails with its exit status and stderr tail if it ends first.
    fn until_armed(&self, harness: &str, armed: usize, mut child: Child, out: Drained) -> Running {
        let wake = self.wake_dir(harness);
        let mut ended = None;
        wait_until_explained(
            "the harness wait arms its wake FIFO",
            || {
                if let Ok(Some(status)) = child.try_wait() {
                    ended = Some(status);
                    return true;
                }
                armed_fifos(&wake) >= armed
            },
            || out.evidence(),
        );
        if let Some(status) = ended {
            let (_, stderr) = out.finish("harness-wait");
            panic!(
                "harness-wait ended before it armed: {status}\nstderr tail:\n{}",
                tail_of(&stderr)
            );
        }
        Running { child, out }
    }

    fn wake_dir(&self, harness: &str) -> PathBuf {
        self.work_root
            .join("events")
            .join("harness")
            .join(harness)
            .join("guidance-wake")
    }

    /// Runs `recipe guidance deliver` as the hook binary does for one hook
    /// event of an agent step on `harness`.
    fn deliver(&self, harness: &str, hook_event: &str) {
        let mut cmd = self.cmd(&["recipe", "guidance", "deliver"]);
        cmd.env("AMPLIHACK_GUIDANCE_STEP_ID", "step-of-another-run")
            .env("AMPLIHACK_HOOK_EVENT", hook_event)
            .env("AMPLIHACK_AGENT_BINARY", harness);
        let out = output_within("recipe guidance deliver", &mut cmd);
        assert!(out.status.success(), "deliver failed: {:?}", out.status);
    }
}

fn armed_fifos(dir: &Path) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|e| {
                    e.file_name().to_string_lossy().ends_with(".fifo")
                        && e.file_type().map(|t| t.is_fifo()).unwrap_or(false)
                })
                .count()
        })
        .unwrap_or(0)
}

/// Gives a woken wait time to end, so that a wait still running afterwards
/// shows that no event reached it.
fn still_running(child: &mut Child) -> bool {
    std::thread::sleep(Duration::from_millis(500));
    matches!(child.try_wait(), Ok(None))
}

fn finished_event(running: Running) -> String {
    finished(running).0
}

/// The event a woken wait printed last, and the bytes it wrote to stdout.
fn finished(running: Running) -> (String, usize) {
    let Running { mut child, out } = running;
    let status = wait_child("harness-wait after the event", &mut child);
    let (stdout, stderr) = out.finish("harness-wait");
    assert!(
        status.success(),
        "harness-wait failed: {status}\nstderr tail:\n{}",
        tail_of(&stderr)
    );
    // A first run in a fresh HOME stages the framework and reports it on
    // stdout first; the event is the last line, as the goal loop reads it.
    let stdout = String::from_utf8_lossy(&stdout);
    let last = stdout
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or_default();
    let json: serde_json::Value = serde_json::from_str(last).unwrap_or_else(|e| {
        panic!(
            "harness-wait prints JSON last ({e}): last line {last:?}\nstderr tail:\n{}",
            tail_of(&stderr)
        )
    });
    let event = json["event"].as_str().unwrap_or_default().to_string();
    (event, stdout.len())
}

#[test]
fn a_tool_call_on_the_same_harness_ends_the_service_wait() {
    let fx = Fixture::new();
    let wait = fx.start_wait("codex", 1);
    fx.deliver("codex", "PostToolUse");
    assert_eq!(finished_event(wait), "harness-answered");
}

#[test]
fn other_harnesses_and_other_hook_events_leave_the_service_wait() {
    let fx = Fixture::new();
    let mut wait = fx.start_wait("codex", 1);
    fx.deliver("claude", "PostToolUse");
    fx.deliver("codex", "UserPromptSubmit");
    if !still_running(&mut wait.child) {
        kill_and_reap(&mut wait.child);
        panic!("the codex wait ended without a codex tool call");
    }
    fx.deliver("codex", "PostToolUse");
    assert_eq!(finished_event(wait), "harness-answered");
}

#[test]
fn a_tool_call_wakes_every_run_waiting_on_that_harness() {
    let fx = Fixture::new();
    let first = fx.start_wait("claude", 1);
    let second = fx.start_wait("claude", 2);
    fx.deliver("claude", "PostToolUse");
    assert_eq!(finished_event(first), "harness-answered");
    assert_eq!(finished_event(second), "harness-answered");
}

/// A blocking pipe whose capacity is one page, the size the kernel gives a
/// new pipe once a user holds more pipe pages than
/// `fs.pipe-user-pages-soft` allows, as on a host that runs many test
/// binaries at once. Returns the read end, the write end and the capacity.
/// Linux only: `pipe2` and `F_SETPIPE_SZ` do not exist on macOS.
#[cfg(target_os = "linux")]
fn one_page_pipe() -> (fs::File, OwnedFd, usize) {
    let mut fds = [0; 2];
    // SAFETY: `fds` has room for the two descriptors pipe2 writes.
    let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(rc, 0, "pipe2: {}", std::io::Error::last_os_error());
    // SAFETY: pipe2 succeeded, so both descriptors are open and ours alone.
    let (read, write) = unsafe { (fs::File::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    // SAFETY: F_SETPIPE_SZ takes an int and changes only this pipe.
    let size = unsafe { libc::fcntl(write.as_raw_fd(), libc::F_SETPIPE_SZ, 4096) };
    assert!(
        size > 0,
        "F_SETPIPE_SZ: {}",
        std::io::Error::last_os_error()
    );
    (read, write, size as usize)
}

/// Bytes left free in the filled pipe: fewer than `{"event":"harness-answered"}`,
/// the shortest event line a woken wait prints.
#[cfg(target_os = "linux")]
const ROOM: usize = 16;

/// Issue #3637: a first `harness-wait` in a fresh HOME, with `mmdc` absent
/// and `npm` present, must stage the framework without running
/// `npm install`, arm and end on a tool call. Before the fix the implicit
/// re-stage that runs ahead of the wait ran `npm install -g` with the wait's
/// own pipes, which delayed arming by up to 300 s. That delay is the failure
/// this assertion guards; it says nothing about the cause of exit 101.
///
/// It also checks the fixture's drain against a full pipe. Stdout is a
/// one-page pipe that is filled before the child starts until only
/// [`ROOM`] bytes are left, fewer than the shortest output the first wait
/// can print (its closing JSON event line alone is longer). So whatever
/// staging prints, the child's output does not fit, and the child can reach
/// its event only because the fixture reads the pipe while it runs. The
/// `stdout_len > capacity` guard checks that the output did overrun the
/// room.
///
/// On the old product code only the `npm_ran` assertion fails: the drain is
/// fixture code, so this is not a regression test for product behaviour on
/// a full pipe. The pipe is blocking (`pipe2` with `O_CLOEXEC` alone), so
/// this test cannot produce, and does not explain, the exit 101 failures
/// recorded in #3637.
#[cfg(target_os = "linux")]
#[test]
fn a_first_wait_with_npm_present_stages_without_npm_install_and_is_woken() {
    let fx = Fixture::new();
    let bin = fx.home.join("fake-bin");
    let npm_ran = fx.home.join("npm-install-ran");
    fs::create_dir(&bin).expect("mkdir");
    for (name, script) in [
        ("mmdc", "#!/bin/sh\nexit 1\n".to_string()),
        (
            "npm",
            format!(
                "#!/bin/sh\nif [ \"$1\" = install ]; then : > '{}'; exit 1; fi\nexit 0\n",
                npm_ran.display()
            ),
        ),
    ] {
        let path = bin.join(name);
        fs::write(&path, script).expect("write fake");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    }
    let mut path = std::ffi::OsString::from(&bin);
    if let Some(host) = std::env::var_os("PATH") {
        path.push(":");
        path.push(host);
    }

    let (read, write, capacity) = one_page_pipe();
    // Leave ROOM bytes free. The filler is one line, so the event the wait
    // prints is still the last line of what the fixture reads.
    let mut filler = vec![b'#'; capacity - ROOM];
    *filler.last_mut().expect("capacity exceeds ROOM") = b'\n';
    let mut write = fs::File::from(write);
    write
        .write_all(&filler)
        .expect("fill the pipe before the child starts");
    let mut cmd = fx.cmd(&["recipe", "guidance", "harness-wait", "--harness", "codex"]);
    cmd.env("PATH", path)
        .stdout(Stdio::from(write))
        .stderr(Stdio::piped());
    let mut child = spawn_once("harness-wait", &mut cmd);
    // The command holds the write end; drop it so the reader sees the end.
    drop(cmd);
    let out = Drained::reading(Some(read), child.stderr.take());
    let wait = fx.until_armed("codex", 1, child, out);

    fx.deliver("codex", "PostToolUse");
    let (event, stdout_len) = finished(wait);

    assert_eq!(event, "harness-answered");
    assert!(
        stdout_len > capacity,
        "the first wait must write more than the {ROOM} bytes left in the pipe \
         ({} bytes after {} bytes of filler, capacity {capacity}), \
         or this test does not cover the full pipe",
        stdout_len.saturating_sub(filler.len()),
        filler.len()
    );
    assert!(
        !npm_ran.exists(),
        "the implicit re-stage before the wait ran npm install"
    );
}
