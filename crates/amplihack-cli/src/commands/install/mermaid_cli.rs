//! Best-effort install of the mermaid CLI (`mmdc`, npm package
//! `@mermaid-js/mermaid-cli`) during `amplihack install` (issue #828).
//!
//! The `pr-guide` skill renders mermaid diagrams to images locally with `mmdc`
//! for Azure DevOps targets that do not render mermaid natively. Without
//! `mmdc`, such diagrams stay as fenced source, and no diagram text is sent
//! to any outside site. `mmdc` pulls in puppeteer + a headless Chromium download
//! (hundreds of MB) and requires Node/npm, which may be absent or restricted
//! in many environments.
//!
//! Per the install-completeness invariant in
//! `amplifier-bundle/context/PHILOSOPHY.md`, `amplihack install` must fail
//! loudly ONLY for REQUIRED components. mmdc is NOT required, so this phase is
//! strictly best-effort: every failure path warns-and-continues, and
//! [`ensure_mermaid_cli`] ALWAYS returns `Ok`. It must never abort the
//! overall install.
//!
//! Behavior:
//! 0. An implicit re-stage → `SkippedImplicitRestage`, with no probe and no
//!    npm (issue #3637).
//! 1. If `AMPLIHACK_SKIP_MMDC` is set (any non-empty value) → `SkippedByEnv`.
//! 2. If `mmdc --version` succeeds (already on PATH) → `AlreadyPresent`.
//! 3. If `npm --version` fails (npm absent) → `SkippedNoNpm` (informative,
//!    not an error).
//! 4. Otherwise run `npm install -g @mermaid-js/mermaid-cli`; on failure
//!    warn-and-continue → `Failed`.
//! 5. Re-probe `mmdc`. Present → `Installed`. Still absent (e.g. npm prefix
//!    not on PATH) → warn-and-continue → `Failed`.

use super::InstallMode;
use crate::util::run_with_timeout;
use anyhow::Result;
use std::process::{Command, Stdio};
use std::time::Duration;

/// The scoped npm package that provides the `mmdc` binary. Hardcoded exactly;
/// never constructed from env/config/user input (no command-injection surface).
const MERMAID_CLI_PACKAGE: &str = "@mermaid-js/mermaid-cli";
const VERSION_PROBE_TIMEOUT: Duration = Duration::from_millis(500);
const NPM_INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

/// User-facing line shown when mmdc could not be provisioned. Shared by the
/// `Failed` and the defense-in-depth `Err(_)` arms in `mod.rs` so the message
/// stays in one place. It names no outside site: without `mmdc`, pr-guide
/// keeps diagrams as source on Azure DevOps targets that do not render them.
pub(super) const FALLBACK_NOTICE: &str = "  ⚠️  mermaid CLI not installed; pr-guide will keep Azure DevOps diagrams as mermaid source where they do not render natively";

/// User-facing line shown when npm is absent, so mmdc is not installed.
pub(super) const NO_NPM_NOTICE: &str = "  ℹ npm not available; skipping mermaid CLI install (pr-guide will keep Azure DevOps diagrams as mermaid source where they do not render natively)";

/// The status line `amplihack install` prints for `outcome`. `None` for an
/// implicit re-stage, which prints nothing.
pub(super) fn notice(outcome: Outcome) -> Option<&'static str> {
    match outcome {
        Outcome::AlreadyPresent => Some("  ✓ mermaid CLI (mmdc) already installed; skipping"),
        Outcome::Installed => Some("  ✅ mermaid CLI (mmdc) installed for local diagram rendering"),
        Outcome::SkippedByEnv => Some("  ℹ AMPLIHACK_SKIP_MMDC set; skipping mermaid CLI install"),
        Outcome::SkippedNoNpm => Some(NO_NPM_NOTICE),
        Outcome::SkippedImplicitRestage => None,
        Outcome::Failed => Some(FALLBACK_NOTICE),
    }
}

/// What [`ensure_mermaid_cli`] did. Lets the caller pretty-print a one-line
/// user-facing status banner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Outcome {
    /// `mmdc` was already discoverable on PATH at probe time → skipped.
    AlreadyPresent,
    /// `npm install -g @mermaid-js/mermaid-cli` succeeded and the re-probe
    /// found `mmdc` on PATH.
    Installed,
    /// `AMPLIHACK_SKIP_MMDC` was set (any non-empty value) → opted out.
    SkippedByEnv,
    /// `npm` was not available → skipped with an informative message.
    SkippedNoNpm,
    /// An implicit re-stage (startup self-heal or the launch bootstrap)
    /// never provisions the mermaid CLI; `amplihack install` does.
    SkippedImplicitRestage,
    /// `npm install` was attempted but failed (network/permission/Chromium
    /// download), or it reported success yet `mmdc` is still not on PATH.
    /// Best-effort: warned and continued.
    Failed,
}

/// Probe a binary by running `<bin> --version`. Returns `true` only if the
/// command spawned and exited successfully. Any spawn error (binary absent on
/// PATH) or non-zero exit yields `false`. We only need the exit status, so the
/// child's stdout/stderr are discarded via `Stdio::null()` — this both keeps
/// the install console quiet and avoids allocating/reading capture pipes.
/// `configure` runs last, just before the spawn; production passes a no-op.
///
/// The time limit is a parameter, so a test whose subject is not the limit
/// can allow a loaded host more time. Production passes
/// [`VERSION_PROBE_TIMEOUT`] (see [`ensure_mermaid_cli`]).
fn version_probe_succeeds_within(
    bin: &str,
    configure: &dyn Fn(&mut Command),
    timeout: Duration,
) -> bool {
    let mut cmd = Command::new(bin);
    amplihack_utils::litellm_proxy::scrub_inference_environment(&mut cmd);
    cmd.arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    configure(&mut cmd);
    run_with_timeout(cmd, timeout)
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Ensure the mermaid CLI (`mmdc`) is available, best-effort. Always returns
/// `Ok` — a missing/broken mmdc must never block `amplihack install`. See the
/// module docs for the full decision flow.
pub(super) fn ensure_mermaid_cli(mode: InstallMode) -> Result<Outcome> {
    ensure_mermaid_cli_for(mode, &|_| {}, VERSION_PROBE_TIMEOUT)
}

/// [`ensure_mermaid_cli_with`] for an install of `mode`.
///
/// An implicit re-stage starts no probe and no `npm install` (issue #3637).
/// It runs on the startup path of any command, with that command's stdout
/// and stderr. `npm install -g` there could take up to
/// [`NPM_INSTALL_TIMEOUT`] before the command did its own work, wrote to the
/// host's one global npm prefix, and handed the caller's pipes to `npm` and
/// every process it started.
///
/// What #3637 shows is the delay: a forced first `harness-wait` that took
/// this path armed only after 302 s, which matches the slow failing runs.
/// The skip rests on that and on the cost above. It is not shown to cause
/// the exit 101 failures also recorded in #3637; their cause is not
/// established, and the test fixture now prints the child's stderr tail so
/// that the next such failure reports it. Only `amplihack install` and `amplihack update`
/// provision the mermaid CLI; `update` does so through the
/// `amplihack install --force-refresh` child it starts after a binary swap
/// (`update::check::build_install_command`), which runs in explicit mode. A
/// host that upgrades only through startup self-heal no longer receives
/// `mmdc` from that re-stage.
pub(super) fn ensure_mermaid_cli_for(
    mode: InstallMode,
    configure: &dyn Fn(&mut Command),
    probe_limit: Duration,
) -> Result<Outcome> {
    match mode {
        InstallMode::Implicit => Ok(Outcome::SkippedImplicitRestage),
        InstallMode::Explicit => ensure_mermaid_cli_with(configure, probe_limit),
    }
}

/// [`ensure_mermaid_cli`] with `configure` applied to every child (both
/// probes, the install and the re-probe) just before it is spawned, and with
/// the limit on each version probe as `probe_limit`. Tests use `configure` to
/// give each child its own PATH and HOME (issue #1765).
///
/// The limit is a parameter for the reason [`version_probe_succeeds_within`]
/// has one (issues #1973, #2931): a test of the decision flow starts stub
/// executables it has just written, and the first start of a new executable
/// can take longer than the 500 ms the product allows (measured on macOS at
/// 0.5 to 6.4 s while the suite runs, issue #2970). Such a test passes a
/// limit no loaded host reaches, so its result depends on what the stubs
/// answer and not on how soon. [`ensure_mermaid_cli_for`] is the only caller
/// outside tests; it calls this for an explicit install, and
/// [`ensure_mermaid_cli`] passes it [`VERSION_PROBE_TIMEOUT`].
pub(super) fn ensure_mermaid_cli_with(
    configure: &dyn Fn(&mut Command),
    probe_limit: Duration,
) -> Result<Outcome> {
    // (1) Opt-out: any non-empty value disables the attempt entirely, taking
    // precedence over every probe (for minimal/offline environments).
    let skip = std::env::var_os("AMPLIHACK_SKIP_MMDC")
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    if skip {
        return Ok(Outcome::SkippedByEnv);
    }

    // (2) Preflight: already installed? Skip without touching npm.
    if version_probe_succeeds_within("mmdc", configure, probe_limit) {
        return Ok(Outcome::AlreadyPresent);
    }

    // (3) Preflight: npm available? If not, skip (not an error).
    if !version_probe_succeeds_within("npm", configure, probe_limit) {
        return Ok(Outcome::SkippedNoNpm);
    }

    // (4) Install. Arg-vector form only (no shell): prevents injection. No
    // sudo / no privilege escalation; bounded so a wedged npm/Chromium download
    // cannot hang install indefinitely.
    let mut install_cmd = Command::new("npm");
    amplihack_utils::litellm_proxy::scrub_inference_environment(&mut install_cmd);
    install_cmd.args(["install", "-g", MERMAID_CLI_PACKAGE]);
    configure(&mut install_cmd);
    let install_result = run_with_timeout(install_cmd, NPM_INSTALL_TIMEOUT);

    match install_result {
        Ok(status) if status.success() => {
            // (5) Re-probe: npm may have succeeded but placed mmdc in a prefix
            // that isn't on PATH. Don't claim success unless mmdc is reachable.
            if version_probe_succeeds_within("mmdc", configure, probe_limit) {
                Ok(Outcome::Installed)
            } else {
                tracing::warn!(
                    "npm install -g {MERMAID_CLI_PACKAGE} reported success but mmdc is \
                     still not on PATH (npm global prefix may not be on PATH)"
                );
                Ok(Outcome::Failed)
            }
        }
        Ok(status) => {
            tracing::warn!(
                code = status.code(),
                "npm install -g {MERMAID_CLI_PACKAGE} exited non-zero"
            );
            Ok(Outcome::Failed)
        }
        Err(err) => {
            tracing::warn!(%err, "npm install -g {MERMAID_CLI_PACKAGE} failed or timed out");
            Ok(Outcome::Failed)
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg_attr(not(target_os = "linux"), allow(unused_imports))] // the tests are Linux only
    use super::*;
    #[cfg(target_os = "linux")]
    use crate::commands::profile::ROOT_ENV;
    #[cfg(target_os = "linux")]
    use std::path::{Path, PathBuf};

    #[cfg(target_os = "linux")]
    fn write_fake(dir: &Path, name: &str, script: &str) -> PathBuf {
        let path = dir.join(name);
        crate::test_support::write_executable(&path, script);
        path
    }

    /// `path` in single quotes for a `/bin/sh` script.
    #[cfg(target_os = "linux")]
    fn sh_quoted(path: &Path) -> String {
        let text = path.to_str().expect("temporary paths are UTF-8");
        assert!(
            !text.contains(['\'', '\n']),
            "cannot single-quote {text:?} for /bin/sh"
        );
        format!("'{text}'")
    }

    /// Issue #1765: the fake runs far longer than the bound, so a pass means
    /// the timeout fired, and the bound is loose enough that a loaded host
    /// cannot fail it. Nothing is changed in the process environment.
    #[cfg(target_os = "linux")]
    #[test]
    fn version_probe_is_bounded_for_hanging_binaries() {
        let temp = tempfile::tempdir().unwrap();
        let fake_bin = write_fake(temp.path(), "mmdc", "#!/bin/sh\nexec /bin/sleep 60\n");

        let started = std::time::Instant::now();
        let result = version_probe_succeeds_within(
            fake_bin.to_str().unwrap(),
            &|cmd: &mut Command| {
                cmd.env("HOME", temp.path()).env_remove(ROOT_ENV);
            },
            VERSION_PROBE_TIMEOUT,
        );
        let elapsed = started.elapsed();

        assert!(
            elapsed < Duration::from_secs(30),
            "version probes must not hang on a stuck binary, elapsed {elapsed:?}"
        );
        assert!(!result, "timed-out version probes must fail closed");
    }

    /// Issue #1973: the timeout is a parameter of the probe, so a test whose
    /// subject is not the timeout can give a slow but finite binary all the
    /// time a loaded host needs. The fake runs longer than the production
    /// bound of 500 ms and must still pass.
    #[cfg(target_os = "linux")]
    #[test]
    fn version_probe_within_a_long_timeout_waits_for_a_slow_binary() {
        let temp = tempfile::tempdir().unwrap();
        let fake_bin = write_fake(temp.path(), "mmdc", "#!/bin/sh\n/bin/sleep 1\nexit 0\n");

        let result = version_probe_succeeds_within(
            fake_bin.to_str().unwrap(),
            &|cmd: &mut Command| {
                cmd.env("HOME", temp.path()).env_remove(ROOT_ENV);
            },
            Duration::from_secs(600),
        );

        assert!(result, "a slow fake that exits 0 must pass a 600 s probe");
    }

    /// Issue #1973: the parameterised probe still fails closed on a
    /// non-zero exit.
    #[cfg(target_os = "linux")]
    #[test]
    fn version_probe_within_fails_closed_on_a_failing_binary() {
        let temp = tempfile::tempdir().unwrap();
        let fake_bin = write_fake(temp.path(), "mmdc", "#!/bin/sh\nexit 1\n");

        let result = version_probe_succeeds_within(
            fake_bin.to_str().unwrap(),
            &|cmd: &mut Command| {
                cmd.env("HOME", temp.path()).env_remove(ROOT_ENV);
            },
            Duration::from_secs(600),
        );

        assert!(!result, "a fake that exits 1 must fail the probe");
    }

    /// Issue #1973: production keeps the 500 ms bound.
    #[test]
    fn the_production_version_probe_bound_is_unchanged() {
        assert_eq!(VERSION_PROBE_TIMEOUT, Duration::from_millis(500));
    }

    /// Issue #1765 (A2): the hook's environment reaches the probe's child.
    /// Kept apart from the timeout test, because a fake that is killed at the
    /// timeout may not have written anything yet. The second line proves the
    /// removal only when the test process has the variable set; the test
    /// does not set it, because tests must not change the process
    /// environment.
    #[cfg(target_os = "linux")]
    #[test]
    fn version_probe_child_gets_test_home_without_profile_root() {
        let temp = tempfile::tempdir().unwrap();
        let capture = temp.path().join("child-env");
        let fake_bin = write_fake(
            temp.path(),
            "mmdc",
            &format!(
                "#!/bin/sh\nif [ -n \"${{{ROOT_ENV}+x}}\" ]; then r=set; else r=unset; fi\nprintf '%s\\n%s\\n' \"$HOME\" \"$r\" > {}\nexit 0\n",
                sh_quoted(&capture)
            ),
        );

        // Issue #1973: the subject here is the child's environment, not the
        // time limit, so a loaded host gets the wait ceiling.
        let result = version_probe_succeeds_within(
            fake_bin.to_str().unwrap(),
            &|cmd: &mut Command| {
                cmd.env("HOME", temp.path()).env_remove(ROOT_ENV);
            },
            Duration::from_secs(600),
        );

        assert!(result, "a fake that exits 0 must pass the version probe");
        let captured = std::fs::read_to_string(&capture).expect("the fake records its environment");
        assert_eq!(
            captured.lines().collect::<Vec<_>>(),
            [temp.path().to_str().unwrap(), "unset"],
            "the probe's child must get the test HOME and no {ROOT_ENV}"
        );
    }
}
