//! Shared fixture for the issue #1618 usage-limit wait tests.
//!
//! Runs the real `amplihack` binary with `env_clear`, a temporary `HOME`,
//! profile root and `CLAUDE_CONFIG_DIR`, and a stub `claude` named by
//! `AMPLIHACK_CLAUDE_BINARY_PATH`. No real login, `~/.claude` or
//! `~/.claude-profiles` is read or written. The debug-only seams make the
//! wait virtual: `TEST_NOW` is 2026-10-18 08:00:00 -07:00 and `TZ` is
//! `America/Los_Angeles`, so log times are exact.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub const WAIT_PREFIX: &str = "amplihack.recipe.usage_limit_wait ";
/// 2026-10-18 08:00:00 -07:00.
pub const TEST_NOW: i64 = 1_792_335_600;
/// Claude's session-limit message as seen on real hosts, with a reset 30
/// minutes after `TEST_NOW`.
pub const LIMIT_TEXT: &str = "You've hit your session limit · resets 8:30am (America/Los_Angeles)";
/// Claude Code 2.1.354 against an HTTP 429 with the message "Rate limited".
pub const REJECTED_429: &str = "API Error: Request rejected (429) · Rate limited";
pub const SUBSCRIPTION_429: &str =
    "API Error: Server is temporarily limiting requests (not your usage limit) · Rate limited";
/// Real messages: a spend limit with no reset and one with a weekly reset
/// (neither waited out), and one whose session limit resets at 8:30.
pub const SPEND_TEXT: &str = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage";
pub const SPEND_WEEKLY_TEXT: &str = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your weekly limit resets Oct 8, 12am (America/Los_Angeles)";
pub const SPEND_SESSION_TEXT: &str = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your session limit resets 8:30am (America/Los_Angeles)";
pub const WEEKLY_TEXT: &str =
    "You've hit your weekly limit · resets Oct 8, 12am (America/Los_Angeles)";

/// The stub `claude`:
/// - `--version` answers like Claude Code;
/// - counts its calls per `$STEP` in `$RECORD_DIR/count.<step>`;
/// - records argv, `pwd -P`, `HOME`, `CLAUDE_CONFIG_DIR`, the inherited
///   profile, `AMPLIHACK_STEP_SUPERVISED` (as `STEP_SUPERVISED`, issue
///   #3896), its parent's pid (as `LAUNCHER`) and whether it read stdin in
///   `call.<step>.<n>`, and copies all
///   of stdin to `stdin.<step>.<n>` (not read with `$SKIP_STDIN`, nor on its
///   first `$SKIP_STDIN_CALLS` calls in a step). The stub
///   calls no digest tool: `sha256sum` is not on this `PATH` on every host,
///   and a "command not found" line on its stderr reads to amplihack as an
///   environmental failure, not a usage limit (issue #2931).
///   [`Fixture::call`] hashes the copy and reports it under `STDIN`;
/// - prints `attempt <n> output` on stdout, then `$STDOUT_TEXT` if set;
/// - for its first `$LIMIT_CALLS` calls (default 0) in step `$LIMIT_STEP`
///   (any step when unset), only under profile `$LIMIT_PROFILE` when that
///   is set, and only in the folder `$LIMIT_CONFIG_DIR` when that is set
///   (an unset `CLAUDE_CONFIG_DIR` is `$HOME/.claude`), prints `$LIMIT_MESSAGE_<profile>` (or, when that is unset,
///   `$LIMIT_MESSAGE`) on stderr and exits `$LIMIT_EXIT` (default 1);
/// - otherwise exits 0.
const STUB_CLAUDE: &str = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
step="${STEP:-0}"
n=$(( $(cat "$RECORD_DIR/count.$step" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$RECORD_DIR/count.$step"
if [ -n "$SKIP_STDIN" ] || [ "$n" -le "${SKIP_STDIN_CALLS:-0}" ]; then sum=skipped; else cat > "$RECORD_DIR/stdin.$step.$n"; sum=recorded; fi
{
  printf 'ARGV='
  for a in "$@"; do printf '%s|' "$a"; done
  printf '\n'
  printf 'PWD=%s\n' "$(pwd -P)"
  printf 'HOME=%s\n' "$HOME"
  printf 'CLAUDE_CONFIG_DIR=%s\n' "${CLAUDE_CONFIG_DIR-<unset>}"
  printf 'PROFILE=%s\n' "${AMPLIHACK_CLAUDE_PROFILE-<unset>}"
  printf 'STEP_SUPERVISED=%s\n' "${AMPLIHACK_STEP_SUPERVISED-<unset>}"
  printf 'LAUNCHER=%s\n' "$PPID"
  printf 'STDIN=%s\n' "$sum"
} > "$RECORD_DIR/call.$step.$n"
limit="${LIMIT_CALLS:-0}"
if [ -n "$LIMIT_STEP" ] && [ "$LIMIT_STEP" != "$step" ]; then limit=0; fi
if [ -n "$LIMIT_PROFILE" ] && [ "$LIMIT_PROFILE" != "${AMPLIHACK_CLAUDE_PROFILE-}" ]; then limit=0; fi
if [ -n "$LIMIT_CONFIG_DIR" ] && [ "$LIMIT_CONFIG_DIR" != "${CLAUDE_CONFIG_DIR:-$HOME/.claude}" ]; then limit=0; fi
echo "attempt $n output"
if [ -n "$STDOUT_TEXT" ]; then printf '%s\n' "$STDOUT_TEXT"; fi
if [ "$n" -le "$limit" ]; then
  eval "msg=\${LIMIT_MESSAGE_${AMPLIHACK_CLAUDE_PROFILE:-}-\$LIMIT_MESSAGE}"
  printf '%s\n' "$msg" >&2
  exit "${LIMIT_EXIT:-1}"
fi
exit 0
"#;

pub struct Fixture {
    _tmp: tempfile::TempDir,
    /// Canonical temporary root; every path the run may touch lies under it.
    pub root: PathBuf,
    pub home: PathBuf,
    pub profiles: PathBuf,
    pub config: PathBuf,
    pub records: PathBuf,
    pub work: PathBuf,
    pub tools: PathBuf,
}

pub fn executable(path: &Path, body: &str) {
    crate::support::exec_stub::write_executable(path, body, 0o755);
}

pub fn private_file(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

impl Fixture {
    pub fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let home = root.join("home");
        let profiles = root.join("profiles");
        let config = root.join("claude-config");
        let records = root.join("records");
        let work = root.join("work");
        let tools = root.join("tools");
        for d in [&home, &config, &records, &work, &tools] {
            fs::create_dir_all(d).unwrap();
        }
        fs::create_dir_all(&profiles).unwrap();
        fs::set_permissions(&profiles, fs::Permissions::from_mode(0o700)).unwrap();
        executable(&tools.join("claude"), STUB_CLAUDE);
        Self {
            _tmp: tmp,
            root,
            home,
            profiles,
            config,
            records,
            work,
            tools,
        }
    }

    /// `amplihack <args>`, isolated, with only the fixture's environment, the wait
    /// seams set, and a step limited once with `LIMIT_TEXT`.
    pub fn cmd(&self, args: &[&str]) -> Command {
        // `isolated` clears the environment and sets the HOME guard; the
        // fixture's own HOME, under the same temp dir, replaces its HOME.
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(args)
            .current_dir(&self.work)
            .env(
                "PATH",
                format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display()),
            )
            .env("HOME", &self.home)
            .env("TZ", "America/Los_Angeles")
            .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", &self.profiles)
            .env("CLAUDE_CONFIG_DIR", &self.config)
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", self.tools.join("claude"))
            .env("AMPLIHACK_UNDER_TEST", amplihack_bin())
            .env("RECORD_DIR", &self.records)
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
            .env("AMPLIHACK_SKIP_REFLECTION", "1")
            // Auto-switch is on in these runs, so without this every launch
            // starts a real rotator that outlives the test by an hour.
            .env("AMPLIHACK_ROTATE_AUTOSTART", "0")
            // These tests cover the usage-limit wait; the #1811 capacity
            // governor would hold their exhausted readings first.
            .env("AMPLIHACK_GOVERNOR", "off")
            .env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_NOW", TEST_NOW.to_string())
            .env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_SCALE", "1000000")
            .env("LIMIT_CALLS", "1")
            .env("LIMIT_MESSAGE", LIMIT_TEXT);
        c
    }

    /// A recipe agent step: `amplihack claude --subprocess-safe -- -p step`.
    pub fn step(&self) -> Command {
        self.cmd(&["claude", "--subprocess-safe", "--", "-p", "step"])
    }

    pub fn run(&self, c: &mut Command) -> Output {
        let mut tries = 0;
        loop {
            match c.output() {
                Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                r => return r.expect("run amplihack"),
            }
        }
    }

    /// Runs `c` like [`Self::run`], calling `on_line` with each stderr line
    /// as it is written, so a test can act on a condition the run reports
    /// rather than after a delay (issue #1973). The whole run, including a
    /// step that hangs with stderr still open, is bounded by the shared wait
    /// ceiling: at the ceiling the step is killed and reaped and the test
    /// fails, naming the step. The returned stderr is every line read.
    pub fn run_watching(&self, c: &mut Command, mut on_line: impl FnMut(&str)) -> Output {
        use crate::support::wait::{self, CEILING, POLL};
        use std::io::{BufRead, BufReader, Read};
        use std::process::Stdio;
        use std::sync::mpsc::{RecvTimeoutError, channel};
        use std::time::Instant;
        let start = Instant::now();
        let left = || CEILING.saturating_sub(start.elapsed()).max(POLL);
        c.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = wait::spawn_once("the step", c);
        let mut stdout_pipe = child.stdout.take().expect("piped stdout");
        let stdout_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            stdout_pipe
                .read_to_end(&mut buf)
                .expect("read the step's stdout");
            buf
        });
        // Lines are read on a helper thread so the test thread can stop at
        // the ceiling; the channel closes when stderr reaches end of file.
        let stderr_pipe = child.stderr.take().expect("piped stderr");
        let (tx, rx) = channel::<std::io::Result<Vec<u8>>>();
        std::thread::spawn(move || {
            for line in BufReader::new(stderr_pipe).split(b'\n') {
                let failed = line.is_err();
                if tx.send(line).is_err() || failed {
                    return;
                }
            }
        });
        let mut stderr = Vec::new();
        loop {
            match rx.recv_timeout(left()) {
                Ok(Ok(line)) => {
                    on_line(&String::from_utf8_lossy(&line));
                    stderr.extend_from_slice(&line);
                    stderr.push(b'\n');
                }
                Ok(Err(e)) => {
                    wait::kill_and_reap(&mut child);
                    panic!("waiting for the step: reading its stderr failed: {e}");
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let spent = start.elapsed();
                    if spent >= CEILING {
                        wait::kill_and_reap(&mut child);
                        // The readers are not joined: a grandchild may still
                        // hold a pipe.
                        panic!(
                            "waiting for the step: timed out after {spent:?}; the child was \
                             killed\nstderr tail:\n{}",
                            wait::tail_of(&stderr)
                        );
                    }
                }
            }
        }
        let status = wait::wait_child_with_ceiling("the step", &mut child, left());
        wait::wait_until_with_ceiling("the step's stdout to end", left(), || {
            stdout_reader.is_finished()
        });
        let stdout = stdout_reader.join().expect("the stdout reader");
        Output {
            status,
            stdout,
            stderr,
        }
    }

    /// Runs `c` like [`Self::run_watching`], and makes `event(n)` for the
    /// `n`th wait (from 1) that has no deadline: one whose limit stated no
    /// usable reset, which ends only on an event (issue #2911).
    ///
    /// The event is made at that wait's first `progress` line, not at its
    /// `start`: by then the wait has read its baseline, so a login change
    /// made here is seen as a change rather than taken in as the baseline.
    /// Waits with a deadline are left to it.
    pub fn run_with_an_event_per_open_wait(
        &self,
        c: &mut Command,
        mut event: impl FnMut(u32),
    ) -> Output {
        let start = format!("{WAIT_PREFIX}start ");
        let progress = format!("{WAIT_PREFIX}progress ");
        let mut n = 0u32;
        let mut armed = false;
        self.run_watching(c, |line| {
            if line.starts_with(&start) {
                armed = line.contains(" until=none ");
                if armed {
                    n += 1;
                }
            } else if armed && line.starts_with(&progress) {
                armed = false;
                event(n);
            }
        })
    }

    /// [`Self::run_with_an_event_per_open_wait`] where each event is a login
    /// change in the step's config directory (`CLAUDE_CONFIG_DIR`, the
    /// fixture's default): its `.credentials.json` appears or goes, which
    /// changes the login fingerprint. Such a wait ends `login changed`.
    pub fn run_with_a_login_change_per_open_wait(&self, c: &mut Command) -> Output {
        self.run_with_a_login_change_in(&self.config.clone(), c)
    }

    /// The same, for a step whose login lives in `dir`: `$HOME/.claude`
    /// for a step with no `CLAUDE_CONFIG_DIR`, or an inherited profile's
    /// directory.
    pub fn run_with_a_login_change_in(&self, dir: &Path, c: &mut Command) -> Output {
        let dir = dir.to_path_buf();
        self.run_with_an_event_per_open_wait(c, move |_| toggle_login(&dir))
    }

    pub fn count(&self, step: &str) -> u32 {
        fs::read_to_string(self.records.join(format!("count.{step}")))
            .map(|s| s.trim().parse().unwrap())
            .unwrap_or(0)
    }

    /// The `KEY=value` record of call `n` of `step`. `STDIN` is the SHA-256
    /// of the bytes the stub read from stdin, computed here from the stub's
    /// copy, or `skipped` when the stub did not read stdin.
    pub fn call(&self, step: &str, n: u32) -> std::collections::BTreeMap<String, String> {
        let raw = fs::read_to_string(self.records.join(format!("call.{step}.{n}")))
            .unwrap_or_else(|e| panic!("call {n} of step {step} was not recorded: {e}"));
        let mut call: std::collections::BTreeMap<String, String> = raw
            .lines()
            .filter_map(|l| l.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        if call.get("STDIN").map(String::as_str) == Some("recorded") {
            let copy = self.records.join(format!("stdin.{step}.{n}"));
            let bytes = fs::read(&copy).unwrap_or_else(|e| {
                panic!("call {n} of step {step} recorded no stdin copy at {copy:?}: {e}")
            });
            call.insert("STDIN".to_string(), sha256_hex(&bytes));
        }
        call
    }

    /// Writes the user `config.toml`.
    pub fn write_config(&self, body: &str) {
        private_file(&self.home.join(".amplihack").join("config.toml"), body);
    }

    pub fn rerun_dir(&self) -> PathBuf {
        self.home.join(".amplihack").join("rerun")
    }

    /// AC13: every path a call recorded lies under the temporary root. An
    /// unset `CLAUDE_CONFIG_DIR` means `$HOME/.claude`, which the `HOME`
    /// check already places under the root.
    pub fn assert_isolated(&self, step: &str) {
        for n in 1..=self.count(step) {
            let call = self.call(step, n);
            for key in ["PWD", "HOME", "CLAUDE_CONFIG_DIR"] {
                let v = &call[key];
                if key == "CLAUDE_CONFIG_DIR" && v == "<unset>" {
                    continue;
                }
                assert!(
                    Path::new(v).starts_with(&self.root),
                    "call {n} {key}={v} is outside the test root {}",
                    self.root.display()
                );
            }
        }
    }
}

/// A login change in `dir`, as a wait's fingerprint sees one.
///
/// A directory with no `.credentials.json` gets one; the wait never opens
/// it, so its content does not matter. One that has one and also keeps its
/// own `.claude.json` (a profile, or a config directory that has one) keeps
/// its credentials, so a profile stays logged in, and the account in that
/// `.claude.json` is changed instead: `accountUuid` gains a new suffix each
/// time, and every other field is kept. Any other directory loses its
/// credentials file, which is how `$HOME/.claude` changes: its account is
/// read from `$HOME/.claude.json`, outside it.
pub fn toggle_login(dir: &Path) {
    let creds = dir.join(".credentials.json");
    if !creds.exists() {
        fs::create_dir_all(dir).unwrap();
        private_file(&creds, "{}");
        return;
    }
    let json = dir.join(".claude.json");
    if !json.exists() {
        fs::remove_file(&creds).unwrap();
        return;
    }
    let mut v: serde_json::Value = fs::read_to_string(&json)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .filter(serde_json::Value::is_object)
        .unwrap_or_else(|| serde_json::json!({}));
    let account = &mut v["oauthAccount"];
    if !account.is_object() {
        *account = serde_json::json!({});
    }
    let uuid = account["accountUuid"].as_str().unwrap_or("uuid-login");
    let next = match uuid.rsplit_once("-changed") {
        Some((base, n)) => format!("{base}-changed{}", n.parse::<u32>().unwrap_or(0) + 1),
        None => format!("{uuid}-changed1"),
    };
    account["accountUuid"] = serde_json::Value::String(next);
    // Written aside and renamed, so the wait never reads half a file.
    let tmp = dir.join(".claude.json.toggle");
    private_file(&tmp, &v.to_string());
    fs::rename(&tmp, &json).unwrap();
}

pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

pub fn describe(out: &Output) -> String {
    format!(
        "status: {}\nstdout: {}\nstderr: {}",
        out.status,
        text(&out.stdout),
        text(&out.stderr)
    )
}

/// The usage-limit wait log lines on stderr, prefix removed.
pub fn wait_lines(out: &Output) -> Vec<String> {
    text(&out.stderr)
        .lines()
        .filter_map(|l| l.strip_prefix(WAIT_PREFIX))
        .map(str::to_string)
        .collect()
}

/// `wait_lines` without the `progress` lines, whose count depends on timing.
pub fn events(out: &Output) -> Vec<String> {
    wait_lines(out)
        .into_iter()
        .filter(|l| !l.starts_with("progress "))
        .collect()
}

/// Every `progress` line has exactly the documented shape: seconds to the
/// deadline, or `none` for a wait that has none (issue #2911).
pub fn assert_progress_shape(out: &Output) {
    for l in wait_lines(out)
        .iter()
        .filter(|l| l.starts_with("progress "))
    {
        if l == "progress remaining=none" {
            continue;
        }
        let secs = l
            .strip_prefix("progress remaining=")
            .and_then(|r| r.strip_suffix('s'))
            .unwrap_or_else(|| panic!("malformed progress line {l:?}"));
        assert!(
            !secs.is_empty() && secs.bytes().all(|b| b.is_ascii_digit()),
            "{l:?}"
        );
    }
}

/// What the stub printed on stdout, without amplihack's `NODE_OPTIONS` banner.
pub fn claude_stdout(out: &Output) -> String {
    text(&out.stdout)
        .lines()
        .filter(|l| !l.contains("NODE_OPTIONS"))
        .map(|l| format!("{l}\n"))
        .collect()
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
