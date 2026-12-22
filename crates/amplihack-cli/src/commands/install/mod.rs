//! Native install and uninstall commands.

mod agy;
mod binary;
pub(crate) mod bundle_compat;
pub(crate) mod bundle_compat_cache;
mod bundle_manifest;
mod claude_commands;
mod claude_publication;
mod clone;
mod codex_plugin;
mod command_staging;
mod copilot_plugin;
mod directories;
mod fetch_backoff;
pub(crate) mod filesystem;
pub(crate) mod framework_source;
mod frontend_design;
pub(crate) mod hook_block;
mod hooks;
pub(crate) mod interactive;
mod launch_repair;
pub(crate) mod lists;
mod manifest;
mod mermaid_cli;
pub(crate) mod paths;
mod recipe_runner;
pub(crate) mod release_layout;
mod release_preflight;
mod settings;
mod stale_wrappers;
pub(crate) mod tag_fetch;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod types;
mod uninstall;
mod verification;
pub(crate) mod version_stamp;

#[cfg(all(test, unix))]
#[path = "tests/codex_alias_fixture.rs"]
mod codex_alias_fixture;
#[cfg(test)]
mod tests;

pub(crate) use binary::resolve_running_binary_source;
/// The hooks binary a local-model Codex home's pre-tool-use entry runs:
/// the deployed copy, as the ordinary install records it.
pub(crate) use binary::stable_hooks_binary;
use binary::{deploy_binaries_into, find_hooks_binary};
/// The same choice, with whether it is the deployed copy, and the build
/// directory test a local-model launch applies to a fallback.
pub(crate) use binary::{looks_like_build_artifact, stable_hooks_binary_with_origin};
#[cfg(test)]
use bundle_compat::validate_framework_bundle_compatibility;
use clone::{FrameworkRootQuery, find_bundled_framework_root};
use directories::*;
use filesystem::{all_rel_dirs, get_all_files_and_dirs};
use manifest::{manifest_path, write_manifest};
use paths::*;
/// Issue #2589: the dangerous-command deny entries, for every writer of a
/// Claude `settings.json` outside this module (the profile seeding).
///
/// The function holds no install-specific logic and belongs in
/// `policy::claude`; this re-export is what makes profile management depend
/// on the install module. Moved in issue #2751.
pub(crate) use settings::apply_deny_policy;
use settings::*;
#[cfg(test)]
pub(in crate::commands) use types::SourceLayout as SourceLayoutForTest;
use types::*;
#[cfg(test)]
pub(crate) use uninstall::remove_hook_registrations;
pub use uninstall::run_uninstall;

/// Test-only view of [`types::essential_files`].
///
/// Exists so `launch::tests_system_prompt_append` can assert that the
/// system-prompt fragment is NOT listed — adding it there is what armed a
/// cwd-sourced restage on every install (see `types::essential_files`), and a
/// ratchet in the module that consumes the fragment is the one place a future
/// edit would actually look. The per-install contract file written at launch
/// for `--append-system-prompt-file` (issue #2030) is not listed either.
#[cfg(test)]
pub(in crate::commands) fn essential_files_for_test(
    layout: types::SourceLayout,
) -> &'static [&'static str] {
    types::essential_files(layout)
}
use verification::verify_install_completeness;

use anyhow::{Context, Result, bail};
use std::fs;
use std::path::{Path, PathBuf};

/// Who asked for an install (issue #1526).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum InstallMode {
    /// `amplihack install` or `amplihack update`: replaces the binaries in
    /// `~/.local/bin` whatever their version, and merges hooks into
    /// settings.json. A deliberate downgrade goes through here.
    Explicit,
    /// A re-stage started by startup self-heal or the launch bootstrap. It
    /// never writes settings.json, and replaces an installed binary only when
    /// this build is strictly newer than the install stamp.
    Implicit,
}

/// The `statusLine` command a settings write into `~/.claude` adds, if any
/// (issue #1745): global scope only, never a repo's settings. An implicit
/// re-stage never writes settings at all. `exe` is asked only for global
/// scope; callers pass [`binary::stable_self_binary`], so a durable entry
/// never names a build directory while a deployed copy exists (issue #911).
/// When it fails, or its path cannot be quoted for `sh` (a newline,
/// for one), a warning is printed and no entry is written: there is no
/// fallback to a bare `amplihack` found through `PATH`.
pub(super) fn status_line_command(
    scope: interactive::HookScope,
    exe: impl FnOnce() -> Result<PathBuf>,
) -> Option<String> {
    if scope != interactive::HookScope::Global {
        return None;
    }
    match exe().and_then(|e| crate::commands::profile::home_statusline_command(&e)) {
        Ok(cmd) => Some(cmd),
        Err(e) => {
            println!("  ⚠️  statusLine not written: {e}");
            None
        }
    }
}

pub fn run_install(local: Option<PathBuf>, interactive: bool, force_refresh: bool) -> Result<()> {
    run_install_scoped(
        local,
        interactive,
        force_refresh,
        true,
        InstallMode::Explicit,
    )
}

/// Resolve and validate repair input before an outer installation lock can
/// create destination state. The returned closure owns any fetched source.
pub(crate) fn prepare_framework_repair() -> Result<impl FnOnce() -> Result<()>> {
    let binary = framework_source::BinaryIdentity::current();
    let source = acquire_install_source(
        None,
        false,
        InstallMode::Implicit,
        &binary,
        &tag_fetch::ReleaseTagFetcher::production(),
    )?;
    let reconcile_codex = crate::freshness::codex_selected();
    Ok(move || {
        install_acquired_source(
            source,
            false,
            reconcile_codex,
            InstallMode::Implicit,
            &binary,
        )
    })
}

fn run_install_scoped(
    local: Option<PathBuf>,
    interactive: bool,
    force_refresh: bool,
    reconcile_codex: bool,
    mode: InstallMode,
) -> Result<()> {
    run_install_with_fetcher(
        local,
        interactive,
        force_refresh,
        reconcile_codex,
        mode,
        &framework_source::BinaryIdentity::current(),
        &tag_fetch::ReleaseTagFetcher::production(),
    )
}

/// The source is settled first (issue #1955): a refusal or a failed fetch comes
/// before the wizard asks anything and before any binary is deployed, so it
/// changes nothing on disk.
fn run_install_with_fetcher(
    local: Option<PathBuf>,
    interactive: bool,
    force_refresh: bool,
    reconcile_codex: bool,
    mode: InstallMode,
    binary: &framework_source::BinaryIdentity,
    fetcher: &dyn tag_fetch::TagFetcher,
) -> Result<()> {
    let source = acquire_install_source(local, force_refresh, mode, binary, fetcher)?;
    install_acquired_source(source, interactive, reconcile_codex, mode, binary)
}

fn acquire_install_source(
    local: Option<PathBuf>,
    force_refresh: bool,
    mode: InstallMode,
    binary: &framework_source::BinaryIdentity,
    fetcher: &dyn tag_fetch::TagFetcher,
) -> Result<framework_source::AcquiredSource> {
    let local = local
        .map(|local_path| -> Result<PathBuf> {
            // Validate and canonicalize the --local path
            let canonical = local_path.canonicalize().with_context(|| {
                format!(
                    "--local path does not exist or cannot be canonicalized: {}",
                    local_path.display()
                )
            })?;
            if !canonical.is_dir() {
                bail!("--local path is not a directory: {}", canonical.display());
            }
            Ok(canonical)
        })
        .transpose()?;

    let policy = framework_source::SourcePolicy {
        local,
        force_refresh,
        mode,
        fetch_backoff: version_stamp::installed_version_path()
            .ok()
            .and_then(|stamp| stamp.parent().map(fetch_backoff::marker_path)),
    };
    // Lives until the install returns, because a fetched tree is deleted with it.
    let source = framework_source::acquire_framework_source(
        &policy,
        &FrameworkRootQuery::from_environment(),
        binary,
        fetcher,
        &|candidate| {
            release_preflight::inspect(candidate)
                .map(|_| ())
                .map_err(|err| format!("{err:#}"))
        },
    )?;

    release_preflight::inspect(&source.root)?;
    Ok(source)
}

fn install_acquired_source(
    source: framework_source::AcquiredSource,
    interactive: bool,
    reconcile_codex: bool,
    mode: InstallMode,
    binary: &framework_source::BinaryIdentity,
) -> Result<()> {
    let _notice = crate::list_notice::begin();
    // Run the interactive wizard if --interactive was passed.
    // The wizard produces an optional config; if None, we proceed with defaults.
    let wizard_config = interactive::maybe_run_wizard(interactive)?;

    // Issue #1275: name the source *and* the step that chose it. The resolution
    // order is not obvious from the outside, and staging from an unexpected
    // directory used to be silent.
    for line in source.describe(&binary.version) {
        println!("{line}");
    }
    local_install_scoped(&source.root, wizard_config.as_ref(), reconcile_codex, mode)?;

    if source.origin != framework_source::SourceOrigin::ReleaseTag {
        return Ok(());
    }

    // Every entry in the active layout's destination set must have been staged.
    // Read the .layout marker the install just wrote to know which layout to
    // verify.
    let staging_dir = staging_claude_dir()?;
    let layout = read_layout_marker(&staging_dir)?.unwrap_or(SourceLayout::LegacyClaude);
    let mut missing_essentials = Vec::new();
    for dst in essential_destinations(layout) {
        if !staging_dir.join(dst).exists() {
            missing_essentials.push(*dst);
        }
    }
    if !missing_essentials.is_empty() {
        bail!(
            "release-tag install completed but the staged tree at {} is missing \
             required essentials for layout `{}`: {:?}. \
             Re-run `amplihack install` or check the tag's contents.",
            staging_dir.display(),
            layout.marker_str(),
            missing_essentials
        );
    }
    Ok(())
}

/// Path of the `.layout` marker inside the staged `.claude` dir.
fn layout_marker_path(claude_dir: &Path) -> PathBuf {
    claude_dir.join(".layout")
}

/// Atomically write the `.layout` marker via temp-file + rename so partial
/// writes never produce a torn read in `read_layout_marker`.
pub(super) fn write_layout_marker(claude_dir: &Path, layout: SourceLayout) -> Result<()> {
    fs::create_dir_all(claude_dir)
        .with_context(|| format!("failed to create {}", claude_dir.display()))?;
    let final_path = layout_marker_path(claude_dir);
    let tmp_path = claude_dir.join(".layout.tmp");
    let body = format!("{}\n", layout.marker_str());
    fs::write(&tmp_path, body.as_bytes())
        .with_context(|| format!("failed to write {}", tmp_path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp_path, std::fs::Permissions::from_mode(0o644));
    }
    fs::rename(&tmp_path, &final_path).with_context(|| {
        format!(
            "failed to rename {} to {}",
            tmp_path.display(),
            final_path.display()
        )
    })?;
    Ok(())
}

/// Read the `.layout` marker. Returns `Ok(None)` for a missing marker
/// (silent — pre-fix installs lack one). Malformed contents are warned and
/// treated as None (caller may default to `LegacyClaude` for compat).
pub(super) fn read_layout_marker(claude_dir: &Path) -> Result<Option<SourceLayout>> {
    let path = layout_marker_path(claude_dir);
    if !path.exists() {
        return Ok(None);
    }
    let raw =
        fs::read_to_string(&path).with_context(|| format!("failed to read {}", path.display()))?;
    // Hard cap to avoid logging huge attacker-controlled blobs in the warn
    // path; the legitimate file is a single-line word.
    if raw.len() > 64 {
        tracing::warn!(
            "{} is unexpectedly large ({} bytes); ignoring",
            path.display(),
            raw.len()
        );
        return Ok(None);
    }
    match raw.trim() {
        "bundle" => Ok(Some(SourceLayout::Bundle)),
        "legacy" => Ok(Some(SourceLayout::LegacyClaude)),
        other => {
            tracing::warn!(
                "{} contains unrecognised layout `{}` ({} bytes); defaulting to legacy",
                path.display(),
                other,
                raw.len()
            );
            Ok(None)
        }
    }
}

/// Whether the staged framework assets need a restage.
///
/// Pure, so the "restage on every launch" loop it exists to prevent is
/// testable without performing an install.
///
/// The load-bearing invariant is sharper than "every gap
/// `missing_framework_paths` can emit is one a restage closes": it is that **no
/// gap `missing_framework_paths` can emit is tolerated**. A tolerated gap
/// survives `verify_framework_assets`, stays missing on disk, and re-satisfies
/// `!missing.is_empty()` on the next launch — restaging forever. That is #1266
/// verbatim, and it is pinned by `settings::tests::
/// no_emittable_asset_gap_is_ever_tolerated`, which crosses the real producer
/// against `is_tolerated_asset_gap` on both source layouts.
///
/// The gaps that are emitted must also each be closable by a restage. Issue
/// #1266's loop came from listing an asset the restage source could not supply;
/// the fix was to stop listing it (the system-prompt fragment is `include_str!`d
/// into the binary now, and written at launch to the 0600 file passed with
/// `--append-system-prompt-file` — see `launch::system_prompt_append`), not to
/// special-case it here. Before adding an entry to `essential_files`, check that a
/// restage can actually satisfy it, or this becomes a loop again.
fn framework_restage_needed(staging_exists: bool, missing: &[String]) -> bool {
    !staging_exists || !missing.is_empty()
}

/// Issue #1954 D7: removes releases and retired trees no process uses. Each
/// published link keeps its current release and the one it named before this
/// switch. A failure here costs disk space, not the install, so it warns.
fn cleanup_unused_releases(claude_dir: &Path, switched: &release_layout::SwitchReport) {
    let Some(amplihack_dir) = claude_dir.parent() else {
        return;
    };
    let mut links = vec![amplihack_dir.join("amplifier-bundle")];
    match paths::preferred_user_bin_dir() {
        Ok(local_bin) => {
            for name in ["amplihack", "amplihack-hooks", "amplihack-asset-resolver"] {
                links.push(local_bin.join(crate::path_conflicts::binary_filename(name)));
            }
        }
        Err(error) => {
            eprintln!(
                "amplihack: warning: skipping release cleanup, the user bin directory is \
                 unknown: {error:#}"
            );
            return;
        }
    }
    let releases = release_layout::releases_dir(amplihack_dir);
    let keep = release_layout::keep_set(&releases, &links, &switched.previous_targets());
    match release_layout::cleanup_unused(amplihack_dir, &keep) {
        Ok(report) => release_layout::report_cleanup(&report),
        Err(error) => eprintln!(
            "amplihack: warning: could not clean up unused releases in {}: {error:#}",
            releases.display()
        ),
    }
}

/// Announce entries a publisher carried across because amplihack could not
/// prove it had staged them.
///
/// Loud on purpose: before issue #1344's review these were renamed aside and
/// deleted while the installer printed a green success line.
fn report_preserved_entries(preserved: &[String], target: &Path) {
    if preserved.is_empty() {
        return;
    }
    println!(
        "  ⚠️  Kept {} file(s) in {} that amplihack did not stage: {}",
        preserved.len(),
        target.display(),
        preserved.join(", ")
    );
}

/// Issue #1526: the install stamp's version when this binary is older than
/// it (by semver), else `None`. Every implicit installer checks this first.
pub(crate) fn newer_install_stamp() -> Result<Option<String>> {
    Ok(version_stamp::read_installed_version_quiet()
        .context("reading install version stamp")?
        .filter(|installed| {
            version_stamp::relation(crate::VERSION, installed)
                == version_stamp::VersionRelation::Older
        }))
}

/// Issue #2279: whether this binary may write hooks implicitly, that is, it
/// is not older than the install stamp. An unreadable stamp counts as newer,
/// so the answer is `false`. Used by launch, profile seeding and the rotator.
pub(crate) fn binary_is_current() -> bool {
    matches!(newer_install_stamp(), Ok(None))
}

/// What [`apply_dangerous_command_policy`] did: the lines an explicit
/// install prints, and one warning per harness whose rules could not be
/// written.
pub(super) struct PolicyReport {
    /// What this run wrote, one line per harness. A harness whose files were
    /// all refused has no line here: the warnings carry it.
    pub(crate) lines: Vec<crate::policy::ReportLine>,
    pub(crate) warnings: Vec<String>,
}

/// Issue #2589: applies amplihack's dangerous-command policy to the harness
/// mechanisms that are written as files of their own.
///
/// Claude Code's `permissions.deny` is written by the settings writer, the
/// profile refresh and the profile seeding, because those already own the
/// files it lives in; Copilot CLI has no such file and takes the policy as
/// session arguments at launch. What is left here is the Codex rules file.
///
/// Never fatal. A harness that could not be written yields a warning and the
/// install carries on, because the rest of the install is worth having; but
/// the warning is loud and unsuppressed, since a security control that is not
/// installed must not be silent (SEC-C3).
pub(super) fn apply_dangerous_command_policy() -> PolicyReport {
    use crate::policy::HarnessWrite;
    let mut codex_warnings = Vec::new();
    let codex = match codex_plugin::install_deny_rules() {
        codex_plugin::DenyRulesWrite::Written | codex_plugin::DenyRulesWrite::AlreadyCurrent => {
            HarnessWrite::Written
        }
        codex_plugin::DenyRulesWrite::Absent => {
            tracing::debug!("no Codex home to write the dangerous-command rules into");
            HarnessWrite::NothingToWriteInto
        }
        codex_plugin::DenyRulesWrite::Refused(reason) => {
            codex_warnings.push(crate::policy::write_failure_warning("Codex", &reason));
            // Codex has one rules file, so a refusal is the whole harness.
            HarnessWrite::AllRefused
        }
    };
    // The Claude settings files were written earlier in this run, by the
    // settings writer, the profile refresh and profile seeding; each left a
    // record of the file it met, and this is where it is read and reported.
    let (claude, mut warnings) = crate::policy::claude::take_record();
    warnings.extend(codex_warnings);
    PolicyReport {
        lines: crate::policy::install_report_lines(claude, codex),
        warnings,
    }
}

pub(crate) fn ensure_framework_installed() -> Result<()> {
    ensure_framework_installed_with(&mut std::io::stderr())
}

/// [`ensure_framework_installed`], writing the #1526 refusal warning to
/// `notice` (stderr in the binary).
pub(crate) fn ensure_framework_installed_with<W: std::io::Write>(notice: &mut W) -> Result<()> {
    ensure_framework_installed_prepared(
        notice,
        framework_restage_needed_now,
        prepare_framework_repair,
    )
}

/// Whether the staged framework assets need a re-stage, read from disk on
/// every call (issue #1582): the answer before the install lock and the
/// answer under it can differ, so neither is ever reused for the other.
fn framework_restage_needed_now() -> Result<bool> {
    let staging_dir = staging_claude_dir()?;
    let staging_exists = staging_dir.exists();
    let missing = if staging_exists {
        missing_framework_paths(&staging_dir)?
    } else {
        Vec::new()
    };
    Ok(framework_restage_needed(staging_exists, &missing))
}

/// The launch bootstrap's re-stage (issue #1582).
///
/// `needed` is asked first without the install lock, so a launch whose assets
/// are complete neither waits behind another install nor creates the lock
/// file. A "yes" there only leads to the lock: under it, the shared helper
/// re-reads the stamp, runs Guard #2 and asks `needed` again, so a launch that
/// waited for another launch's re-stage finds nothing to do. `install` runs
/// only on that second "yes", with the lock held.
#[cfg(test)]
fn restage_framework_if_needed<W, N, I>(
    notice: &mut W,
    needed: N,
    install: I,
) -> Result<crate::self_heal::LockedRestage>
where
    W: std::io::Write,
    N: FnMut() -> Result<bool>,
    I: FnOnce() -> Result<()>,
{
    restage_framework_if_needed_prepared(notice, needed, || Ok(install))
}

fn restage_framework_if_needed_prepared<W, N, P, I>(
    notice: &mut W,
    mut needed: N,
    prepare: P,
) -> Result<crate::self_heal::LockedRestage>
where
    W: std::io::Write,
    N: FnMut() -> Result<bool>,
    P: FnOnce() -> Result<I>,
    I: FnOnce() -> Result<()>,
{
    if !needed()? {
        return Ok(crate::self_heal::LockedRestage::NotNeeded);
    }
    let install = prepare()?;
    crate::self_heal::restage_under_install_lock(
        notice,
        move |_stamp: Option<&str>| needed(),
        |_notice: &mut W| {
            println!("🔧 Bootstrapping amplihack framework assets...");
            install()
        },
    )
}

/// The launch bootstrap, with the re-stage check and the installer injected so
/// tests can drive it without a real install.
#[cfg(test)]
fn ensure_framework_installed_using<W, N, I>(notice: &mut W, needed: N, install: I) -> Result<()>
where
    W: std::io::Write,
    N: FnMut() -> Result<bool>,
    I: FnOnce() -> Result<()>,
{
    ensure_framework_installed_prepared(notice, needed, || Ok(install))
}

fn ensure_framework_installed_prepared<W, N, P, I>(
    notice: &mut W,
    needed: N,
    prepare: P,
) -> Result<()>
where
    W: std::io::Write,
    N: FnMut() -> Result<bool>,
    P: FnOnce() -> Result<I>,
    I: FnOnce() -> Result<()>,
{
    use crate::self_heal::LockedRestage;

    // Issue #1526: this bootstrap is an implicit installer too. A binary older
    // than the installed stamp must not stage, top up commands or repair
    // settings.json over the newer install.
    if let Some(installed) = newer_install_stamp()? {
        // debug: tracing writes to stdout. The user-facing warning goes to
        // `notice`, once per process: startup self-heal has usually printed it.
        tracing::debug!(
            "binary {} is older than install stamp {installed}; skipping launch bootstrap",
            crate::VERSION
        );
        // This calls back into `self_heal`, which depends on `install`. The
        // cycle is deliberate: the warning shares self_heal's once-per-process
        // flag and its AMPLIHACK_SKIP_AUTO_INSTALL check.
        crate::self_heal::warn_implicit_downgrade_once(notice, &installed);
        return Ok(());
    }

    // Issue #254: framework assets are now bundled in the amplihack-rs source
    // tree.  The legacy upstream freshness check is removed;
    // framework updates are delivered via amplihack-rs binary updates instead.

    // Issue #1582: a newer install that finished while this launch waited for
    // the install lock stops the bootstrap here, as Guard #1 does above.
    match restage_framework_if_needed_prepared(notice, needed, prepare)? {
        LockedRestage::NewerInstalled => return Ok(()),
        LockedRestage::NotNeeded | LockedRestage::Installed => {}
    }
    let staging_dir = staging_claude_dir()?;

    // Issue #1344: `~/.claude/commands/amplihack/` lives outside `claude_dir`,
    // so `missing_framework_paths` never sees it — and must not, per the
    // restage-loop invariant documented on `framework_restage_needed`. Top it
    // up directly instead, so a namespace lost after install comes back.
    if let Err(error) = claude_commands::ensure_claude_commands_staged() {
        tracing::warn!("could not verify amplihack slash commands: {error:#}");
    }

    // Verify hooks are registered in settings.json — even after a fresh install.
    // This catches the case where `run_install` completed but hooks were not
    // wired into settings.json (issue #202: silent unwiring on fresh env).
    // Issue #911: settings.json outlives this process, so it must record the
    // DEPLOYED path, never a build-tree sibling of the running executable.
    let hooks_bin = stable_hooks_binary().context(
        "amplihack-hooks binary not found. Run `amplihack install` to set up hooks, \
         or set AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH to the binary location.",
    )?;
    // Issue #1538: a selected Codex is reconciled strictly, installed or not.
    // The Codex transaction is a no-op when current and preserves every byte
    // on failure; an older binary never gets here (#1526 refuses it first).
    if crate::freshness::codex_selected() {
        if let Some(source) = find_bundled_framework_root() {
            codex_plugin::install(&source.root, &hooks_bin)
                .context("failed native Codex reconciliation")?;
        } else {
            // Issue #1955 D1: a bundle kept after a failed fetch has no source with
            // this binary's version until a fetch succeeds.
            let stamp = version_stamp::read_installed_version_quiet()
                .context("reading install version stamp")?;
            if !framework_source::bundle_kept_without_source(stamp.as_deref(), crate::VERSION) {
                bail!("bundled source required to reconcile native Codex resources");
            }
            eprintln!(
                "amplihack: warning: skipping the Codex reconcile, because no framework source \
                 matches v{} yet.",
                crate::VERSION
            );
        }
    }
    // Issue #2589: a Codex launch keeps its deny rules current too, so a
    // machine that never runs `amplihack install` again is still covered.
    // Gated on the selected client for the same reason as the reconcile
    // above: an explicit `claude` or `copilot` launch leaves a Codex home
    // byte-identical (issue #1538), and the rules file lives in that home.
    // The Claude entries are kept current by `refresh_deny_entries` below,
    // on every launch: `repair_settings_hooks` cannot carry them, because it
    // returns when amplihack's hooks block is clean and so never reaches
    // `ensure_permissions`.
    if crate::freshness::codex_selected() {
        // The policy section below reads the thread-local record the Claude
        // writers leave. Nothing in this bootstrap has written a Claude
        // settings file yet -- `repair_settings_hooks` runs after this --
        // so anything in the record came from an earlier phase in the same
        // process and is not this run's work to report (SEC-C3).
        crate::policy::claude::clear_record();
        for warning in apply_dangerous_command_policy().warnings {
            let _ = writeln!(notice, "amplihack: warning: {warning}");
        }
    }
    launch_repair::repair_settings_hooks(notice, &staging_dir, &hooks_bin)?;
    // Issue #2589: after the hook repair, so a launch that did rewrite the
    // file has already written the entries and this pass adds nothing.
    launch_repair::refresh_deny_entries(notice);
    Ok(())
}

/// Issue #1526: an implicit re-stage does not write `settings_path`, so an
/// upgrade that adds a hook event leaves it out. Name what is missing on
/// `notice` (stderr in the binary), and say nothing when nothing is. A file
/// that is absent, unreadable or not JSON is not reported here: the launch
/// bootstrap repairs the first and warns about the last.
pub(super) fn warn_implicit_hook_drift<W: std::io::Write>(notice: &mut W, settings_path: &Path) {
    warn_implicit_hook_drift_for(
        notice,
        settings_path,
        claude_too_old_for_limit_resume().as_deref(),
    );
}

/// [`warn_implicit_hook_drift`] for a `claude` whose version is `old_claude`
/// when it is older than [`LIMIT_RESUME_MIN_CLAUDE`] (`None` otherwise).
/// With an old `claude`, an amplihack `StopFailure` registration still in
/// the file (#1660 wrote one for every user) is reported too: that Claude
/// Code ignores the whole file, so no amplihack hook runs until it is gone.
pub(super) fn warn_implicit_hook_drift_for<W: std::io::Write>(
    notice: &mut W,
    settings_path: &Path,
    old_claude: Option<&str>,
) {
    let Ok(raw) = fs::read_to_string(settings_path) else {
        return;
    };
    let Ok(settings) = serde_json::from_str::<serde_json::Value>(&raw) else {
        return;
    };
    if let Some(version) = old_claude
        && has_limit_resume_registration(&settings)
    {
        let _ = writeln!(
            notice,
            "amplihack: warning: {} registers the usage-limit resume hook (StopFailure), and \
             Claude Code {version} is older than {LIMIT_RESUME_MIN_CLAUDE}: a Claude Code too \
             old for StopFailure ignores the whole file, so no amplihack hook runs. An \
             automatic re-stage never edits settings.json; run `amplihack install` to remove \
             it (the next launch also removes it).",
            paths::sanitize_path(settings_path),
        );
    }
    let missing = missing_hook_registrations(&settings, old_claude.is_none());
    if missing.is_empty() {
        return;
    }
    let _ = writeln!(
        notice,
        "amplihack: warning: {} lacks hook registrations this version ({}) adds or changes: {}. \
         An automatic re-stage never edits settings.json; run `amplihack install` to add them.",
        paths::sanitize_path(settings_path),
        crate::VERSION,
        missing.join(", ")
    );
}

#[cfg(test)]
fn local_install(
    repo_root: &Path,
    wizard_config: Option<&interactive::InteractiveConfig>,
) -> Result<()> {
    local_install_scoped(repo_root, wizard_config, true, InstallMode::Explicit)
}

fn local_install_scoped(
    repo_root: &Path,
    wizard_config: Option<&interactive::InteractiveConfig>,
    reconcile_codex: bool,
    mode: InstallMode,
) -> Result<()> {
    // Reject incomplete source input before the lock creates installation
    // state, release allocation, binary deployment or staging touches it.
    let (source_root, layout) = release_preflight::inspect(repo_root)?;
    // Issue #1954 D6: every install holds the install lock for its whole
    // run, so an explicit install, the post-update install and a self-heal
    // never stage or switch at the same time. Re-entrant on this thread, so
    // the self-heal that calls this while holding it does not deadlock.
    let _install_lock = crate::install_lock::acquire()?;
    let claude_dir = staging_claude_dir()?;
    let timestamp = unix_timestamp();

    println!();
    println!("🚀 Starting amplihack installation...");
    println!("   Source: {}", repo_root.display());
    println!("   Target: {}", claude_dir.display());
    // Phase 0: deploy binaries
    println!();
    println!("🦀 Deploying binaries:");
    // Issue #1526: read before anything below rewrites it. An implicit
    // re-stage compares each installed binary against the binaries' version.
    let stamp = match mode {
        InstallMode::Explicit => None,
        // Safe: `None` makes `implicit_deploy_allowed` refuse every occupied
        // slot, so an unreadable stamp only costs a warning.
        InstallMode::Implicit => version_stamp::read_binaries_version()
            .inspect_err(|e| {
                eprintln!(
                    "amplihack: warning: cannot read the install stamp; keeping installed \
                     binaries: {}",
                    paths::sanitize_text(&format!("{e:#}"))
                )
            })
            .unwrap_or_default(),
    };
    // Issue #1954: this run's binaries and bundle go into one new release
    // under ~/.amplihack/releases. Everything that can fail on the source is
    // staged and checked inside that release first; nothing a running process
    // reads changes until `commit_release` switches the links. The mapped
    // `.claude` trees are not part of a release: they are exchanged after the
    // commit, so a failure while staging the release leaves every published
    // path on the old version. If an exchange itself fails, the binaries and
    // bundle are already on the new release and the trees exchanged so far
    // stay new; running `amplihack install` again completes the rest.
    let mut release = binary::new_release_txn()?;
    let (deployed_binaries, kept_binaries) =
        deploy_binaries_into(&mut release, mode, stamp.as_deref())?;
    let hooks_bin = find_hooks_binary()?;
    for p in deployed_binaries
        .iter()
        .filter(|p| !kept_binaries.contains(p))
    {
        println!("  ✅ Deployed {}", p.display());
    }

    ensure_dirs(&claude_dir)?;
    let pre_dirs = all_rel_dirs(&claude_dir)?;

    println!();
    println!("📦 Staging amplifier-bundle (recipes, modules, tools):");
    copy_amplifier_bundle_into(repo_root, &claude_dir, &mut release)?;

    println!();
    println!("🔀 Switching to the new release:");
    let switched = binary::commit_release(release)?;
    for switch in &switched.switched {
        println!(
            "  ✅ {} -> {}",
            switch.link.display(),
            switch.target.display()
        );
    }
    // After the commit: the analysis reads ~/.local/bin/amplihack, which
    // names the new binary only once the links have switched.
    binary::print_path_conflict_advisory();

    println!();
    println!("📁 Copying essential directories:");
    println!(
        "   Source layout: {} (from {})",
        layout.marker_str(),
        source_root.display()
    );
    let copied_dirs = copytree_manifest(&source_root, layout, &claude_dir)?;
    if copied_dirs.is_empty() {
        bail!(
            "no essential directories were copied from {} (layout: {}). \
             The source repository appears to be missing all framework assets. \
             Verify the checkout is complete.",
            source_root.display(),
            layout.marker_str()
        );
    }

    // Write the .layout marker atomically so subsequent presence checks
    // (missing_framework_paths) know which mapping to consult.
    write_layout_marker(&claude_dir, layout)?;

    // Issue #3462: the pinned frontend-design skill goes in before the index
    // and the agent packages are built from this tree. Only an explicit
    // install fetches; unit tests never use the network.
    let fetcher: Option<&dyn frontend_design::Fetcher> = match mode {
        InstallMode::Explicit if !cfg!(test) => Some(&frontend_design::HttpsFetcher),
        _ => None,
    };
    let design = frontend_design::stage(
        &claude_dir,
        &frontend_design::cache_root(&paths::home_dir()?),
        fetcher,
    );
    frontend_design::report(&design, mode);

    // Issue #3220: the index `amplihack directory` searches. It is built
    // from the trees just staged, so it lists amplihack's own skills and
    // agents only. A failure costs a warning: `write_index` removes any index
    // left by an earlier install, so the command reports the missing index
    // and names `amplihack install` rather than serving stale paths.
    if let Err(error) = crate::commands::directory::index::write_index(&claude_dir) {
        eprintln!(
            "amplihack: warning: cannot write the skills and agents index; \
             `amplihack directory` will report it missing until the next install: {}",
            paths::sanitize_text(&format!("{error:#}"))
        );
    }

    cleanup_unused_releases(&claude_dir, &switched);

    let preferred_amplihack =
        paths::preferred_user_bin_dir()?.join(crate::path_conflicts::binary_filename("amplihack"));
    if preferred_amplihack.is_file() {
        let stale_wrapper_path =
            std::env::var_os("AMPLIHACK_REPAIR_ORIGINAL_PATH").or_else(|| std::env::var_os("PATH"));
        let path_dirs = stale_wrapper_path
            .map(|value| std::env::split_paths(&value).collect())
            .unwrap_or_default();
        let repair = stale_wrappers::neutralize_shadowing_stale_wrappers(
            stale_wrappers::StaleWrapperNeutralizerConfig {
                home_dir: paths::home_dir()?,
                current_exe: std::env::current_exe()
                    .unwrap_or_else(|_| preferred_amplihack.to_path_buf()),
                preferred_rust_binary: preferred_amplihack.clone(),
                path_dirs,
                binary_name: crate::path_conflicts::binary_filename("amplihack"),
            },
        )
        .context("failed to neutralize stale Python/uvx amplihack PATH wrappers")?;
        for shim in &repair.skipped_transient_shims {
            println!(
                "  ℹ️  Leaving transient package-manager launcher {} in place; it stops shadowing {} once the launching command exits.",
                shim.display(),
                preferred_amplihack.display()
            );
        }
        for launcher in &repair.persistent_npm_launchers {
            println!(
                "  ℹ️  Leaving this package's npm launcher {} in place. It comes before {} on PATH, so `amplihack` runs through the npm wrapper (its own cached release binary).",
                launcher.display(),
                preferred_amplihack.display()
            );
            println!(
                "     To use {} instead: remove it with the package manager that installed it (e.g. npm uninstall -g @rysweet/amplihack-rs), or export PATH=\"$HOME/.local/bin:$PATH\"",
                preferred_amplihack.display()
            );
        }
        if !repair.neutralized.is_empty() {
            let manifest_path = repair
                .manifest_path
                .as_ref()
                .context("stale wrapper repair quarantined files without writing a manifest")?;
            println!(
                "  ✅ Quarantined {} stale amplihack wrapper(s); manifest: {}",
                repair.neutralized.len(),
                manifest_path.display()
            );
        }
    }

    println!();
    println!("📝 Initializing PROJECT.md:");
    initialize_project_md(&claude_dir)?;

    println!();
    println!("📂 Creating runtime directories:");
    create_runtime_dirs(&claude_dir)?;

    println!();
    println!("🧹 Cleaning broken symlinks:");
    let broken_count = filesystem::clean_broken_symlinks(&claude_dir, true)?;
    if broken_count > 0 {
        println!("   Removed {broken_count} broken symlink(s)");
    } else {
        println!("   No broken symlinks found");
    }
    // Also clean broken symlinks in ~/.local/bin (stale gadugi-test, etc.)
    if let Ok(home) = paths::home_dir() {
        let local_bin = home.join(".local").join("bin");
        let local_broken = filesystem::clean_broken_symlinks(&local_bin, false)?;
        if local_broken > 0 {
            println!("   Removed {local_broken} broken symlink(s) from ~/.local/bin");
        }
    }

    // Honor the interactive hook-scope choice (issue #1119). Repo-local scope
    // resolves against the current working directory — where `amplihack install`
    // runs — and falls back to global if that directory is not a git repo.
    let requested_scope = wizard_config
        .map(|c| c.hook_scope)
        .unwrap_or(interactive::HookScope::Global);
    let cwd = std::env::current_dir().context("failed to determine current directory")?;
    let effective_scope = interactive::resolve_hook_scope(requested_scope, &cwd);
    let settings_target = effective_scope.settings_path_for(&cwd);
    // Issue #911: every DURABLE consumer -- settings.json and the Copilot
    // plugin manifest -- records this path, so it must be the DEPLOYED binary,
    // never `hooks_bin` (the `find_hooks_binary()` source path).
    // deploy_binaries() has already run above, so the stable copy exists.
    //
    // Copilot already used the deployed path; settings.json did not, which is
    // what put a build directory into a user's hook config and broke every
    // hook when that directory was cleaned. Both now share one binding so they
    // cannot drift apart again.
    let durable_hooks_bin = deployed_binaries
        .first()
        .cloned()
        .unwrap_or_else(|| hooks_bin.clone());
    // Issue #2589: the Claude deny entries are written by the three calls
    // below -- `ensure_settings_json`, the profile refresh and profile
    // seeding -- and each records the file it met for the policy section
    // further down. The write phase starts here, so the record starts empty:
    // an outcome left by an earlier phase in this process would otherwise be
    // printed as a file this run wrote (SEC-C3).
    crate::policy::claude::clear_record();
    // Issue #1526: an implicit re-stage never writes (or backs up) the
    // user's settings.json; only `amplihack install` does. Its one output is
    // a stderr warning when settings.json lacks hooks this build registers,
    // so an upgrade that adds a hook event is not silently half-installed.
    let (settings_ok, registered_events) = match mode {
        InstallMode::Explicit => {
            println!();
            println!("⚙️  Configuring settings.json:");
            println!(
                "   Scope: {} → {}",
                effective_scope.display_name(),
                settings_target.display()
            );
            let status_line = status_line_command(effective_scope, binary::stable_self_binary);
            let configured = ensure_settings_json(
                &settings_target,
                &claude_dir,
                timestamp,
                &durable_hooks_bin,
                status_line.as_deref(),
            )?;
            // Profiles copy the user's settings, not a repo's (issue #1661).
            if effective_scope == interactive::HookScope::Global {
                refresh_profile_hooks(&durable_hooks_bin);
            }
            // A rotator started before this upgrade keeps its old code (#1659).
            #[cfg(unix)]
            if !cfg!(test) {
                crate::commands::profile::warn_foreign_rotator(None);
            }
            configured
        }
        InstallMode::Implicit => {
            warn_implicit_hook_drift(&mut std::io::stderr(), &settings_target);
            (true, Vec::new())
        }
    };

    println!();
    println!("🐙 Configuring GitHub Copilot CLI plugin (if installed):");

    // Warn when Node.js is too old for Copilot CLI — don't fail the whole
    // install (it does many unrelated things), but make it visible.
    {
        use amplihack_utils::prerequisites::check_node_minimum_version;
        if let Err(err) = check_node_minimum_version(24) {
            eprintln!("  ⚠️  {err}");
            eprintln!("     Copilot CLI sessions will fail until this is resolved.");
        }
    }

    // Register the Copilot plugin against the STABLE DEPLOYED hooks binary
    // (~/.local/bin/amplihack-hooks, the first entry from deploy_binaries()),
    // NEVER the transient `find_hooks_binary()` source path (e.g.
    // target/debug/amplihack-hooks). The source path lives in a build/worktree
    // dir that gets cleaned, making every hook exit 127; Copilot CLI fails
    // closed on hook errors, denying every tool call in nested sessions (#911).
    // Issue #1526: decided once, before either Copilot writer runs below.
    let copilot_config = match mode {
        InstallMode::Explicit => crate::copilot_setup::UserConfig::Merge,
        InstallMode::Implicit => crate::copilot_setup::UserConfig::for_implicit_install(),
    };
    match copilot_plugin::register_copilot_plugin(repo_root, &durable_hooks_bin, copilot_config)
        .context("failed to register Copilot CLI plugin")?
    {
        copilot_plugin::CopilotRegistration::Registered => {
            println!("  ✅ Copilot CLI plugin amplihack@local refreshed");
        }
        copilot_plugin::CopilotRegistration::ConfigPreserved { foreign_cache_path } => {
            // Issue #1526: ~/.copilot/config.json is the user's; an implicit
            // re-stage refreshed only the plugin directory amplihack owns.
            println!(
                "  ✅ Copilot CLI plugin files refreshed; ~/.copilot/config.json not modified"
            );
            if let Some(path) = foreign_cache_path {
                eprintln!(
                    "amplihack: warning: ~/.copilot/config.json registers amplihack from {}, \
                     not this install's plugin directory; an automatic re-stage leaves it \
                     unchanged. Run `amplihack install` to point it here.",
                    paths::sanitize_text(&path)
                );
            }
        }
        copilot_plugin::CopilotRegistration::NotDetected => {
            println!("  ↩️  Copilot CLI not detected (~/.copilot missing) — skipping");
        }
    }

    // Issue #3827: a repo-local install writes agy's hooks file. Not fatal: a
    // file the user has to repair costs them agy's hooks, not the install.
    if mode == InstallMode::Explicit {
        println!();
        println!("🪐 Configuring Antigravity CLI (agy) hooks (if installed):");
        match agy::install_hooks(
            crate::bootstrap::which("agy").is_some(),
            effective_scope,
            &cwd,
            &durable_hooks_bin,
        ) {
            Ok(agy::AgyInstall::Installed(path)) => {
                println!("  ✅ agy hooks written to {}", path.display());
            }
            Ok(agy::AgyInstall::AtLaunch) => {
                println!("  ↩️  `amplihack agy` adds its hooks at each launch — nothing to write");
            }
            Ok(agy::AgyInstall::WouldBeCommitted) => println!(
                "  ⚠️  agy hooks not written: git does not ignore .agents/hooks.json here, and \
                 the entry names this machine's hooks binary. `amplihack agy` still adds its \
                 hooks at each launch."
            ),
            Ok(agy::AgyInstall::NotDetected) => {
                println!("  ↩️  agy not found on PATH — skipping");
            }
            Err(error) => println!("  ⚠️  Could not write agy hooks: {error:#}"),
        }
    }

    println!();
    println!("🤖 Publishing assets to Claude Code (~/.claude):");
    // Issues #1344 and #1438: staging into `~/.amplihack/.claude/` reaches no
    // Claude session. Each asset type has to be published into the directories
    // Claude Code actually discovers, and both times that was missed it was
    // because the fan-out was a per-asset-type call someone had to remember.
    // `claude_publication::CLAUDE_DESTINATIONS` is the single enumerated list
    // of those destinations; this loop is the only thing that walks it, and
    // every outcome — published, skipped, failed — gets a line, because the
    // absence of a line is exactly what made both gaps invisible.
    //
    // Deliberately NOT fatal: `ensure_framework_installed` calls this whole
    // install path on every `amplihack launch`, so a permission problem under
    // `~/.claude/` — or a source that resolves to the staging target itself —
    // must cost the user those assets, not their session.
    let mut claude_features: Vec<String> = Vec::new();
    for destination in claude_publication::CLAUDE_DESTINATIONS {
        match (destination.publish)(repo_root) {
            Ok(published) => {
                println!("  {}", published.detail);
                report_preserved_entries(&published.preserved, &published.target);
                if let Some(feature) = published.feature {
                    claude_features.push(feature);
                }
            }
            Err(error) => {
                println!(
                    "  ⚠️  Could not publish {} to ~/.claude: {error:#}",
                    destination.label
                );
            }
        }
    }

    println!();
    println!("🔍 Verifying staged framework assets:");
    verify_framework_assets(&claude_dir)?;
    verify_install_completeness(&source_root, layout, &claude_dir)?;

    if reconcile_codex {
        println!();
        // Issue #1538: reconcile_codex is only set when Codex is the selected
        // client, so an implicit re-stage reconciles it as strictly as
        // `amplihack install`. Issue #1526's downgrade refusal runs earlier.
        codex_plugin::install(repo_root, &durable_hooks_bin)
            .context("failed native Codex installation")?;
    }

    // Issue #2589: an explicit `amplihack install` (and `amplihack update`,
    // which reaches this through the post-update install) writes the deny
    // rules for every harness home it manages, whether or not Codex is the
    // selected client. An implicit re-stage does not: it runs on the launch
    // path, where an explicit `claude` or `copilot` launch must leave a
    // Codex home byte-identical (issue #1538). A Codex launch refreshes its
    // own rules from `ensure_framework_installed_with` instead.
    if mode == InstallMode::Explicit {
        println!();
        println!("🛡️  Configuring dangerous-command deny rules:");
        let policy = apply_dangerous_command_policy();
        for line in &policy.lines {
            println!("  {}  {}", line.marker, line.text);
        }
        for warning in &policy.warnings {
            eprintln!("  ⚠️  {warning}");
        }
    }

    println!("📝 Generating uninstall manifest:");
    let manifest_path = manifest_path()?;
    let mut tracked_roots = Vec::new();
    for dir in &copied_dirs {
        let full = claude_dir.join(dir);
        if full.exists() {
            tracked_roots.push(full);
        }
    }
    for dir in RUNTIME_DIRS {
        let full = claude_dir.join(dir);
        if full.exists() {
            tracked_roots.push(full);
        }
    }
    let (files, post_dirs) = get_all_files_and_dirs(&claude_dir, &tracked_roots)?;
    let mut new_dirs = post_dirs
        .into_iter()
        .filter(|dir| !pre_dirs.contains(dir))
        .collect::<Vec<_>>();
    // Issue #1507: `new_dirs` is "created by this run". On a reinstall every
    // directory already exists, so it would be empty and uninstall would
    // leave the earlier run's directories behind. Carry forward what previous
    // manifests recorded, as long as it still exists.
    let previous = manifest::read_manifest(&manifest_path)
        .inspect_err(|error| tracing::warn!("ignoring previous install manifest: {error:#}"))
        .unwrap_or_default();
    for dir in previous.dirs {
        if !new_dirs.contains(&dir) && claude_dir.join(&dir).is_dir() {
            new_dirs.push(dir);
        }
    }
    let mut binaries: Vec<String> = deployed_binaries
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let mut hook_registrations = registered_events;
    // Issue #1526: an implicit re-stage may keep binaries and settings.json
    // as an earlier install left them. That install's manifest entries still
    // describe them, so uninstall must keep finding them. Only binaries we
    // deploy, in the directory we deploy them to, are carried forward.
    if mode == InstallMode::Implicit {
        let bin_dir = paths::preferred_user_bin_dir()?;
        for previous_bin in previous.binaries {
            let path = Path::new(&previous_bin);
            if binary::is_deployed_binary(path, &bin_dir)
                && path.symlink_metadata().is_ok()
                && !binaries.contains(&previous_bin)
            {
                binaries.push(previous_bin);
            }
        }
        hook_registrations = previous.hook_registrations;
    }

    let mut manifest = InstallManifest {
        files,
        dirs: new_dirs,
        binaries,
        hook_registrations,
        ..InstallManifest::default()
    };

    // Apply interactive wizard configuration to the manifest if the wizard ran.
    if let Some(config) = wizard_config {
        interactive::apply_config(config, &mut manifest);
        println!();
        println!("🧙 Interactive configuration applied:");
        println!("   • Default tool: {}", config.default_tool.display_name());
        println!(
            "   • Hook scope: {} ({})",
            effective_scope.display_name(),
            settings_target.display()
        );
        println!("   • Update checks: {}", config.update_check.display_name());
    }

    write_manifest(&manifest_path, &manifest)?;
    println!("   Manifest written to {}", manifest_path.display());

    // Issue #1491: this phase can fail on an air-gapped host (no network for
    // `cargo install`) or a host that cannot bootstrap a toolchain. It stays
    // a loud failure (issue #527 install-completeness), but it runs only
    // AFTER the manifest above is written, so the staged assets are never
    // left behind without an `amplihack uninstall` path.
    println!();
    println!("🦀 Ensuring Rust recipe runner:");
    recipe_runner::ensure_recipe_runner().with_context(|| {
        format!(
            "framework assets are staged at {} and the uninstall manifest is written; \
             provision recipe-runner-rs and re-run `amplihack install` to finish, or run \
             `amplihack uninstall` to remove the staged assets",
            claude_dir.display()
        )
    })?;

    println!();
    println!("============================================================");
    if settings_ok && !copied_dirs.is_empty() {
        println!("✅ Amplihack installation completed successfully!");
        println!();
        println!("📍 Installed to: {}", claude_dir.display());
        println!();
        println!("📦 Components installed:");
        for dir in &copied_dirs {
            println!("   • {dir}");
        }
        println!("   • amplifier-bundle (recipes, modules, tools)");
        println!();
        println!("🎯 Features enabled:");
        println!("   • Session start hook");
        println!("   • Stop hook");
        println!("   • Post-tool-use hook");
        println!("   • Pre-compact hook");
        println!("   • Runtime logging and metrics");
        for feature in &claude_features {
            println!("   • {feature}");
        }
        println!("   • dev-orchestrator recipe execution");
        println!();
        println!("💡 To uninstall: amplihack uninstall");
    } else {
        println!("⚠️  Installation completed with warnings");
        if !settings_ok {
            println!("   • Settings.json configuration had issues");
        }
        if copied_dirs.is_empty() {
            println!("   • No directories were copied");
        }
        println!();
        println!("💡 You may need to manually verify the installation");
    }
    println!("============================================================");
    println!();

    // Issue #1526: the framework is now current, but kept binaries are still
    // at the version the old stamp recorded (or unknown). Record both, so the
    // next launch does not re-stage and the guard keeps failing safe. The
    // `binaries:` line is the kept binaries' version only: binaries this run
    // replaced (often `amplihack` itself) are at `crate::VERSION`, so readers
    // must not attach it to any one path (see `format_downgrade_warning`).
    if kept_binaries.is_empty() {
        version_stamp::write_installed_version(crate::VERSION)
    } else if stamp.as_deref() == Some(crate::VERSION) {
        // Kept binaries already at this version: nothing to replace, no warning.
        version_stamp::write_installed_version(crate::VERSION)
    } else {
        let kept: Vec<String> = kept_binaries
            .iter()
            .map(|p| paths::sanitize_path(p))
            .collect();
        eprintln!(
            "amplihack: warning: kept {} (installed version: {}) during an implicit re-stage \
             for v{}; run `amplihack install` to replace them.",
            kept.join(", "),
            stamp.as_deref().unwrap_or("unknown"),
            crate::VERSION,
        );
        version_stamp::write_installed_versions(crate::VERSION, stamp.as_deref())
    }
    .context("writing installed-version stamp")?;

    // Stage assets to ~/.copilot/skills/ so Copilot CLI picks them up
    // without requiring a separate `amplihack copilot` launch. Best-effort
    // and intentionally AFTER the version stamp: a failure here must not
    // block the install or leave the version stamp unwritten.
    match crate::copilot_setup::ensure_copilot_home_staged(copilot_config) {
        Ok(()) => println!("  ✅ Copilot home staged (~/.copilot/)"),
        Err(err) => {
            tracing::warn!(%err, "failed to stage copilot home during install");
            eprintln!("  ⚠️  Copilot home staging skipped: {err}");
        }
    }

    // Best-effort: provision the mermaid CLI (mmdc) so the pr-guide skill can
    // render diagrams locally for Azure DevOps. Without it, pr-guide keeps
    // diagrams as source there and sends no diagram text anywhere. mmdc is
    // OPTIONAL (it pulls in puppeteer + a headless Chromium download and
    // needs Node/npm), so per the install-completeness invariant a failure
    // here must warn-and-continue and never abort the install. Intentionally
    // AFTER the version stamp + manifest so this optional step can never
    // leave required state unwritten.
    // Issue #3637: an implicit re-stage skips it without a line.
    if mode == InstallMode::Explicit {
        println!("Installing mermaid CLI for local diagram rendering...");
    }
    // Each line comes from mermaid_cli::notice, which the tests check.
    match mermaid_cli::ensure_mermaid_cli(mode) {
        Ok(mermaid_cli::Outcome::SkippedImplicitRestage) => {
            tracing::debug!(
                "implicit re-stage: mermaid CLI provisioning left to amplihack install"
            );
        }
        Ok(outcome @ mermaid_cli::Outcome::Failed) => {
            tracing::warn!("best-effort mermaid CLI install did not complete");
            if let Some(line) = mermaid_cli::notice(outcome) {
                eprintln!("{line}");
            }
        }
        Ok(outcome) => {
            if let Some(line) = mermaid_cli::notice(outcome) {
                println!("{line}");
            }
        }
        Err(err) => {
            // ensure_mermaid_cli is contractually always-Ok; this arm exists
            // for defense-in-depth so a future regression still cannot abort
            // the install.
            tracing::warn!(%err, "unexpected error from best-effort mermaid CLI install");
            eprintln!("{}", mermaid_cli::FALLBACK_NOTICE);
        }
    }

    Ok(())
}

pub(crate) fn with_codex_binary<T>(binary: &Path, action: impl FnOnce() -> T) -> T {
    codex_plugin::with_binary(binary, action)
}

/// Archive pending Codex metadata under the package lock before startup mutations.
pub fn reset_codex_recovery() -> Result<()> {
    codex_plugin::reset_recovery()
}
