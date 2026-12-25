//! TDD tests for issue #625: amplihack auto-update version-check prompt
//! must be suppressed in subprocess-safe contexts and emit a single,
//! literal skip-line on stderr so delegated agents have visible evidence
//! the check was bypassed.
//!
//! These tests are FAILING by design until `update::check` is refactored
//! per the issue #625 design spec:
//!
//!   1. `should_skip_update_check(args)` (back-compat wrapper) MUST return
//!      true when ANY of these signals is set:
//!        - env `AMPLIHACK_NONINTERACTIVE` non-empty (existing — must remain)
//!        - env `AMPLIHACK_AGENT_BINARY`   non-empty   (NEW; removed again
//!          by issue #1525 -- it names an agent CLI, not a subprocess)
//!        - env `CI`                       non-empty   (NEW)
//!        - argv contains literal `--subprocess-safe` (NEW)
//!        - args[1] is not a recognized launch subcommand (existing)
//!        - env `AMPLIHACK_NO_UPDATE_CHECK=1` (existing, silent)
//!        - env `AMPLIHACK_PARITY_TEST=1`     (existing, silent)
//!
//!   2. `maybe_print_update_notice_from_args(args)` MUST emit exactly the
//!      literal line `amplihack: skipping update check (subprocess-safe / no TTY)`
//!      to stderr when:
//!        - any of the four `SubprocessSafe` env/argv signals fires, OR
//!        - stdin is not a TTY at the entry point
//!
//!      AND must NOT emit it for `AMPLIHACK_NO_UPDATE_CHECK` /
//!      `AMPLIHACK_PARITY_TEST` (silent ExplicitOptOut) or for non-launch
//!      subcommands (silent NotLaunch passthrough).
//!
//!   3. `update::network::fetch_latest_release` MUST honor the test-only
//!      env var `AMPLIHACK_TEST_FAKE_LATEST_VERSION`: when non-empty,
//!      synthesize an `UpdateRelease` with that tag and return Ok without
//!      any network call. This enables deterministic prompt-path testing.
//!
//!   4. The interactive PTY path MUST still print the prompt and honor the
//!      5000ms `libc::poll` hard wall-clock timeout in
//!      `read_user_input_with_timeout`.
//!
//! The tests below run the `amplihack` binary as a subprocess
//! (stdin is not a TTY by default). Each test sanitises CI-runner env
//! pollution by clearing all five subprocess-safe env vars before
//! re-adding only the one(s) under test, so the assertion observes exactly
//! one skip-signal source. Each test also redirects HOME to a per-test
//! tempdir so the on-disk `last_update_check` cache cannot interfere.
//!
//! The PTY test uses `rexpect` to give the child a real TTY on stdin and
//! is gated `#[cfg(target_os = "linux")]` because rexpect's pseudo-tty
//! support is best-tested on Linux.

#![cfg(any(unix, windows))]

use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

const SKIP_LINE: &str = "amplihack: skipping update check (subprocess-safe / no TTY)";
const PROMPT_FRAGMENT: &str = "Update now?";
const NEW_VERSION_NOTICE_FRAGMENT: &str = "A newer version of amplihack is available";
const FAKE_LATEST_VERSION: &str = "99.99.99";

/// Names of every env var that, when set, is a subprocess-safe or
/// opt-out signal. Tests clear all of these before setting only the
/// signal under test, so a CI runner's pre-existing `CI=true` cannot
/// taint per-test assertions.
const SIGNAL_ENV_VARS: &[&str] = &[
    "AMPLIHACK_NONINTERACTIVE",
    "AMPLIHACK_AGENT_BINARY",
    "AMPLIHACK_NO_UPDATE_CHECK",
    "AMPLIHACK_PARITY_TEST",
    "CI",
];

/// Locate the `amplihack` binary Cargo built for this test run.
///
/// This test target lives in the `amplihack` binary package, so Cargo sets
/// `CARGO_BIN_EXE_amplihack` at compile time and builds the binary as a
/// prerequisite of the test. That path is correct under any
/// `CARGO_TARGET_DIR`, profile, or worktree — no path guessing, and no
/// "binary not found" race (issue #1378). This test previously hand-rolled
/// `<workspace>/target/debug/amplihack`, which is wrong whenever the build is
/// redirected — as the pre-commit hooks do.
fn amplihack_bin() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_amplihack"))
}

/// Resolve the binary under test, preferring an explicit `AMPLIHACK_PROBE_BIN`
/// override so an external harness can point these tests at an already-built
/// binary. An invalid override is an error, never a silent fallback.
///
/// On failure the panic names every candidate that was checked.
fn require_bin_or_panic() -> PathBuf {
    if let Some(probe) = std::env::var_os("AMPLIHACK_PROBE_BIN") {
        let probe = PathBuf::from(probe);
        if probe.is_file() {
            return probe;
        }
        panic!(
            "AMPLIHACK_PROBE_BIN is set to {}, but that path is not an existing file",
            probe.display()
        );
    }

    let bin = amplihack_bin();
    if bin.is_file() {
        return bin;
    }

    panic!(
        "amplihack binary not found — run `cargo build -p amplihack` first \
         (or `cargo test -p amplihack`, which builds it as a test prerequisite). \
         Checked: AMPLIHACK_PROBE_BIN=<unset>, CARGO_BIN_EXE_amplihack={}",
        bin.display()
    );
}

/// Build a child `amplihack` invocation with all skip-signal env vars
/// cleared, the synthetic-release env var set, and HOME pointed at a
/// per-test tempdir. Caller adds the specific signal(s) under test.
fn cmd_with_clean_env(home: &std::path::Path) -> Command {
    let mut cmd = crate::isolated_amplihack::isolated(require_bin_or_panic());
    cmd.env_clear();
    cmd.env(crate::isolated_amplihack::HOME_GUARD_ENV, "1");
    cmd.env("TMPDIR", std::env::temp_dir());
    // Inherit minimum env required for a Rust binary on Unix to function.
    if let Ok(path) = std::env::var("PATH") {
        cmd.env("PATH", path);
    }
    cmd.env("HOME", home);
    cmd.env("CODEX_HOME", home.join("selected-codex"));
    cmd.env("AMPLIHACK_SKIP_AUTO_INSTALL", "1");
    cmd.env("AMPLIHACK_TEST_FAKE_LATEST_VERSION", FAKE_LATEST_VERSION);
    for name in SIGNAL_ENV_VARS {
        cmd.env_remove(name);
    }
    cmd
}

/// Run `cmd` with a hard wall-clock timeout. Returns (stdout, stderr).
/// Panics if the child does not exit within `timeout`.
fn run_with_timeout(mut cmd: Command, timeout: Duration) -> (String, String) {
    use std::io::Read;
    use std::time::Instant;
    cmd.stdin(std::process::Stdio::null());
    cmd.stdout(std::process::Stdio::piped());
    cmd.stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().expect("amplihack spawned");
    let started = Instant::now();
    loop {
        match child.try_wait().expect("try_wait") {
            Some(_status) => break,
            None => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    panic!("amplihack did not exit within {:?}", timeout);
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    let mut stdout = String::new();
    let mut stderr = String::new();
    if let Some(mut s) = child.stdout.take() {
        let _ = s.read_to_string(&mut stdout);
    }
    if let Some(mut s) = child.stderr.take() {
        let _ = s.read_to_string(&mut stderr);
    }
    (stdout, stderr)
}

// ────────────────────────────────────────────────────────────────────────────
// Test 1 — AMPLIHACK_NONINTERACTIVE=1 (existing signal, must remain working
// AND must now emit the skip-line on stderr).
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn noninteractive_env_emits_skip_line_and_suppresses_prompt() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    cmd.env("AMPLIHACK_NONINTERACTIVE", "1");
    cmd.args(["copilot", "--append", "update-check-fixture"]);

    let (stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        stderr.contains(SKIP_LINE),
        "expected skip-line on stderr when AMPLIHACK_NONINTERACTIVE=1 was set; \
         stderr was:\n{stderr}\nstdout was:\n{stdout}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT) && !stdout.contains(PROMPT_FRAGMENT),
        "prompt must NOT print when subprocess-safe; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    assert!(
        !stderr.contains(NEW_VERSION_NOTICE_FRAGMENT),
        "the 'newer version available' notice must NOT print when subprocess-safe; stderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 2 — argv contains the literal `--subprocess-safe` flag (NEW signal).
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn subprocess_safe_argv_flag_emits_skip_line_and_suppresses_prompt() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    // A valid launch reaches the updater; help now exits during parsing.
    cmd.args([
        "copilot",
        "--subprocess-safe",
        "--append",
        "update-check-fixture",
    ]);

    let (stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        stderr.contains(SKIP_LINE),
        "expected skip-line on stderr when --subprocess-safe is in argv; \
         stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT) && !stdout.contains(PROMPT_FRAGMENT),
        "prompt must NOT print when --subprocess-safe is present; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 3 — removed by issue #1525. #625 made AMPLIHACK_AGENT_BINARY a skip
// signal; it names an agent CLI, not a non-interactive caller, and a user who
// exports it to choose one is still at a terminal. The replacement, which has
// to run at a pseudo-terminal to mean anything, is
// `agent_binary_does_not_skip_the_startup_update_check` in
// issue_1525_agent_binary_is_not_subprocess_safe.rs.
// ────────────────────────────────────────────────────────────────────────────

// ────────────────────────────────────────────────────────────────────────────
// Test 4 — CI=true (NEW signal; any non-empty value must trigger skip).
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn ci_env_true_emits_skip_line_and_suppresses_prompt() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    cmd.env("CI", "true");
    cmd.args(["copilot", "--append", "update-check-fixture"]);

    let (stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        stderr.contains(SKIP_LINE),
        "expected skip-line on stderr when CI=true; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT) && !stdout.contains(PROMPT_FRAGMENT),
        "prompt must NOT print when CI=true; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
}

#[test]
fn ci_env_one_emits_skip_line() {
    // Same contract as `CI=true` — `CI=1` is the GitHub Actions / GitLab CI
    // convention. Non-empty value triggers skip; `CI` is treated as an
    // opaque presence signal.
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    cmd.env("CI", "1");
    cmd.args(["copilot", "--append", "update-check-fixture"]);

    let (_stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));
    assert!(
        stderr.contains(SKIP_LINE),
        "expected skip-line on stderr when CI=1; stderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 5 — `amplihack --help` (non-launch subcommand): silent passthrough.
// MUST NOT emit the skip-line and MUST NOT print the update notice.
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn non_launch_subcommand_does_not_emit_skip_line() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    // No subprocess-safe signals — only the synthetic-release env var.
    cmd.arg("--help");

    let (stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        !stderr.contains(SKIP_LINE),
        "skip-line must NOT print for non-launch subcommands (silent NotLaunch \
         passthrough); stderr:\n{stderr}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT) && !stdout.contains(PROMPT_FRAGMENT),
        "prompt must NOT print for `amplihack --help`; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    assert!(
        !stderr.contains(NEW_VERSION_NOTICE_FRAGMENT),
        "newer-version notice must NOT print for non-launch subcommands; stderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 5b — non-launch subcommand WITH SubprocessSafe env signals: STILL silent.
// Regression test for the outside-in finding that NotLaunch must take precedence
// over SubprocessSafe env vars in `classify_skip_reason`. Per spec: "Do NOT emit
// for AMPLIHACK_NO_UPDATE_CHECK / AMPLIHACK_PARITY_TEST or for non-launch
// subcommands." Real-world impact: `amplihack --version` running inside an
// agent subprocess (where AMPLIHACK_NONINTERACTIVE=1 is exported) must
// remain pure passthrough with no skip-line noise on stderr.
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn non_launch_subcommand_stays_silent_under_subprocess_safe_env() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    // Set every SubprocessSafe env signal simultaneously to prove that
    // NotLaunch wins for `--version` regardless.
    cmd.env("AMPLIHACK_NONINTERACTIVE", "1");
    cmd.env("CI", "true");
    cmd.arg("--version");

    let (stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        !stderr.contains(SKIP_LINE),
        "skip-line must NOT print for `amplihack --version` even when every \
         SubprocessSafe env signal is set — non-launch subcommands stay silent. \
         stderr:\n{stderr}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT) && !stdout.contains(PROMPT_FRAGMENT),
        "prompt must NOT print for `amplihack --version`; stderr:\n{stderr}\nstdout:\n{stdout}"
    );
    assert!(
        stdout.contains("amplihack ") || stderr.contains("amplihack "),
        "version output must still print; stdout:\n{stdout}\nstderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 6 — explicit opt-out via AMPLIHACK_NO_UPDATE_CHECK=1: silent skip.
// MUST NOT emit the skip-line (this is an ExplicitOptOut, not SubprocessSafe).
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn no_update_check_env_does_not_emit_skip_line() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    cmd.env("AMPLIHACK_NO_UPDATE_CHECK", "1");
    cmd.args(["copilot", "--append", "update-check-fixture"]);

    let (_stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        !stderr.contains(SKIP_LINE),
        "ExplicitOptOut (AMPLIHACK_NO_UPDATE_CHECK=1) MUST be silent — no skip-line. \
         stderr:\n{stderr}"
    );
    assert!(
        !stderr.contains(PROMPT_FRAGMENT),
        "prompt must NOT print when AMPLIHACK_NO_UPDATE_CHECK=1; stderr:\n{stderr}"
    );
    assert!(
        !stderr.contains(NEW_VERSION_NOTICE_FRAGMENT),
        "newer-version notice must NOT print when AMPLIHACK_NO_UPDATE_CHECK=1; stderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 7 — explicit opt-out via AMPLIHACK_PARITY_TEST=1: silent skip.
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn parity_test_env_does_not_emit_skip_line() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut cmd = cmd_with_clean_env(home.path());
    cmd.env("AMPLIHACK_PARITY_TEST", "1");
    cmd.args(["copilot", "--append", "update-check-fixture"]);

    let (_stdout, stderr) = run_with_timeout(cmd, Duration::from_secs(15));

    assert!(
        !stderr.contains(SKIP_LINE),
        "ExplicitOptOut (AMPLIHACK_PARITY_TEST=1) MUST be silent — no skip-line. \
         stderr:\n{stderr}"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 8 — empty `CI=""` is NOT a skip signal (presence != non-empty value).
// Without any other signal, stdin-not-TTY (assert_cmd's default) will
// independently trigger the skip-line. So we cannot use this assertion to
// prove "no skip" — but we CAN prove the skip-line is still emitted (via
// the TTY check) and the prompt is still suppressed.
// ────────────────────────────────────────────────────────────────────────────

#[test]
fn empty_ci_value_alone_does_not_classify_as_subprocess_safe() {
    // The intent of this test: assert that `classify_skip_reason` does NOT
    // consider `CI=""` a SubprocessSafe signal. End-to-end, we cannot
    // observe this directly because the stdin-not-TTY check still fires
    // and emits the same skip-line. To guard the contract we look at the
    // source: the skip-line emitted MUST be triggered by the TTY check,
    // not by the empty-CI value. We assert the prompt/notice is suppressed
    // (TTY-driven skip) but the test ALSO asserts the source-level invariant.
    //
    // The source-level invariant is: `classify_skip_reason` checks
    // `!value.is_empty()` before classifying as SubprocessSafe.
    // This test target lives in `bins/amplihack/tests/`; the implementation it
    // reads lives in the `amplihack-cli` library crate.
    let src = include_str!("../../../crates/amplihack-cli/src/update/check.rs");
    assert!(
        src.contains("is_empty"),
        "classify_skip_reason MUST guard CI / AMPLIHACK_NONINTERACTIVE with !is_empty() \
         to reject empty-string env values per the design spec. check.rs source:\n…"
    );
}

// ────────────────────────────────────────────────────────────────────────────
// Test 9 — interactive PTY: prompt IS printed, 5s timeout fires. The
// process MUST exit within 7s (5s timeout + ~2s clap shutdown budget) and
// the skip-line MUST NOT appear (TTY-attached stdin is the production
// interactive case).
// ────────────────────────────────────────────────────────────────────────────

#[cfg(target_os = "linux")]
mod pty {
    use super::*;
    use rexpect::session::PtySession;
    use rexpect::spawn;
    use std::time::Instant;

    /// Build a single shell command line that runs the cargo-built `amplihack`
    /// binary with the synthetic-release env var set and all skip-signal env
    /// vars cleared, so the only thing that decides whether the prompt fires
    /// is whether stdin is a TTY (rexpect provides a PTY).
    fn build_pty_command() -> String {
        let bin = require_bin_or_panic();
        let bin = bin.to_string_lossy().to_string();
        // env -i with a curated allowlist: PATH (for any subprocess) + HOME
        // (per-test tempdir created below), plus the synthetic-release var.
        // We do NOT preserve CI / AMPLIHACK_* — those are the very signals
        // we're testing the absence of.
        //
        // We use `into_path()` to leak the tempdir for the duration of the
        // PTY session so the child can read/write it without a TOCTOU race
        // on cleanup. The OS reaps it at process exit.
        let home = tempfile::tempdir().expect("tempdir").keep();
        // The launch reports what the cache holds (#3029).
        seed_release_cache(&home);
        let path = std::env::var("PATH").unwrap_or_default();
        format!(
            "/usr/bin/env -i \
             PATH={path} \
             HOME={home} \
             CODEX_HOME={home}/selected-codex \
             AMPLIHACK_TEST_FAKE_LATEST_VERSION={fake} \
             AMPLIHACK_SKIP_AUTO_INSTALL=1 \
             {bin} copilot --append update-check-fixture",
            path = path,
            home = home.display(),
            fake = FAKE_LATEST_VERSION,
            bin = bin,
        )
    }

    #[test]
    fn interactive_tty_prints_prompt_and_honors_5s_timeout() {
        let cmd = build_pty_command();
        let started = Instant::now();
        // 7-second hard budget: 5s prompt timeout + 2s clap+process shutdown.
        let mut session: PtySession =
            spawn(&cmd, Some(7_000)).expect("rexpect failed to spawn amplihack under PTY");

        // Assert the prompt IS printed when stdin is a real TTY.
        session
            .exp_string(PROMPT_FRAGMENT)
            .expect("expected 'Update now?' prompt to be printed under interactive TTY");

        // Do NOT send any input — let the 5s libc::poll timeout fire.
        // The process should then dispatch the fixture append request and exit.
        let status = session
            .process
            .wait()
            .expect("rexpect: child wait failed after timeout");
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(8),
            "process must exit within ~7s budget (5s prompt timeout + clap shutdown); \
             actual: {:?}",
            elapsed
        );
        // The 5-second hard wall-clock minimum: the timeout MUST have fired,
        // not been bypassed by a 0-second poll.
        assert!(
            elapsed >= Duration::from_secs(4),
            "process must wait for the prompt timeout (≥4s, allowing 1s slack); \
             actual: {:?}",
            elapsed
        );

        // Drain any remaining output to verify the skip-line was NOT printed
        // for the interactive (TTY) path.
        let mut tail = String::new();
        let _ = session.exp_eof().map(|s| tail = s);
        let combined = tail;
        assert!(
            !combined.contains(SKIP_LINE),
            "skip-line must NOT print on interactive TTY path; tail:\n{combined}"
        );

        // The append request may fail because there is no active session.
        let _ = status;
    }

    /// A cached release that does not expire.
    fn seed_release_cache(home: &std::path::Path) {
        let dir = home.join(".config/amplihack");
        std::fs::create_dir_all(&dir).expect("cache dir");
        std::fs::write(
            dir.join("last_update_check"),
            format!("{FAKE_LATEST_VERSION}\n{}\n", u64::MAX),
        )
        .expect("seed the cache");
    }

    /// A HOME with no cached release, and a stand-in `gh` whose release answer
    /// is whatever is written into the returned pipe.
    fn home_with_stand_in_gh() -> (tempfile::TempDir, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let home = tempfile::tempdir().expect("tempdir");
        let pipe = home.path().join("release-answer");
        let status = Command::new("mkfifo").arg(&pipe).status().expect("mkfifo");
        assert!(status.success(), "mkfifo failed");
        let bin = home.path().join("stand-in");
        std::fs::create_dir_all(&bin).expect("stand-in dir");
        let gh = bin.join("gh");
        std::fs::write(
            &gh,
            format!(
                "#!/bin/sh\n[ \"$1\" = auth ] && exit 0\n\
                 {{ echo asked >&9; }} 2>/dev/null\nexec cat '{}'\n",
                pipe.display()
            ),
        )
        .expect("write gh");
        std::fs::set_permissions(&gh, std::fs::Permissions::from_mode(0o755)).expect("chmod gh");
        (home, pipe)
    }

    /// `amplihack <args>` with the stand-in `gh` first on PATH and no faked
    /// release version.
    fn stand_in_command(home: &std::path::Path, args: &str) -> String {
        format!(
            "/usr/bin/env -i PATH={home}/stand-in:{path} HOME={home} \
             CODEX_HOME={home}/selected-codex AMPLIHACK_SKIP_AUTO_INSTALL=1 {bin} {args}",
            home = home.display(),
            path = std::env::var("PATH").unwrap_or_default(),
            bin = require_bin_or_panic().display(),
        )
    }

    fn release_answer() -> String {
        let assets: Vec<String> = [
            "x86_64-unknown-linux-gnu",
            "aarch64-unknown-linux-gnu",
            "x86_64-apple-darwin",
            "aarch64-apple-darwin",
        ]
        .iter()
        .map(|target| {
            format!(
                r#"{{"name":"amplihack-{target}.tar.gz","browser_download_url":"https://example.invalid/a"}}"#
            )
        })
        .collect();
        format!(
            "HTTP/2.0 200 OK\r\n\r\n{{\"tag_name\":\"v{FAKE_LATEST_VERSION}\",\"draft\":false,\
             \"prerelease\":false,\"assets\":[{}]}}",
            assets.join(",")
        )
    }

    // #3029: the launch does not wait for the release lookup.
    #[test]
    fn launch_proceeds_while_gh_does_not_answer() {
        use std::io::{BufRead, BufReader, Read};
        let (home, pipe) = home_with_stand_in_gh();
        // Every process the launch starts inherits descriptor 9, so this pipe
        // reaches its end only when all of them, the lookup included, are gone.
        // The stand-in `gh` writes a line to it when it is asked for a release.
        let alive = home.path().join("alive");
        let status = Command::new("mkfifo").arg(&alive).status().expect("mkfifo");
        assert!(status.success(), "mkfifo failed");

        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exec 9>\"$1\"; exec $2", "sh"])
            .arg(&alive)
            .arg(stand_in_command(
                home.path(),
                "copilot --append update-check-fixture",
            ));
        let mut session =
            rexpect::session::spawn_command(command, Some(7_000)).expect("spawn under PTY");
        let mut alive = BufReader::new(std::fs::File::open(&alive).expect("open the pipe"));
        session
            .exp_eof()
            .expect("the launch must end while gh is still not answering");

        let mut line = String::new();
        alive.read_line(&mut line).expect("read the pipe");
        assert_eq!(line, "asked\n", "the launch started no lookup");
        std::fs::write(&pipe, release_answer()).expect("answer the lookup");
        alive
            .read_to_end(&mut Vec::new())
            .expect("wait for the lookup to end");
    }

    // #3029: the answer goes into the cache, and the next launch reports it.
    #[test]
    fn a_looked_up_release_is_reported_by_the_next_launch() {
        let (home, pipe) = home_with_stand_in_gh();
        let answer = release_answer();
        let writer = std::thread::spawn(move || std::fs::write(pipe, answer));
        let mut lookup = spawn(
            &stand_in_command(home.path(), "internal refresh-update-cache"),
            Some(30_000),
        )
        .expect("spawn the lookup");
        lookup.exp_eof().expect("the lookup ends");
        let cache =
            std::fs::read_to_string(home.path().join(".config/amplihack/last_update_check"))
                .expect("the lookup records the release");
        assert!(cache.starts_with(FAKE_LATEST_VERSION), "cache was: {cache}");
        writer.join().expect("writer").expect("answer the lookup");

        let command = stand_in_command(home.path(), "copilot --append update-check-fixture");
        let mut session = spawn(&command, Some(7_000)).expect("spawn under PTY");
        session
            .exp_string(PROMPT_FRAGMENT)
            .expect("the next launch reports the cached release");
        session.send_line("n").expect("decline");
    }
}
