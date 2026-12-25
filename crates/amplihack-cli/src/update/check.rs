use super::*;
use std::io::{self, IsTerminal, Write};
use std::time::Duration;

/// Outcome of the startup update check.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupUpdateOutcome {
    /// Continue with normal CLI execution.
    Continue,
    /// A self-update completed; main should exit immediately.
    ExitSuccess,
}

const STARTUP_UPDATE_PROMPT_TIMEOUT_SECS: u64 = 5;
const POST_UPDATE_INSTALL_TIMEOUT: Duration = Duration::from_secs(300);

/// The literal skip-line emitted to stderr when the version-check prompt is
/// suppressed by a subprocess-safe signal (env, argv flag, or non-TTY stdin).
///
/// This wording is part of the public contract for delegated agents that
/// grep for it as evidence the check ran-and-was-bypassed (vs. silently
/// hung). Rewording is a breaking change to that contract.
pub(super) const SUBPROCESS_SAFE_SKIP_LINE: &str =
    "amplihack: skipping update check (subprocess-safe / no TTY)";

/// The literal `--subprocess-safe` clap long flag, scanned for in argv before
/// clap parsing so the skip can fire before any update-check side effects.
const SUBPROCESS_SAFE_ARG: &str = "--subprocess-safe";

/// Why the startup update check was skipped, returned by [`classify_skip_reason`].
///
/// The variant determines whether [`maybe_print_update_notice_from_args`]
/// emits the [`SUBPROCESS_SAFE_SKIP_LINE`]:
///
/// * [`SkipReason::SubprocessSafe`] → emit the skip-line (visible bypass).
/// * [`SkipReason::ExplicitOptOut`] → silent (user explicitly opted out).
/// * [`SkipReason::NotLaunch`]      → silent passthrough (non-launch subcommand).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SkipReason {
    /// Subprocess-safe skip: `AMPLIHACK_NONINTERACTIVE` (non-empty) / `CI`
    /// (non-empty) / `--subprocess-safe` argv token. `AMPLIHACK_AGENT_BINARY`
    /// is not one (issue #1525). Non-TTY stdin is classified as
    /// SubprocessSafe at the entry point (not here, to keep
    /// `classify_skip_reason` pure on env+args for unit testability).
    SubprocessSafe,
    /// Explicit opt-out: AMPLIHACK_NO_UPDATE_CHECK=1 or AMPLIHACK_PARITY_TEST=1.
    /// User asked for no update activity at all — emit nothing.
    ExplicitOptOut,
    /// Not a recognized launch subcommand — silent passthrough preserves
    /// existing behavior for `amplihack --help`, `amplihack version`, etc.
    NotLaunch,
}

pub fn maybe_print_update_notice_from_args(args: &[OsString]) -> StartupUpdateOutcome {
    if supported_release_target().is_none() {
        return StartupUpdateOutcome::Continue;
    }

    // Pure env+args classification, then promote non-TTY stdin to
    // SubprocessSafe when no other signal fired. (TTY check is applied at
    // the entry point so `classify_skip_reason` stays I/O-free for tests.)
    let reason = classify_skip_reason(args)
        .or_else(|| (!io::stdin().is_terminal()).then_some(SkipReason::SubprocessSafe));

    match reason {
        Some(SkipReason::SubprocessSafe) => {
            // Visible bypass: tell delegated agents the check was suppressed.
            eprintln!("{SUBPROCESS_SAFE_SKIP_LINE}");
            StartupUpdateOutcome::Continue
        }
        Some(SkipReason::ExplicitOptOut | SkipReason::NotLaunch) => StartupUpdateOutcome::Continue,
        None => match maybe_print_update_notice() {
            Ok(outcome) => outcome,
            Err(error) => {
                tracing::debug!(?error, "startup update check skipped");
                StartupUpdateOutcome::Continue
            }
        },
    }
}

pub fn run_update(skip_install: bool) -> Result<()> {
    println!("amplihack update (current: v{CURRENT_VERSION})");

    let release = super::network::fetch_latest_release()?;
    if !is_newer(CURRENT_VERSION, &release.version)? {
        println!("Already at the latest version (v{CURRENT_VERSION}).");
        return Ok(());
    }

    println!(
        "New version available: v{} -> v{}",
        CURRENT_VERSION, release.version
    );
    let installed_exe = super::install::download_and_replace(&release)?;
    write_cache(&cache_path()?, &release.version)?;

    // Re-stage framework assets after binary swap (fix #249, #487, #683).
    // The new binary may depend on updated assets in amplifier-bundle.
    // Users can opt out with --skip-install (alias --no-install).
    //
    // Issue #683: We must NOT call `run_install` in-process — that would
    // execute the OLD binary's compiled-in code. Instead we spawn the NEW
    // binary as a subprocess so the freshly-installed code runs.
    super::post_install::run_post_update_install(skip_install, || {
        // Issue #1954 D6: `download_and_replace` released the install lock
        // when it returned. The child takes it itself; were it still held
        // here, the child would wait for this process forever.
        if crate::install_lock::held_by_current_thread() {
            bail!(
                "internal error: the install lock is still held before the post-update \
                 install starts; the install child would wait for it forever (#1954)"
            );
        }
        let cmd = build_install_command(&installed_exe);
        let status =
            crate::util::run_with_timeout(cmd, POST_UPDATE_INSTALL_TIMEOUT).with_context(|| {
                format!(
                    "failed to spawn post-update install subprocess {}",
                    installed_exe.display()
                )
            })?;
        if !status.success() {
            bail!(
                "post-update install subprocess {} exited with {status}",
                installed_exe.display()
            );
        }
        Ok(())
    })?;

    // Issue #1331: `download_and_replace` refreshed the copy it resolved. If another
    // `amplihack` is still on PATH at an older version, this host is not upgraded --
    // it is split, and a split host defeats the recursion guards silently, because
    // they only hold when every participant in a tree is the same build.
    super::path_verify::verify_all_path_copies(&release.version)?;
    Ok(())
}

fn maybe_print_update_notice() -> Result<StartupUpdateOutcome> {
    // NOTE: AMPLIHACK_NO_UPDATE_CHECK is intentionally NOT re-checked here.
    // The sole caller (`maybe_print_update_notice_from_args`) only invokes
    // this function when `classify_skip_reason` returned `None`, which
    // already guarantees that env var is unset / != "1" (it would have
    // produced `SkipReason::ExplicitOptOut` otherwise). Re-reading would
    // be a redundant syscall + String allocation on the hot startup path.
    // Issue #3029: the launch reads the cache and nothing else. An expired
    // cache is refreshed by another process, for the next launch to read.
    let cache_path = cache_path()?;
    let cached = read_cache(&cache_path);
    let expired = cached
        .as_ref()
        .is_none_or(|(_, at)| now_secs().saturating_sub(*at) >= UPDATE_CHECK_COOLDOWN_SECS);
    if expired && let Err(error) = start_release_lookup() {
        tracing::warn!(error = %format!("{error:#}"), "could not start the release lookup");
    }
    match cached {
        Some((version, _)) if is_newer(CURRENT_VERSION, &version)? => {
            maybe_prompt_for_startup_update(&version)
        }
        _ => Ok(StartupUpdateOutcome::Continue),
    }
}

/// Start `amplihack internal refresh-update-cache` and leave it running. It has
/// its own process group, so Ctrl-C in the session does not reach it, and none
/// of this process's standard streams.
fn start_release_lookup() -> Result<()> {
    let exe = std::env::current_exe().context("could not find the amplihack executable")?;
    let mut command = std::process::Command::new(exe);
    command
        .args(["internal", "refresh-update-cache"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    start_detached(&mut command).context("could not start the lookup")?;
    Ok(())
}

/// Start `command` and leave it running. Returns its process id, and the thread
/// that waits for it when there is one.
pub(super) fn start_detached(
    command: &mut std::process::Command,
) -> io::Result<(u32, Option<std::thread::JoinHandle<()>>)> {
    let mut child = command.spawn()?;
    let pid = child.id();
    // The launcher stays the parent for the whole session, so it waits for the
    // child. Without a thread the ended child stays until the launcher ends.
    let waiter = std::thread::Builder::new()
        .spawn(move || {
            let _ = child.wait();
        })
        .ok();
    Ok((pid, waiter))
}

/// Look the latest release up and record it in the cache (issue #3029). Nobody
/// watches the process the launch starts, so a failure is also written to
/// `last_update_check.log`, beside the cache.
pub fn refresh_release_cache() -> Result<()> {
    let cache_path = cache_path()?;
    let log = cache_path.with_extension("log");
    let result = super::network::fetch_latest_release()
        .and_then(|release| write_cache(&cache_path, &release.version));
    match &result {
        Ok(()) => {
            let _ = std::fs::remove_file(&log);
        }
        Err(error) => {
            if let Some(parent) = log.parent() {
                std::fs::create_dir_all(parent)?;
            }
            std::fs::write(&log, format!("{error:#}\n"))
                .with_context(|| format!("failed to write {}", log.display()))?;
        }
    }
    result
}

fn maybe_prompt_for_startup_update(latest: &str) -> Result<StartupUpdateOutcome> {
    print_update_notice(latest);
    let response = read_user_input_with_timeout(
        "Update now? [y/N] (5s timeout): ",
        Duration::from_secs(STARTUP_UPDATE_PROMPT_TIMEOUT_SECS),
    )?;
    if !wants_startup_update(response.as_deref()) {
        return Ok(StartupUpdateOutcome::Continue);
    }

    run_update(false)?;
    println!("✅ Update complete. Re-run amplihack to continue with the new version.");
    Ok(StartupUpdateOutcome::ExitSuccess)
}

fn wants_startup_update(response: Option<&str>) -> bool {
    matches!(
        response
            .map(str::trim)
            .unwrap_or_default()
            .to_ascii_lowercase()
            .as_str(),
        "y" | "yes"
    )
}

fn read_user_input_with_timeout(prompt: &str, timeout: Duration) -> Result<Option<String>> {
    #[cfg(not(unix))]
    {
        let _ = (prompt, timeout);
        return Ok(None);
    }

    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;

        if !io::stdin().is_terminal() {
            return Ok(None);
        }

        print!("{prompt}");
        io::stdout()
            .flush()
            .context("failed to flush update prompt")?;

        let fd = io::stdin().as_raw_fd();
        let mut pollfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout_ms = timeout.as_millis().min(i32::MAX as u128) as i32;
        let ready = unsafe { libc::poll(&mut pollfd, 1, timeout_ms) };
        if ready < 0 {
            return Err(io::Error::last_os_error()).context("failed waiting for update prompt");
        }
        if ready == 0 {
            println!();
            return Ok(None);
        }

        let mut response = String::new();
        io::stdin()
            .read_line(&mut response)
            .context("failed to read update prompt input")?;
        Ok(Some(response.trim().to_string()))
    }
}

/// Determine whether the update check should be skipped based on the subcommand
/// name string alone (without needing the full args slice).
///
/// Returns `true` (skip the check) when any signal recognized by
/// [`classify_skip_reason`] fires for an argv consisting of the binary name
/// followed by `subcommand`. This includes:
///
/// - `AMPLIHACK_NO_UPDATE_CHECK=1` / `AMPLIHACK_PARITY_TEST=1` (ExplicitOptOut)
/// - `AMPLIHACK_NONINTERACTIVE` / `CI` non-empty (SubprocessSafe)
/// - `subcommand` is not in `{launch, claude, copilot, codex, amplifier}`
///   (NotLaunch)
///
/// This function does NOT check stdin-TTY state; the binary entry point
/// ([`maybe_print_update_notice_from_args`]) handles that as part of its
/// SubprocessSafe classification.
pub fn should_skip_update_check_for_subcommand(subcommand: &str) -> bool {
    let args = [OsString::from("amplihack"), OsString::from(subcommand)];
    classify_skip_reason(&args).is_some()
}

#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn should_skip_update_check(args: &[OsString]) -> bool {
    classify_skip_reason(args).is_some()
}

/// Pure (env + argv) classification of why the startup update check should
/// be skipped, returning `None` when the check should proceed.
///
/// This function performs no I/O beyond reading process env vars and is the
/// canonical place to add new SubprocessSafe / ExplicitOptOut signals.
/// Callers wishing to additionally treat non-TTY stdin as SubprocessSafe
/// (the default at the binary entry point) MUST do that check themselves
/// — it is intentionally NOT inside this function so unit tests can exercise
/// classification deterministically without a fake-TTY harness.
///
/// Precedence (first match wins):
///   1. ExplicitOptOut: `AMPLIHACK_NO_UPDATE_CHECK=1` or
///      `AMPLIHACK_PARITY_TEST=1`. Silent — never emits the skip-line.
///   2. NotLaunch: `args[1]` is not in
///      `{launch, claude, copilot, codex, amplifier}`. Silent — the check
///      would never have fired for this subcommand, so there is nothing to
///      announce as "suppressed". This MUST take precedence over the
///      SubprocessSafe checks below: per spec, the skip-line is only emitted
///      when the invocation WOULD have triggered the check (recognized launch
///      subcommand) but a subprocess-safe signal suppressed it.
///   3. SubprocessSafe (env): `AMPLIHACK_NONINTERACTIVE` non-empty, or `CI`
///      non-empty. `AMPLIHACK_AGENT_BINARY` is not a signal (issue #1525): it
///      names which agent CLI to run, and a user who exports it to choose one
///      is still at an interactive terminal. Delegated launches keep a real
///      signal: `recipe run` sets `AMPLIHACK_NONINTERACTIVE=1` and pipes every
///      step's stdio, so the non-TTY check at the entry point fires too.
///   4. SubprocessSafe (argv): linear OsStr-equality scan of `args[1..]`
///      for the literal `--subprocess-safe` long flag.
///
/// `None` only when a recognized launch subcommand is invoked AND no other
/// signal fires.
pub(super) fn classify_skip_reason(args: &[OsString]) -> Option<SkipReason> {
    // (1) Explicit opt-out — silent.
    //
    // Use `var_os` (no UTF-8 validation, no String alloc on miss) and a
    // single OsStr equality check. Hot path: this fires for every CLI
    // invocation, and the typical case (env unset) avoids any allocation.
    if env_eq_str(NO_UPDATE_CHECK_ENV, "1") || env_eq_str("AMPLIHACK_PARITY_TEST", "1") {
        return Some(SkipReason::ExplicitOptOut);
    }

    // (2) NotLaunch: silent passthrough for non-launch subcommands.
    //
    // This MUST run before the SubprocessSafe checks — see precedence note in
    // the doc-comment above. For e.g. `amplihack --version` running inside an
    // agent subprocess (AMPLIHACK_NONINTERACTIVE=1), we want pure
    // passthrough with no extra stderr noise, since the update check was
    // never going to fire for `--version` regardless.
    let first_arg = args.get(1).and_then(|arg| arg.to_str());
    if !matches!(
        first_arg,
        Some("launch" | "claude" | "copilot" | "codex" | "gemini" | "amplifier")
    ) {
        return Some(SkipReason::NotLaunch);
    }

    // (3) SubprocessSafe via env — emit the skip-line.
    //
    // Each var is treated as an opaque presence signal: any non-empty value
    // triggers skip, and an empty one does not.
    //
    // Issue #1525: AMPLIHACK_AGENT_BINARY used to be one of these signals. It
    // names an agent CLI, and `resolve_subprocess_safe` in
    // commands/launch/command.rs no longer treats it as a subprocess signal
    // either, so the two places agree on what "subprocess-safe" means.
    if env_non_empty("AMPLIHACK_NONINTERACTIVE") {
        return Some(SkipReason::SubprocessSafe);
    }
    if env_non_empty("CI") {
        return Some(SkipReason::SubprocessSafe);
    }

    // (4) SubprocessSafe via argv: linear OsStr-equality scan for the
    // literal `--subprocess-safe` clap long flag. We scan pre-clap so the
    // skip can fire before any update I/O. Match must be by full equality
    // so e.g. `--subprocess-safe-foo` or `--no-subprocess-safe` do NOT count.
    let needle = std::ffi::OsStr::new(SUBPROCESS_SAFE_ARG);
    if args.iter().skip(1).any(|a| a.as_os_str() == needle) {
        return Some(SkipReason::SubprocessSafe);
    }

    None
}

/// Returns `true` when the named env var is set to a non-empty value.
/// Treats unset and empty-string identically (both → `false`).
fn env_non_empty(name: &str) -> bool {
    match std::env::var_os(name) {
        Some(v) => !v.is_empty(),
        None => false,
    }
}

/// Returns `true` when the named env var is set to a value that compares
/// byte-equal to `expected`. Uses `var_os` to avoid the UTF-8 validation +
/// `String` allocation that `std::env::var` performs (relevant on the
/// per-startup hot path of `classify_skip_reason`).
fn env_eq_str(name: &str, expected: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| v == std::ffi::OsStr::new(expected))
}

fn print_update_notice(latest: &str) {
    eprintln!(
        "\x1b[33mA newer version of amplihack is available (v{latest}). Run 'amplihack update' to upgrade.\x1b[0m"
    );
}

/// Build a `Command` that re-execs the newly installed binary with
/// `install --force-refresh` so the NEW binary's install code runs.
///
/// # Issue #683
/// After `download_and_replace` writes the new binary to disk, we must NOT
/// call `run_install` in-process (that runs OLD compiled-in code). Instead
/// we spawn the new binary as a subprocess.
///
/// The `installed_exe` path comes from `download_and_replace`'s return value
/// — never from `current_exe()`, which may resolve to a deleted inode after
/// atomic rename on Linux.
pub(super) fn build_install_command(installed_exe: &Path) -> std::process::Command {
    build_install_command_with_path(installed_exe, std::env::var_os("PATH"))
}

/// [`build_install_command`] with the parent PATH passed in rather than read
/// from the process, so tests need not set it (issue #1765).
pub(super) fn build_install_command_with_path(
    installed_exe: &Path,
    parent_path: Option<std::ffi::OsString>,
) -> std::process::Command {
    let parent_path = parent_path.unwrap_or_default();
    let mut cmd = std::process::Command::new(installed_exe);
    cmd.arg("install")
        .arg("--force-refresh")
        .env("AMPLIHACK_NO_UPDATE_CHECK", "1")
        .env("AMPLIHACK_NONINTERACTIVE", "1")
        .env("AMPLIHACK_POST_UPDATE_INSTALL", "1")
        .env("AMPLIHACK_REPAIR_ORIGINAL_PATH", &parent_path)
        .stdin(std::process::Stdio::inherit())
        .stdout(std::process::Stdio::inherit())
        .stderr(std::process::Stdio::inherit());
    if let Some(path) = repair_subprocess_path(installed_exe, &parent_path) {
        cmd.env("PATH", path);
    }
    cmd
}

fn repair_subprocess_path(
    installed_exe: &Path,
    existing: &std::ffi::OsStr,
) -> Option<std::ffi::OsString> {
    let user_bin = std::env::var_os("HOME")
        .map(|home| crate::path_conflicts::preferred_user_bin(Path::new(&home)))
        .or_else(|| installed_exe.parent().map(Path::to_path_buf))?;
    let mut paths = vec![user_bin.clone()];
    paths.extend(
        std::env::split_paths(existing)
            .filter(|path| !paths_equal(path, &user_bin))
            .collect::<Vec<_>>(),
    );
    std::env::join_paths(paths).ok()
}

fn paths_equal(left: &Path, right: &Path) -> bool {
    if left == right {
        return true;
    }
    match (left.canonicalize(), right.canonicalize()) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}
