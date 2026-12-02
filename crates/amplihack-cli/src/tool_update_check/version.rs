//! Version querying, sanitization, and npm subprocess execution.

use crate::util::{run_output_with_timeout, strip_ansi};
use std::collections::HashMap;
use std::process::Command;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

/// Subprocess timeout for each npm command.
const NPM_TIMEOUT: Duration = Duration::from_secs(3);

// `get_installed_version` (`npm list -g --depth=0 --json`) was removed by issue
// #1266 along with its JSON parser. It answered under npm's AMBIENT prefix —
// not the `--prefix` amplihack installs to, and not the binary it launches — so
// on any host where those differ it reported the version of a file nobody was
// going to run. That mismatch drove a full reinstall on every single launch,
// and it made the advisory update notice tell users to upgrade to a version
// they were already running. Both callers now read
// `amplihack_utils::launch_target::resolve(tool)`, which answers about the
// binary that will actually be executed. Do not reintroduce it.

/// Per-package memo of the registry answer, including a failed one.
///
/// Bounded by the number of npm-distributed tools.
static LATEST_VERSION_MEMO: LazyLock<Mutex<HashMap<String, Option<String>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Query the latest published version of an npm package from the registry.
///
/// Runs: `npm show <pkg> version`
/// Returns the first token on stdout as the version string.
///
/// Returns `None` if npm is unavailable, times out, or the package is unknown.
///
/// # Memoized
///
/// One launch asks twice — the advisory update notice, then
/// `bootstrap::latest_published_version` for the install decision — and each
/// ask is an `npm show` subprocess (measured: 410 ms warm on the dev VM, up to
/// the 3 s [`NPM_TIMEOUT`] on a slow registry). "What is the newest published
/// version" cannot meaningfully change inside one launch, so the second ask is
/// pure stall.
///
/// A `None` is memoized too, deliberately. The two callers must agree about a
/// failed query — one that says "unknown" while the other says "1.2.3" is the
/// class of disagreement issue #1266 exists to remove — and `decide_install`
/// already treats unknown as "never install", so a cached failure is the safe
/// direction as well as the fast one.
pub fn get_latest_version(pkg: &str) -> Option<String> {
    get_latest_version_with(pkg, &|_| {})
}

/// [`get_latest_version`] with `configure` applied to the `npm` command just
/// before it is spawned. Tests use it to set the child's PATH and HOME
/// (issue #1765). It shares the memo with [`get_latest_version`].
fn get_latest_version_with(pkg: &str, configure: &dyn Fn(&mut Command)) -> Option<String> {
    let mut memo = LATEST_VERSION_MEMO
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(memoized) = memo.get(pkg) {
        return memoized.clone();
    }
    // SEC-WS3: pkg is always a &'static str from npm_package_for_tool().
    // It is never a user-controlled runtime string.
    let latest = query_latest_version(pkg, configure);
    memo.insert(pkg.to_string(), latest.clone());
    latest
}

fn query_latest_version(pkg: &str, configure: &dyn Fn(&mut Command)) -> Option<String> {
    let output = run_npm_with_timeout(&["show", pkg, "version"], NPM_TIMEOUT, configure)?;
    let version = output.split_whitespace().next()?.to_string();
    if version.is_empty() {
        return None;
    }
    Some(version)
}

/// Strip all characters from `s` that are not safe for semver display.
///
/// Strips ANSI escape sequences, then applies an allowlist of `[a-zA-Z0-9.\-+]`.
/// Prevents terminal injection from a malicious npm registry response.
///
/// ```rust
/// # use amplihack_cli::tool_update_check::sanitize_version;
/// assert_eq!(sanitize_version("1.2.3"), "1.2.3");
/// assert_eq!(sanitize_version("\x1b[31m1.2.3\x1b[0m"), "1.2.3");
/// assert_eq!(sanitize_version("1.2.3\n"), "1.2.3");
/// ```
pub fn sanitize_version(s: &str) -> String {
    // Strip ANSI escape sequences first (ANSI codes contain alphanumeric chars
    // that would otherwise survive the allowlist filter and corrupt output).
    let stripped = strip_ansi(s);

    // Allowlist filter — keep only semver-safe characters: [a-zA-Z0-9.\-+]
    // Pre-allocate to the stripped length; result is always ≤ input length.
    let mut result = String::with_capacity(stripped.len());
    result.extend(
        stripped
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '+'),
    );
    result
}

/// Run `npm <args>` with a hard timeout, returning stdout on success.
///
/// Uses the shared child-killing timeout helper so a hung or malicious npm
/// binary on PATH cannot keep running after this function returns.
///
/// Returns `None` if:
/// - `npm` is not found on PATH
/// - The process does not complete within `timeout`
/// - The process exits with a non-zero status
/// - stdout is not valid UTF-8
///
/// `configure` is applied after the scrub and arguments, just before the
/// spawn. Production passes a no-op; tests use it to set the child's PATH
/// and HOME (issue #1765).
pub(super) fn run_npm_with_timeout(
    args: &[&str],
    timeout: Duration,
    configure: &dyn Fn(&mut Command),
) -> Option<String> {
    let mut cmd = Command::new("npm");
    amplihack_utils::litellm_proxy::scrub_inference_environment(&mut cmd);
    cmd.args(args);
    configure(&mut cmd);
    let output = run_output_with_timeout(cmd, timeout).ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    use crate::commands::profile::ROOT_ENV;
    #[cfg(unix)]
    use std::path::Path;

    /// Issue #1765: the fake `npm` is reached through the child's PATH alone,
    /// with a temporary HOME and no profile root; the process PATH and HOME
    /// are never changed.
    #[cfg(unix)]
    fn hermetic_npm(dir: &Path) -> impl Fn(&mut Command) + '_ {
        move |cmd: &mut Command| {
            cmd.env("PATH", dir).env("HOME", dir).env_remove(ROOT_ENV);
        }
    }

    #[cfg(unix)]
    #[test]
    fn npm_subprocess_does_not_inherit_gateway_configuration() {
        let _guard = crate::test_support::home_env_lock()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let fake_npm = temp.path().join("npm");
        std::fs::write(
            &fake_npm,
            "#!/bin/sh\n\
             if [ -n \"${AMPLIHACK_LITELLM_ENDPOINT-}\" ] || \
                [ -n \"${AMPLIHACK_LITELLM_API_KEY-}\" ] || \
                [ -n \"${AMPLIHACK_LITELLM_MODEL-}\" ] || \
                [ -n \"${ANTHROPIC_API_KEY-}\" ] || \
                [ -n \"${OPENAI_API_KEY-}\" ] || \
                [ -n \"${LITELLM_MASTER_KEY-}\" ]; then\n\
               exit 97\n\
             fi\n\
             printf '7.8.9\\n'\n",
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_npm).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&fake_npm, perms).unwrap();

        let names = [
            amplihack_utils::litellm_proxy::ENDPOINT_ENV,
            amplihack_utils::litellm_proxy::API_KEY_ENV,
            amplihack_utils::litellm_proxy::MODEL_ENV,
            "ANTHROPIC_API_KEY",
            "OPENAI_API_KEY",
            "LITELLM_MASTER_KEY",
        ];
        let previous = names.map(std::env::var_os);
        unsafe {
            std::env::set_var(names[0], "https://gateway.example.com");
            std::env::set_var(names[1], "gateway-secret");
            std::env::set_var(names[2], "gateway-model");
            std::env::set_var(names[3], "anthropic-secret");
            std::env::set_var(names[4], "openai-secret");
            std::env::set_var(names[5], "operator-secret");
        }

        // The subject is the child's environment, not the time limit (issue
        // #2931). The fake is a newly written script, and its first start
        // took 2.6 to 3.2 s on macOS in the full suite (issue #2970), which
        // straddles the product's 3 s. Ten minutes is a limit no loaded host
        // reaches; the fake answers at once, so nothing waits for it.
        let result = run_npm_with_timeout(
            &["show", "pkg", "version"],
            Duration::from_secs(600),
            &hermetic_npm(temp.path()),
        );

        unsafe {
            for (name, value) in names.into_iter().zip(previous) {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }

        assert_eq!(
            result.as_deref(),
            Some("7.8.9\n"),
            "the fake pre-launch npm fails if any gateway variable survives"
        );
    }

    /// The registry query keeps its three seconds. The tests above and below
    /// pass their own limits, so this is where the product's is pinned.
    #[test]
    fn the_production_npm_limit_is_unchanged() {
        assert_eq!(NPM_TIMEOUT, Duration::from_secs(3));
    }

    /// A timed-out `npm` returns no output, and neither the stand-in nor a
    /// process it started is left running (issues #1506 and #3559). The
    /// stand-in and its child block on a FIFO that only the test could
    /// release, so neither ends by itself. No step of the test waits on a
    /// clock.
    ///
    /// The stand-in is started with SIGTERM already ignored, which its child
    /// inherits, so the tree is still there to be walked through the whole
    /// grace period and can only be ended by SIGKILL. Each process reports
    /// on a second FIFO once it exists and again if the test ever releases
    /// it, and the test reads those reports until every process has exited. A pass
    /// shows that both processes existed and that the stop ended both.
    #[cfg(target_os = "linux")]
    #[test]
    fn run_npm_with_timeout_terminates_child_after_timeout() {
        use crate::test_support::release_fifo::{ReleaseFifo, StandInReports};
        let temp = tempfile::tempdir().unwrap();
        let fifo = ReleaseFifo::new(temp.path(), "release");
        let reports = StandInReports::new(temp.path(), "reports");
        crate::test_support::write_executable(
            &temp.path().join("npm"),
            &format!(
                concat!(
                    "#!/bin/sh\n",
                    "exec 3<>{fifo} 4>{reports}\n",
                    "echo ready >&4\n",
                    "( echo ready >&4; read -r _ <&3; echo released >&4 ) &\n",
                    "read -r _ <&3\n",
                    "echo released >&4\n",
                ),
                fifo = fifo.sh_word(),
                reports = reports.sh_word()
            ),
        );

        let hermetic = hermetic_npm(temp.path());
        let result = run_npm_with_timeout(
            &["--version"],
            Duration::from_millis(50),
            &|cmd: &mut Command| {
                hermetic(cmd);
                reports.pass_to(cmd);
            },
        );
        let returned_none = result.is_none();

        reports.assert_tree_was_stopped(&fifo, 2, "the timed-out npm stand-in or its child");
        assert!(returned_none, "a timed-out npm must return no output");
    }

    /// One launch asks the registry twice — the advisory notice, then the
    /// install decision. That is one `npm show` on the wall clock, not two.
    #[cfg(target_os = "linux")]
    #[test]
    fn get_latest_version_queries_the_registry_once_per_package() {
        let temp = tempfile::tempdir().unwrap();
        let ledger = temp.path().join("npm-calls");
        let ledger_text = ledger.to_str().expect("temporary paths are UTF-8");
        assert!(
            !ledger_text.contains(['\'', '\n']),
            "cannot single-quote {ledger_text:?} for /bin/sh"
        );
        let fake_npm = temp.path().join("npm");
        std::fs::write(
            &fake_npm,
            format!("#!/bin/sh\nprintf 'ran\\n' >> '{ledger_text}'\nprintf '7.7.7\\n'\n"),
        )
        .unwrap();
        let mut perms = std::fs::metadata(&fake_npm).unwrap().permissions();
        std::os::unix::fs::PermissionsExt::set_mode(&mut perms, 0o755);
        std::fs::set_permissions(&fake_npm, perms).unwrap();

        // A package name no other test uses, so the process-global memo starts
        // empty for it and this test leaves nothing behind for the others.
        let pkg = "@amplihack-test/memo-probe";
        let hook = hermetic_npm(temp.path());
        let first = get_latest_version_with(pkg, &hook);
        let second = get_latest_version_with(pkg, &hook);

        assert_eq!(first.as_deref(), Some("7.7.7"));
        assert_eq!(second, first, "the memo must return the same answer");
        let calls = std::fs::read_to_string(&ledger)
            .map(|text| text.lines().count())
            .unwrap_or(0);
        assert_eq!(
            calls, 1,
            "the second ask must be served from the memo — an `npm show` costs \
             up to the full 3 s timeout, and the answer cannot change inside \
             one launch"
        );
    }
}
