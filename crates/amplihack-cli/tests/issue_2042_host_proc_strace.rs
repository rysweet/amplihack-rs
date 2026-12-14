//! Issue #2042, acceptance criterion 1, checked by the kernel's view rather
//! than by reading source: commands whose tests use a fake process table
//! must not touch the host's.
//!
//! Each test runs one real fixture command under `strace -f -y`, so every
//! file-path syscall of `amplihack` and of everything it starts is logged,
//! with the path behind each file descriptor. The log fails the test when
//! any traced process
//!
//! - opens `/proc` itself (a whole-table scan), by name, through a handle
//!   (`openat(3</proc>, ".")`) or by reopening one (`/proc/self/fd/3`), or
//!   makes a `/proc` handle its working directory (`fchdir`), or
//! - names `/proc/<pid>/...` for a pid outside the traced tree (another
//!   process's `cmdline`, `environ`, `cwd`, `fd`, `stat`, ...), whether by
//!   absolute path or relative to a `/proc` handle
//!   (`openat(3</proc>, "4242/environ")`).
//!
//! `/proc/self/*`, `/proc/<own pid>/*` and system files such as
//! `/proc/loadavg` are allowed. One `/proc` open is allowed, only in the
//! `profile switch` check and only to a process running `bwrap`: an
//! `O_PATH` open of `/proc` itself. `bwrap`, which runs the `claude auth
//! status` probe of `profile switch` (issue #3812), opens `/proc` this way
//! to write its sandbox child's id maps. An `O_PATH` handle cannot list the
//! directory, and every name read through it is still checked, so a
//! foreign pid named through it is flagged. When `strace` splits that open
//! into an `<unfinished ...>` line and a `<... openat resumed>` line, the
//! flags of the first apply to the second. Each test also checks that the
//! command read its fake tree, so a trace that saw nothing cannot pass.
//!
//! This catches a host read wherever it is written, including in a file no
//! source guard lists.
//!
//! `recipe stop <run_id>` (issue #2175) is traced too. It finds the run
//! through the record `recipe run` wrote, so besides the traced tree it may
//! name only the pids of the run it stops, and never `/proc` itself.
//!
//! Without `strace` the tests print a skip line and pass, unless
//! `AMPLIHACK_TEST_REQUIRE_STRACE` is non-empty. CI installs `strace` and
//! sets it, so CI always runs the check.

#![cfg(target_os = "linux")]

use crate::isolated_amplihack::reapply_proc_root;
use crate::support::fake_proc::{FAKE_PID_BASE, FakeProc};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const REQUIRE_ENV: &str = "AMPLIHACK_TEST_REQUIRE_STRACE";

/// The `strace` binary, or `None` when the check is skipped. Panics when it
/// is missing and `AMPLIHACK_TEST_REQUIRE_STRACE` is set.
fn strace() -> Option<PathBuf> {
    let found = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .chain([PathBuf::from("/usr/bin"), PathBuf::from("/bin")])
        .map(|d| d.join("strace"))
        .find(|p| p.is_file());
    if found.is_none() {
        let required = std::env::var_os(REQUIRE_ENV).is_some_and(|v| !v.is_empty());
        assert!(
            !required,
            "{REQUIRE_ENV} is set but strace is not installed"
        );
        eprintln!("skip: strace is not installed; the host /proc check did not run");
    }
    found
}

/// `cmd` re-run under `strace`, logging to `log`. The fixture's environment
/// is copied onto a cleared one, so the traced child sees what it would see
/// untraced.
fn traced(strace: &Path, cmd: &Command, log: &Path) -> Command {
    let mut c = Command::new(strace);
    // `-y` prints the path behind each descriptor, so a read relative to a
    // `/proc` handle resolves; `fchdir` is traced for the same reason.
    c.args([
        "-f",
        "-qq",
        "-y",
        "-s",
        "4096",
        "-e",
        "trace=%file,fchdir",
        "-o",
    ])
    .arg(log)
    .arg("--")
    .arg(cmd.get_program())
    .args(cmd.get_args())
    .stdin(Stdio::null());
    if let Some(dir) = cmd.get_current_dir() {
        c.current_dir(dir);
    }
    c.env_clear();
    reapply_proc_root(&mut c);
    for (key, value) in cmd.get_envs() {
        match value {
            Some(value) => c.env(key, value),
            None => c.env_remove(key),
        };
    }
    c
}

/// The traced lines that read the host process table: `/proc` itself, or
/// `/proc/<pid>/...` for a pid that is neither in the traced tree nor in
/// `allowed`. `trace` is `strace -f -y -o` output: each line starts with the
/// pid that made the call, and descriptors carry their path (`3</proc>`).
/// With `bwrap_o_path`, a `bwrap` process may hold an `O_PATH` handle on
/// `/proc` itself; only the `profile switch` check passes it.
fn host_proc_reads(trace: &str, allowed: &BTreeSet<u32>, bwrap_o_path: bool) -> Vec<String> {
    let traced: BTreeSet<u32> = trace.lines().filter_map(pid_of).collect();
    let foreign = |pid: u32| !traced.contains(&pid) && !allowed.contains(&pid);
    let mut programs = Programs::default();
    // The flags of each process's unfinished `openat`, for its resumed line.
    let mut open_flags = std::collections::BTreeMap::<u32, String>::new();
    let mut bad = Vec::new();
    for line in trace.lines() {
        let Some(pid) = pid_of(line) else {
            continue;
        };
        programs.see(pid, line);
        // The flags follow the path. A resumed open carries none: they are
        // on its unfinished line.
        let flags = if line.contains("<... openat resumed>") {
            open_flags.remove(&pid).unwrap_or_default()
        } else {
            let flags = line.split('"').nth(2).unwrap_or("").to_string();
            if line.contains(" openat(") && line.ends_with("<unfinished ...>") {
                open_flags.insert(pid, flags.clone());
            }
            flags
        };
        let o_path_ok = bwrap_o_path && flags.contains("O_PATH") && programs.is_bwrap(pid);
        let named = named_path(line);
        // What an open returned: reopening a `/proc` handle through
        // `/proc/self/fd/N` names no table, but returns one.
        let returned = returned_path(line).filter(|p| normal(p) == "/proc");
        let host = named
            .into_iter()
            .chain(returned)
            .any(|p| is_host(&normal(&p), o_path_ok, &foreign));
        if host {
            bad.push(line.to_string());
        }
    }
    bad
}

fn pid_of(line: &str) -> Option<u32> {
    line.split_whitespace().next()?.parse().ok()
}

/// Whether the absolute, normalised `path` reads the host table.
fn is_host(path: &str, o_path_ok: bool, foreign: &dyn Fn(u32) -> bool) -> bool {
    if path == "/proc" {
        return !o_path_ok;
    }
    let Some(rest) = path.strip_prefix("/proc/") else {
        return false;
    };
    let first = rest.split('/').next().unwrap_or("");
    !first.is_empty()
        && first.bytes().all(|b| b.is_ascii_digit())
        && first.parse::<u32>().is_ok_and(foreign)
}

/// The path a line names: its first quoted string, joined to the path of
/// the descriptor before it when it is relative (`openat(3</proc>, "x")`).
/// `fchdir(3</proc>)` names its descriptor's path. `None` when the line
/// names no path, or a relative one with no descriptor to resolve it. An
/// empty path (`AT_EMPTY_PATH`) names nothing new: it is the descriptor
/// itself, whose open was checked when it was made.
fn named_path(line: &str) -> Option<String> {
    let mut parts = line.splitn(3, '"');
    let head = parts.next()?;
    let Some(path) = parts.next() else {
        return head
            .contains(" fchdir(")
            .then(|| decoration(head))
            .flatten();
    };
    if path.starts_with('/') {
        return Some(path.to_string());
    }
    if path.is_empty() {
        return None;
    }
    decoration(head).map(|dir| format!("{dir}/{path}"))
}

/// The path of the descriptor an open returned (`= 4</proc/1/stat>`).
fn returned_path(line: &str) -> Option<String> {
    decoration(line.rsplit_once(") = ")?.1)
}

/// The last `<path>` in `text`.
fn decoration(text: &str) -> Option<String> {
    let (_, rest) = text.rsplit_once('<')?;
    let (path, _) = rest.split_once('>')?;
    path.starts_with('/').then(|| path.to_string())
}

/// `path` with `.`, `..`, repeated and trailing slashes resolved.
fn normal(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    format!("/{}", parts.join("/"))
}

/// The program each traced pid runs, from its successful `execve` lines,
/// read in trace order. `strace -f` may split an `execve` into an
/// `<unfinished ...>` line and a `<... execve resumed>` line.
#[derive(Default)]
struct Programs {
    running: std::collections::BTreeMap<u32, String>,
    pending: std::collections::BTreeMap<u32, String>,
}

impl Programs {
    fn see(&mut self, pid: u32, line: &str) {
        if line.contains("<... execve resumed>") {
            if let Some(program) = self.pending.remove(&pid)
                && line.contains(") = 0")
            {
                self.running.insert(pid, program);
            }
        } else if line.contains(" execve(")
            && let Some(program) = line.split('"').nth(1)
        {
            if line.ends_with("<unfinished ...>") {
                self.pending.insert(pid, program.to_string());
            } else if line.contains(") = 0") {
                self.running.insert(pid, program.to_string());
            }
        }
    }

    fn is_bwrap(&self, pid: u32) -> bool {
        self.running
            .get(&pid)
            .is_some_and(|p| p.rsplit('/').next() == Some("bwrap"))
    }
}

/// Runs `cmd` under strace and asserts that it read `fake` and never the
/// host table. `bwrap_o_path` allows `bwrap`'s `O_PATH` open of `/proc`
/// (see [`host_proc_reads`]). Returns the command's output; `None` when the
/// check is skipped.
fn check(name: &str, cmd: &Command, fake: &Path, bwrap_o_path: bool) -> Option<Output> {
    let strace = strace()?;
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("trace");
    let out = traced(&strace, cmd, &log).output().expect("run strace");
    let trace = std::fs::read_to_string(&log).unwrap_or_default();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        trace.lines().count() > 0,
        "{name}: strace logged nothing (ptrace refused?): {stderr}"
    );
    assert!(
        !stderr.contains("AMPLIHACK_TEST_PROC_ROOT ignored"),
        "{name}: the child refused its fake tree: {stderr}"
    );
    let bad = host_proc_reads(&trace, &linked_pids(fake), bwrap_o_path);
    assert!(
        bad.is_empty(),
        "{name} read the host process table (see \
         docs/howto/keep-tests-off-the-host-process-table.md):\n{}",
        bad.join("\n")
    );
    let fake = fake.to_str().unwrap();
    assert!(
        trace.contains(fake),
        "{name}: the command never read its fake tree {fake}, so the trace proves nothing"
    );
    Some(out)
}

/// The pids the fake tree `fake` links to the real `/proc` (`link_own`):
/// processes the test itself started. `-y` resolves a descriptor opened
/// through such a link to `/proc/<pid>/...`, which names the test's own
/// child, not the host table.
fn linked_pids(fake: &Path) -> BTreeSet<u32> {
    let Ok(entries) = std::fs::read_dir(fake) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
        .filter_map(|target| target.to_str()?.strip_prefix("/proc/")?.parse::<u32>().ok())
        .collect()
}

// --- the parser ---------------------------------------------------------------

#[test]
fn the_trace_parser_flags_host_reads_and_nothing_else() {
    let trace = "\
100 execve(\"/bin/amplihack\", [\"amplihack\"], 0x0 /* 3 vars */) = 0
100 openat(AT_FDCWD</tmp>, \"/proc/self/cgroup\", O_RDONLY|O_CLOEXEC) = 3</proc/100/cgroup>
100 openat(AT_FDCWD</tmp>, \"/proc/loadavg\", O_RDONLY|O_CLOEXEC) = 3</proc/loadavg>
100 openat(AT_FDCWD</tmp>, \"/proc/100/stat\", O_RDONLY|O_CLOEXEC) = 3</proc/100/stat>
101 openat(AT_FDCWD</tmp>, \"/proc/100/environ\", O_RDONLY|O_CLOEXEC) = 3</proc/100/environ>
100 openat(AT_FDCWD</tmp>, \"/tmp/x/amplihack-fake-proc-1/7/environ\", O_RDONLY) = 3</tmp/x/amplihack-fake-proc-1/7/environ>
100 openat(AT_FDCWD</tmp>, \"/proc\", O_RDONLY|O_NONBLOCK|O_CLOEXEC|O_DIRECTORY) = 4</proc>
102 execve(\"/usr/bin/bwrap\", [\"bwrap\"], 0x0 /* 3 vars */ <unfinished ...>
102 <... execve resumed>) = 0
102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_PATH) = 3</proc>
102 openat(3</proc>, \"101/uid_map\", O_RDONLY|O_PATH) = 4</proc/101/uid_map>
102 openat(3</proc>, \"4244/environ\", O_RDONLY) = 5</proc/4244/environ>
102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_PATH <unfinished ...>
101 openat(AT_FDCWD</tmp>, \"/proc/self/stat\", O_RDONLY) = 6</proc/101/stat>
102 <... openat resumed>) = 6</proc>
102 openat(3</proc>, \".\", O_RDONLY|O_DIRECTORY) = 7</proc>
102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_DIRECTORY <unfinished ...>
102 <... openat resumed>) = 8</proc>
100 openat(AT_FDCWD</tmp>, \"/proc\", O_RDONLY|O_CLOEXEC|O_PATH) = 3</proc>
100 openat(3</proc>, \"4242/environ\", O_RDONLY|O_CLOEXEC) = 4</proc/4242/environ>
100 openat(3</proc>, \".\", O_RDONLY|O_DIRECTORY) = 4</proc>
100 openat(AT_FDCWD</tmp>, \"/proc/self/fd/3\", O_RDONLY|O_DIRECTORY) = 5</proc>
100 fchdir(3</proc>) = 0
100 statx(3</proc>, \"\", AT_STATX_SYNC_AS_STAT|AT_EMPTY_PATH, STATX_ALL, {}) = 0
100 openat(AT_FDCWD</tmp>, \"/proc/\", O_RDONLY|O_DIRECTORY) = 4</proc>
100 openat(AT_FDCWD</tmp>, \"/proc/4242/cmdline\", O_RDONLY|O_CLOEXEC) = 5</proc/4242/cmdline>
101 readlink(\"/proc/4243/cwd\", \"/\", 4096) = 1
100 openat(AT_FDCWD</tmp>, \"/proc/sys/kernel/pid_max\", O_RDONLY) = 3</proc/sys/kernel/pid_max>
";
    let bad = host_proc_reads(trace, &BTreeSet::new(), true);
    let expect = [
        "\"/proc\", O_RDONLY|O_NONBLOCK",
        "102 openat(3</proc>, \"4244/environ\"",
        // `bwrap` reopening `/proc` for listing, through its handle and by
        // path in the split form, both lines of which name `/proc`.
        "102 openat(3</proc>, \".\"",
        "102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_DIRECTORY <unfinished",
        "102 <... openat resumed>) = 8</proc>",
        "100 openat(AT_FDCWD</tmp>, \"/proc\", O_RDONLY|O_CLOEXEC|O_PATH)",
        "100 openat(3</proc>, \"4242/environ\"",
        "100 openat(3</proc>, \".\"",
        "\"/proc/self/fd/3\"",
        "fchdir(3</proc>)",
        "\"/proc/\",",
        "/proc/4242/cmdline",
        "/proc/4243/cwd",
    ];
    assert_eq!(bad.len(), expect.len(), "{bad:#?}");
    for (line, want) in bad.iter().zip(expect) {
        assert!(line.contains(want), "{want:?} not in {line:?}");
    }

    // Allowed pids may be named, by path or through a handle; `/proc`
    // itself never may.
    let bad = host_proc_reads(trace, &BTreeSet::from([4242]), true);
    assert_eq!(bad.len(), expect.len() - 2, "{bad:#?}");
    assert!(bad.iter().all(|l| !l.contains("4242/")), "{bad:#?}");

    // Outside the `profile switch` check, `bwrap`'s `O_PATH` opens of `/proc`
    // are flagged too: by path, and both lines of the split form.
    let bad = host_proc_reads(trace, &BTreeSet::new(), false);
    let o_path = [
        "102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_PATH) = 3</proc>",
        "102 openat(AT_FDCWD</>, \"/proc\", O_RDONLY|O_PATH <unfinished ...>",
        "102 <... openat resumed>) = 6</proc>",
    ];
    assert_eq!(bad.len(), expect.len() + o_path.len(), "{bad:#?}");
    for want in o_path {
        assert!(bad.iter().any(|l| l == want), "{want:?} not in {bad:#?}");
    }
}

// --- the commands -------------------------------------------------------------

#[test]
fn profile_commands_never_read_the_host_process_table() {
    use crate::support::profile_rotate::Fixture;
    let f = Fixture::new();
    let fake = FakeProc::new();
    let dir = f.root.join("spare");
    fake.process(FAKE_PID_BASE)
        .cmdline(&["claude"])
        .status('S')
        .environ(&[("CLAUDE_CONFIG_DIR", dir.to_str().unwrap())]);
    f.with_proc(&fake);
    for args in [
        &["profile", "auto-switch", "status"][..],
        &["profile", "rotate", "status"],
        &["profile", "switch", "spare"],
        &["profile", "rotate", "--dry-run"],
    ] {
        // Only the switch runs the probe under `bwrap` (issue #3812).
        let bwrap_o_path = args == ["profile", "switch", "spare"];
        check(&args.join(" "), &f.cmd(args), fake.path(), bwrap_o_path);
    }
}

#[test]
fn sessions_archive_never_reads_the_host_process_table() {
    use crate::isolated_amplihack::PROC_ROOT_ENV;
    use crate::support::sessions_archive::Fx;
    let fx = Fx::new();
    fx.session("old-1", 10, &[]);
    let fake = FakeProc::new();
    fake.process(FAKE_PID_BASE)
        .cmdline(&["sleep", "3600"])
        .status('S')
        .environ(&[(
            "CLAUDE_CONFIG_DIR",
            fx.home.join(".claude").to_str().unwrap(),
        )]);
    let dest = fx.dest.to_str().unwrap().to_string();
    let mut c = fx.cmd(&["sessions", "archive", "--dest", &dest]);
    c.env(PROC_ROOT_ENV, fake.path());
    check("sessions archive", &c, fake.path(), false);
}

#[test]
fn cleanup_never_reads_the_host_process_table() {
    use crate::issue_1808_run_cleanup::fixture::{Fx, age_tree};
    let mut fx = Fx::new();
    let busy = fx.tmp.join("replay-busy");
    let idle = fx.tmp.join("replay-idle");
    for d in [&busy, &idle] {
        std::fs::create_dir_all(d).unwrap();
    }
    fx.live_process(&busy);
    for d in [&busy, &idle] {
        age_tree(d, 72);
    }
    let mut c = fx.amplihack();
    c.args(["cleanup", "--format", "json", "--only", "tmp-leftover"]);
    let Some(out) = check("cleanup", &c, fx.proc.path(), false) else {
        return;
    };
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let action = |name: &str| {
        report["entries"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["path"].as_str().is_some_and(|p| p.ends_with(name)))
            .map(|e| (e["action"].clone(), e["reason"].clone()))
            .unwrap_or_else(|| panic!("{name} not in the report: {report}"))
    };
    let (busy_action, busy_reason) = action("replay-busy");
    assert_eq!(busy_action, "skipped", "{report}");
    assert_eq!(busy_reason, "in use by a running process", "{report}");
    assert_ne!(action("replay-idle").0, "skipped", "{report}");
}

// --- recipe stop <run_id> (issue #2175) ---------------------------------------

/// `recipe stop <run_id>` finds the run through its record and reads `/proc`
/// only for that run's own pids: no table scan, no other process's
/// `environ`. The run starts outside strace; only the stop is traced.
#[test]
fn recipe_stop_by_run_id_reads_no_host_process_table() {
    use crate::issue_1606_detach::{Fx, assert_gone, text, wait_bounded};
    let Some(strace) = strace() else {
        return;
    };
    let fx = Fx::new();
    let (mut amp, run_id) = fx.spawn_foreground_run();
    let runner = fx.pid("runner.pid");
    let child = fx.pid("child.pid");

    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("trace");
    let stop = fx.cmd(&["recipe", "stop", &run_id], &[]);
    let tracer = traced(&strace, &stop, &log)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("run strace");
    // `recipe stop` walks its own parent chain (strace, this test, ...) to
    // refuse an outer run it descends from; those `stat` reads are its own
    // ancestry, not the process table.
    let ancestry: BTreeSet<u32> = std::iter::once(tracer.id())
        .chain(test_ancestry())
        .collect();
    let out = tracer.wait_with_output().expect("wait for strace");
    let trace = std::fs::read_to_string(&log).unwrap_or_default();
    assert!(
        trace.lines().count() > 0,
        "strace logged nothing (ptrace refused?): {}",
        text(&out.stderr)
    );
    assert!(out.status.success(), "{}", text(&out.stderr));

    let ancestor_reads: Vec<_> = trace
        .lines()
        .filter(|line| {
            let path = line.split('"').nth(1).unwrap_or("");
            ancestry.iter().any(|pid| {
                path.strip_prefix(&format!("/proc/{pid}/"))
                    .is_some_and(|rest| rest != "stat")
            })
        })
        .collect();
    assert!(
        ancestor_reads.is_empty(),
        "recipe stop may read only `stat` of its ancestors: {ancestor_reads:#?}"
    );
    let allowed: BTreeSet<u32> = [amp.id(), runner as u32, child as u32]
        .into_iter()
        .chain(ancestry.iter().copied())
        .collect();
    let bad = host_proc_reads(&trace, &allowed, false);
    assert!(
        bad.is_empty(),
        "recipe stop <run_id> read the host process table (issue #2175):\n{}",
        bad.join("\n")
    );
    let environ: Vec<_> = trace.lines().filter(|l| l.contains("/environ")).collect();
    assert!(
        environ.is_empty(),
        "recipe stop must not read any environ: {environ:#?}"
    );
    let record = format!("procs/{run_id}.json");
    assert!(
        trace.contains(&record),
        "recipe stop never opened {record}, so the trace proves nothing"
    );

    assert_gone(&[runner, child]);
    let status = wait_bounded(&mut amp);
    assert!(!status.success(), "a stopped run must not report success");
}

/// This test process and its ancestors, by `/proc/<pid>/stat` field 4.
fn test_ancestry() -> Vec<u32> {
    let mut chain = Vec::new();
    let mut pid = std::process::id();
    while pid > 1 && !chain.contains(&pid) {
        chain.push(pid);
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
            break;
        };
        let Some(ppid) = stat
            .rfind(')')
            .and_then(|end| stat[end + 1..].split_whitespace().nth(1))
            .and_then(|ppid| ppid.parse().ok())
        else {
            break;
        };
        pid = ppid;
    }
    chain
}
