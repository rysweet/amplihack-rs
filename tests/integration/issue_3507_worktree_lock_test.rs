//! Issue #3507: with `AMPLIHACK_WORKTREE_LOCK_FILE` set, the drive holds a
//! blocking shared `flock` on that file while it creates or reuses a run's
//! worktree, so a host's cleanup of build output, which takes the same lock
//! exclusively, can exclude it. Without the setting nothing changes.
//!
//! Both drive paths run for real: `workflow-worktree` step-04, taken from the
//! recipe, and `autodrive_pr_worktree.sh resolve`. A `git` wrapper first on
//! PATH probes the lock on every call, with the real `flock` by its absolute
//! path: `flock -n -x FILE true` fails while the drive holds the shared lock.
//! It also says whether the call inherited a descriptor open on the file.
//! A `flock` shim first on PATH logs every call the drive makes.
//!
//! Every child starts from `isolated(..)`, with HOME, TMPDIR and the git
//! configuration inside a private temporary folder of mode 0700, and a bare
//! local origin. Linux only: the feature needs util-linux `flock`.
#![cfg(target_os = "linux")]

use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use tempfile::TempDir;

use crate::isolated_amplihack::isolated;

const ORIGIN_URL: &str = "https://github.com/acme/widget.git";
const BRANCH: &str = "feat/issue-3507-fixture";
const LOCK_VAR: &str = "AMPLIHACK_WORKTREE_LOCK_FILE";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|p| p.join("amplifier-bundle/recipes").is_dir())
        .map(Path::to_path_buf)
        .expect("workspace must contain amplifier-bundle/recipes")
}

/// The absolute path of `name` on the test's own PATH.
fn which(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH");
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
        .unwrap_or_else(|| panic!("{name} must be on PATH for the #3507 tests"))
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod script");
}

fn step04_text() -> String {
    let text = fs::read_to_string(
        workspace_root().join("amplifier-bundle/recipes/workflow-worktree.yaml"),
    )
    .expect("read workflow-worktree.yaml");
    let recipe: serde_yaml::Value =
        serde_yaml::from_str(&text).expect("parse workflow-worktree.yaml");
    recipe["steps"]
        .as_sequence()
        .expect("steps")
        .iter()
        .find(|s| s["id"].as_str() == Some("step-04-setup-worktree"))
        .and_then(|s| s["command"].as_str())
        .expect("step-04 command")
        .to_owned()
}

/// The `git` wrapper. For every call it appends one line to `git-probe.log`:
/// the arguments, then `held` or `free` from a non-blocking exclusive probe
/// of `$PROBE_LOCK_FILE`, then `fd` or `nofd` for whether this process
/// inherited a descriptor open on that file. On `worktree add` it appends
/// `add` to `events.log`. Then it runs the real git.
const GIT_WRAPPER: &str = r#"#!/usr/bin/env bash
probe=free
"$REAL_FLOCK" -n -x "$PROBE_LOCK_FILE" true 2>/dev/null || probe=held
fd=nofd
for f in /proc/$$/fd/*; do
  [ "$(readlink "$f" 2>/dev/null)" != "$PROBE_LOCK_FILE" ] || fd=fd
done
printf '%s\t%s\t%s\n' "$*" "$probe" "$fd" >> "$FIXTURE_ROOT/git-probe.log"
if [ "${1:-}" = worktree ] && [ "${2:-}" = add ]; then echo add >> "$FIXTURE_ROOT/events.log"; fi
exec "$REAL_GIT" "$@"
"#;

/// The `flock` shim. It logs its arguments. For a shared request while
/// `$FLOCK_FIFO` is set it appends `requesting` to `events.log` and writes a
/// line to the FIFO, which blocks until the test reads it. Then it runs the
/// real flock.
const FLOCK_SHIM: &str = r#"#!/usr/bin/env bash
printf '%s\n' "$*" >> "$FIXTURE_ROOT/flock-calls.log"
if [ "${1:-}" = -s ] && [ -n "${FLOCK_FIFO:-}" ]; then
  echo requesting >> "$FIXTURE_ROOT/events.log"
  echo requesting > "$FLOCK_FIFO"
fi
exec "$REAL_FLOCK" "$@"
"#;

struct Fx {
    _tmp: TempDir,
    root: PathBuf,
    caller: PathBuf,
    lock: PathBuf,
    real_git: PathBuf,
    real_flock: PathBuf,
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Run {
    fn describe(&self) -> String {
        format!(
            "exit={:?}\nstdout:\n{}\nstderr:\n{}",
            self.code, self.stdout, self.stderr
        )
    }

    fn worktree(&self) -> PathBuf {
        let line = self
            .stdout
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .unwrap_or_else(|| panic!("no output\n{}", self.describe()));
        if line.trim_start().starts_with('{') {
            let json: serde_json::Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("bad JSON {line:?}: {e}\n{}", self.describe()));
            PathBuf::from(json["worktree_path"].as_str().expect("worktree_path"))
        } else {
            PathBuf::from(line.trim())
        }
    }
}

impl Fx {
    fn new() -> Self {
        let tmp = TempDir::new().expect("tempdir under $TMPDIR");
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).expect("chmod 0700");
        let root = fs::canonicalize(tmp.path()).expect("canonical tempdir");
        for dir in ["home", "scratch", "bin", "runtime", "remotes/acme"] {
            fs::create_dir_all(root.join(dir)).expect("fixture dir");
        }
        let fx = Self {
            caller: root.join("caller"),
            lock: root.join("host-cleanup.lock"),
            real_git: which("git"),
            real_flock: which("flock"),
            root,
            _tmp: tmp,
        };
        fs::write(&fx.lock, "").expect("create the host's lock file");
        write_exec(&fx.root.join("bin/git"), GIT_WRAPPER);
        write_exec(&fx.root.join("bin/flock"), FLOCK_SHIM);
        fx.git(
            &fx.root,
            &[
                "init",
                "-q",
                "--bare",
                "-b",
                "main",
                "remotes/acme/widget.git",
            ],
        );
        fx.git(&fx.root, &["init", "-q", "-b", "main", "caller"]);
        for (k, v) in [
            ("user.email", "fixture@example.com"),
            ("user.name", "Fixture"),
            ("commit.gpgsign", "false"),
            ("gc.auto", "0"),
        ] {
            fx.git(&fx.caller, &["config", k, v]);
        }
        fx.git(&fx.caller, &["remote", "add", "origin", ORIGIN_URL]);
        fs::write(fx.caller.join("README.md"), "base\n").expect("README");
        fx.git(&fx.caller, &["add", "README.md"]);
        fx.git(&fx.caller, &["commit", "-q", "-m", "base"]);
        fx.git(&fx.caller, &["push", "-q", "-u", "origin", "main"]);
        fx.git(&fx.caller, &["remote", "set-head", "origin", "main"]);
        fx
    }

    /// The environment every child gets on top of `isolated(..)`.
    fn env(&self, command: &mut Command) {
        let root = &self.root;
        command
            .env("HOME", root.join("home"))
            .env("TMPDIR", root.join("scratch"))
            .env("XDG_CONFIG_HOME", root.join("home/.config"))
            .env("XDG_RUNTIME_DIR", root.join("runtime"))
            .env("GH_CONFIG_DIR", root.join("home/.config/gh"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_COUNT", "1")
            .env(
                "GIT_CONFIG_KEY_0",
                format!("url.{}/.insteadOf", root.join("remotes").display()),
            )
            .env("GIT_CONFIG_VALUE_0", "https://github.com/")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "file")
            .env("AMPLIHACK_HOME", workspace_root())
            .env("FIXTURE_ROOT", root)
            .env("REAL_GIT", &self.real_git)
            .env("REAL_FLOCK", &self.real_flock)
            .env("PROBE_LOCK_FILE", &self.lock)
            .stdin(Stdio::null());
    }

    /// Fixture git, the real binary; panics on failure.
    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut command = isolated(&self.real_git);
        self.env(&mut command);
        let out = command
            .current_dir(dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "fixture git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// `bash` with the wrapper and shim first on PATH, in the caller.
    fn bash(&self, lock: Option<&str>) -> Command {
        let mut command = isolated("bash");
        self.env(&mut command);
        command.current_dir(&self.caller).env(
            "PATH",
            format!(
                "{}:{}",
                self.root.join("bin").display(),
                crate::amplihack_path::path_with_amplihack_bin()
            ),
        );
        if let Some(value) = lock {
            command.env(LOCK_VAR, value);
        }
        command
    }

    fn lock_str(&self) -> &str {
        self.lock.to_str().expect("utf-8 path")
    }

    /// Step-04 on the new-branch path, as default-workflow runs it.
    fn step4(&self, lock: Option<&str>) -> Command {
        let mut command = self.bash(lock);
        command
            .arg("-c")
            .arg(step04_text())
            .env("REPO_PATH", &self.caller)
            .env("EXISTING_BRANCH", "")
            .env("PR_NUMBER", "")
            .env("BRANCH_PREFIX", "feat")
            .env("ISSUE_NUMBER", "3507")
            .env("TASK_DESCRIPTION", "lock fixture");
        command
    }

    /// `autodrive_pr_worktree.sh resolve --head BRANCH`.
    fn resolve(&self, lock: Option<&str>) -> Command {
        let mut command = self.bash(lock);
        command
            .arg(workspace_root().join("amplifier-bundle/tools/autodrive_pr_worktree.sh"))
            .args([
                "resolve",
                "--repo",
                self.caller.to_str().unwrap(),
                "--head",
                BRANCH,
            ]);
        command
    }

    fn run(&self, mut command: Command) -> Run {
        let out = command.output().expect("spawn step");
        Run {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        }
    }

    fn ok(&self, command: Command, what: &str) -> Run {
        let run = self.run(command);
        assert_eq!(run.code, Some(0), "{what} must succeed\n{}", run.describe());
        run
    }

    /// Push BRANCH, one commit ahead of main, without leaving it checked out.
    fn push_branch(&self) {
        self.git(&self.caller, &["switch", "-q", "-c", BRANCH]);
        fs::write(self.caller.join("feature.txt"), "feature\n").expect("feature");
        self.git(&self.caller, &["add", "feature.txt"]);
        self.git(&self.caller, &["commit", "-q", "-m", "feature"]);
        self.git(&self.caller, &["push", "-q", "-u", "origin", BRANCH]);
        self.git(&self.caller, &["switch", "-q", "main"]);
    }

    /// The probe lines whose arguments contain every one of `parts`.
    fn probes(&self, parts: &[&str]) -> Vec<String> {
        fs::read_to_string(self.root.join("git-probe.log"))
            .unwrap_or_default()
            .lines()
            .filter(|l| {
                let args = l.split('\t').next().unwrap_or("");
                parts.iter().all(|p| args.contains(p))
            })
            .map(str::to_owned)
            .collect()
    }

    fn clear_logs(&self) {
        for name in ["git-probe.log", "flock-calls.log", "events.log"] {
            let _ = fs::remove_file(self.root.join(name));
        }
    }

    fn flock_calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("flock-calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    /// True when nothing holds any lock on the host's file.
    fn lock_is_free(&self) -> bool {
        Command::new(&self.real_flock)
            .args(["-n", "-x", self.lock_str(), "true"])
            .status()
            .expect("run flock")
            .success()
    }
}

/// Every probe in `lines` saw the shared lock held, through an inherited
/// descriptor, and there is at least one.
fn assert_all_held(lines: &[String], what: &str, run: &Run) {
    assert!(
        !lines.is_empty(),
        "{what}: the git wrapper saw no such call\n{}",
        run.describe()
    );
    for line in lines {
        assert!(
            line.ends_with("\theld\tfd"),
            "{what}: the drive must hold the shared lock during this git call: {line}\n{}",
            run.describe()
        );
    }
}

fn assert_all_free(lines: &[String], what: &str, run: &Run) {
    assert!(
        !lines.is_empty(),
        "{what}: the git wrapper saw no such call\n{}",
        run.describe()
    );
    for line in lines {
        assert!(
            line.ends_with("\tfree\tnofd"),
            "{what}: without the setting no lock may be held or opened: {line}\n{}",
            run.describe()
        );
    }
}

/// The drive's own flock calls: one blocking shared request, nothing else.
fn assert_one_blocking_shared_request(fx: &Fx, run: &Run) {
    let shared: Vec<String> = fx
        .flock_calls()
        .into_iter()
        .filter(|c| c.starts_with("-s "))
        .collect();
    assert_eq!(
        shared.len(),
        1,
        "one shared request: {shared:?}\n{}",
        run.describe()
    );
    let words: Vec<&str> = shared[0].split_whitespace().collect();
    assert_eq!(
        words.len(),
        2,
        "`flock -s FD`, with no -n, -w or command: {words:?}"
    );
    assert!(
        words[1].parse::<u32>().is_ok(),
        "the request names a descriptor: {words:?}"
    );
}

#[test]
fn step04_holds_the_lock_while_it_creates_and_reuses_a_worktree() {
    let fx = Fx::new();
    let run = fx.ok(
        fx.step4(Some(fx.lock_str())),
        "step-04 creation with the lock",
    );
    assert!(
        run.worktree().join("README.md").is_file(),
        "{}",
        run.describe()
    );
    assert_all_held(&fx.probes(&["worktree add"]), "step-04 creation", &run);
    assert_one_blocking_shared_request(&fx, &run);
    assert!(
        fx.lock_is_free(),
        "the lock is released when step-04 ends\n{}",
        run.describe()
    );

    fx.clear_logs();
    let reuse = fx.ok(fx.step4(Some(fx.lock_str())), "step-04 reuse with the lock");
    assert!(
        reuse
            .stderr
            .contains("already exist and are clean — reusing"),
        "the second run reuses the worktree\n{}",
        reuse.describe()
    );
    assert_eq!(reuse.worktree(), run.worktree());
    assert!(
        fx.probes(&["worktree add"]).is_empty(),
        "reuse adds nothing"
    );
    assert_all_held(
        &fx.probes(&["--no-optional-locks", "status"]),
        "step-04 reuse",
        &reuse,
    );
    assert_all_held(&fx.probes(&["worktree list"]), "step-04 reuse", &reuse);
    assert!(
        fx.lock_is_free(),
        "the lock is released when step-04 ends\n{}",
        reuse.describe()
    );
}

#[test]
fn resolve_holds_the_lock_while_it_creates_and_reuses_a_worktree() {
    let fx = Fx::new();
    fx.push_branch();
    let run = fx.ok(
        fx.resolve(Some(fx.lock_str())),
        "resolve creation with the lock",
    );
    assert!(
        run.worktree().join("feature.txt").is_file(),
        "{}",
        run.describe()
    );
    assert_all_held(&fx.probes(&["worktree add"]), "resolve creation", &run);
    assert_one_blocking_shared_request(&fx, &run);
    assert!(
        fx.lock_is_free(),
        "the lock is released when resolve ends\n{}",
        run.describe()
    );

    fx.clear_logs();
    let reuse = fx.ok(
        fx.resolve(Some(fx.lock_str())),
        "resolve reuse with the lock",
    );
    assert_eq!(reuse.worktree(), run.worktree());
    assert!(
        fx.probes(&["worktree add"]).is_empty(),
        "reuse adds nothing"
    );
    assert_all_held(&fx.probes(&["ls-remote"]), "resolve reuse", &reuse);
    assert_all_held(
        &fx.probes(&["symbolic-ref -q HEAD"]),
        "resolve reuse",
        &reuse,
    );
    assert!(
        fx.lock_is_free(),
        "the lock is released when resolve ends\n{}",
        reuse.describe()
    );
}

/// A host cleanup holding the lock exclusively makes creation wait. No sleep:
/// the test learns that the drive asked for the lock from a FIFO the `flock`
/// shim writes, and releases the holder only then.
#[test]
fn creation_waits_for_an_exclusive_holder_to_release_the_lock() {
    let fx = Fx::new();
    let fifo = fx.root.join("requested.fifo");
    let made = Command::new("mkfifo").arg(&fifo).status().expect("mkfifo");
    assert!(made.success(), "mkfifo");

    let mut holder = Command::new(&fx.real_flock)
        .args(["-x", fx.lock_str(), "sh", "-c", "echo locked; exec cat"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start the exclusive holder");
    let mut first = String::new();
    BufReader::new(holder.stdout.take().expect("holder stdout"))
        .read_line(&mut first)
        .expect("read the holder's line");
    assert_eq!(
        first.trim(),
        "locked",
        "the holder must hold the lock first"
    );

    let mut step = fx.step4(Some(fx.lock_str()));
    step.env("FLOCK_FIFO", &fifo)
        .stdout(fs::File::create(fx.root.join("step.out")).expect("step.out"))
        .stderr(fs::File::create(fx.root.join("step.err")).expect("step.err"));
    let mut child = step.spawn().expect("start step-04");

    let mut requested = String::new();
    fs::File::open(&fifo)
        .expect("open the FIFO")
        .read_to_string(&mut requested)
        .expect("read the FIFO");
    assert_eq!(requested.trim(), "requesting");
    assert!(
        fx.probes(&["worktree add"]).is_empty(),
        "no worktree may be added while the exclusive lock is held"
    );
    fs::OpenOptions::new()
        .append(true)
        .open(fx.root.join("events.log"))
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"released\n"))
        .expect("log the release");
    drop(holder.stdin.take());
    assert!(holder.wait().expect("wait for the holder").success());

    let status = child.wait().expect("wait for step-04");
    let run = Run {
        code: status.code(),
        stdout: fs::read_to_string(fx.root.join("step.out")).unwrap_or_default(),
        stderr: fs::read_to_string(fx.root.join("step.err")).unwrap_or_default(),
    };
    assert_eq!(
        run.code,
        Some(0),
        "step-04 completes once the lock is free\n{}",
        run.describe()
    );
    let wt = run.worktree();
    assert!(
        wt.join(".git").is_file(),
        "a linked worktree: {}\n{}",
        wt.display(),
        run.describe()
    );
    let events: Vec<String> = fs::read_to_string(fx.root.join("events.log"))
        .expect("events.log")
        .lines()
        .map(str::to_owned)
        .collect();
    assert_eq!(
        events,
        ["requesting", "released", "add"],
        "{}",
        run.describe()
    );
    assert_all_held(
        &fx.probes(&["worktree add"]),
        "creation after the wait",
        &run,
    );
}

#[test]
fn without_the_setting_no_lock_file_is_opened() {
    for lock in [None, Some("")] {
        let fx = Fx::new();
        fx.push_branch();
        let before = fs::metadata(&fx.lock)
            .expect("lock metadata")
            .modified()
            .ok();

        let run = fx.ok(fx.step4(lock), "step-04 creation without the setting");
        assert_all_free(&fx.probes(&["worktree add"]), "step-04 creation", &run);
        let reuse = fx.ok(fx.step4(lock), "step-04 reuse without the setting");
        assert_all_free(
            &fx.probes(&["--no-optional-locks", "status"]),
            "step-04 reuse",
            &reuse,
        );
        let created = fx.ok(fx.resolve(lock), "resolve creation without the setting");
        let reused = fx.ok(fx.resolve(lock), "resolve reuse without the setting");
        assert_eq!(created.worktree(), reused.worktree());
        assert_all_free(&fx.probes(&["ls-remote"]), "resolve", &reused);

        let shared: Vec<String> = fx
            .flock_calls()
            .into_iter()
            .filter(|c| c.starts_with("-s"))
            .collect();
        assert!(
            shared.is_empty(),
            "{lock:?}: no shared flock request: {shared:?}"
        );
        assert_eq!(
            fs::metadata(&fx.lock)
                .expect("lock metadata")
                .modified()
                .ok(),
            before,
            "the lock file is left as it was"
        );
    }
}

#[test]
fn a_lock_file_that_cannot_be_opened_stops_setup_with_no_worktree() {
    let fx = Fx::new();
    fx.push_branch();
    let missing = fx.root.join("no-such-dir/host.lock");
    let missing = missing.to_str().unwrap();
    for (what, command) in [
        ("step-04", fx.step4(Some(missing))),
        ("resolve", fx.resolve(Some(missing))),
    ] {
        let run = fx.run(command);
        assert_ne!(run.code, Some(0), "{what} must stop\n{}", run.describe());
        assert!(
            run.stderr.contains(LOCK_VAR) && run.stderr.contains(missing),
            "{what}: the error gives the variable's name and the path\n{}",
            run.describe()
        );
        assert!(
            fx.probes(&["worktree add"]).is_empty(),
            "{what}: no worktree is added"
        );
        assert!(
            !fx.caller.join("worktrees").exists(),
            "{what}: no worktree folder"
        );
    }
    assert!(
        !Path::new(missing).exists(),
        "the lock file is never created"
    );
}
