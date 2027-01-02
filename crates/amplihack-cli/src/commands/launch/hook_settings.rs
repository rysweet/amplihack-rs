//! Issue #2279 (C9, D5): `amplihack claude` passes amplihack's hooks block
//! as a settings source of its own, `--settings <AMPLIHACK_HOME>/runtime/
//! launch-hooks-settings.json`, so a stripped `~/.claude/settings.json`
//! cannot leave a session without amplihack's hooks.
//!
//! The file holds only `{"hooks": block}` (no `env`, no other key), is
//! written at mode 0600 in a 0700 `runtime/` directory only when its bytes
//! change, and is passed by path, never as inline JSON (#2030). Claude Code
//! runs identical hook commands from several settings sources once, and the
//! home file and this file are both built by `hook_block::block`, so their
//! commands are byte-identical.
//!
//! A binary older than the install stamp writes none of the shared files.
//! With extra hooks it writes only the launch's own scoped file, with the
//! installed hooks binary as a current binary would, so a run started before
//! an install keeps its extra hooks (#3547).
//!
//! Issue #3643: a Claude Code launch with a compact skill listing (see
//! `claude_step_settings`) passes a scoped file of its own instead of the
//! shared one. It holds the hooks the launch would otherwise pass, if any,
//! and the two skill-listing keys. The shared file never receives the keys.

use crate::commands::install::hook_block::{HookTarget, block, hook_target, reason};
use serde_json::{Map, Value};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};

/// The environment setting naming an optional Claude hooks settings file.
pub(crate) const EXTRA_HOOKS_FILE_ENV: &str = "AMPLIHACK_EXTRA_HOOKS_FILE";
// Claude's --settings file limit, including the final newline.
const MAX_CLAUDE_SETTINGS_BYTES: usize = 2 * 1024 * 1024;
/// Issue #3643: the share of the context window Claude Code reserves for the
/// skill listing, and the longest skill description it lists, for a launch
/// with a compact skill listing.
pub(crate) const SKILL_LISTING_BUDGET_FRACTION_KEY: &str = "skillListingBudgetFraction";
pub(crate) const SKILL_LISTING_MAX_DESC_CHARS_KEY: &str = "skillListingMaxDescChars";
const SKILL_LISTING_BUDGET_FRACTION: f64 = 0.0005;
const SKILL_LISTING_MAX_DESC_CHARS: u64 = 120;

/// Resolve against the caller's directory without following the file's final
/// component. Each agent still opens and validates the file at launch.
pub(crate) fn extra_hooks_path() -> std::io::Result<Option<PathBuf>> {
    let Some(value) = std::env::var_os(EXTRA_HOOKS_FILE_ENV) else {
        return Ok(None);
    };
    // A path that is not UTF-8 is never read as unset or lossy text: the
    // launch stops, and a detached recipe cannot carry it in its spec.
    let Some(text) = value.to_str() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{EXTRA_HOOKS_FILE_ENV} must name a UTF-8 path"),
        ));
    };
    let path = PathBuf::from(text);
    if path.as_os_str().is_empty() || path.is_absolute() {
        Ok(Some(path))
    } else {
        Ok(Some(std::env::current_dir()?.join(path)))
    }
}

/// Whether this Claude step runs in safe mode: the `--safe-mode` flag, the
/// inherited `CLAUDE_CODE_SAFE_MODE=1`, or the LiteLLM proxy form. Claude
/// does not run custom hooks there, so extra hooks are not applied.
pub(super) fn claude_safe_mode(extra_args: &[String]) -> bool {
    std::env::var_os("CLAUDE_CODE_SAFE_MODE").is_some_and(|value| value == "1")
        || amplihack_utils::litellm_proxy::proxy_requested()
        || extra_args
            .iter()
            .take_while(|arg| arg.as_str() != "--")
            .any(|arg| arg == "--safe-mode")
}

/// The launch file, relative to the amplihack home.
pub(crate) const LAUNCH_FILE: &str = "runtime/launch-hooks-settings.json";

/// The launch file of this process's amplihack home, when that home is
/// known and absolute (SR-11). Doctor reads it; nothing here creates it.
pub(crate) fn launch_file_path() -> Option<PathBuf> {
    super::contract_file::contract_home()
        .ok()
        .filter(|home| home.is_absolute())
        .map(|home| home.join(LAUNCH_FILE))
}

/// Whether and what to pass as `--settings`.
#[derive(Debug)]
pub(super) enum Inject {
    Path(PathBuf),
    Scoped(tempfile::TempPath),
    /// The amplihack home or `runtime/` is not private (SR-15). The one skip
    /// the user can fix, so the launch warns about it.
    NotPrivate,
    Skip(&'static str),
    Error(String),
}

/// Validated hooks from the optional caller settings file.
#[derive(Debug)]
pub(super) struct ExtraHooks {
    path: PathBuf,
    events: Map<String, Value>,
    ignored_keys: Vec<String>,
}

/// Everything [`prepare_with`] decides on.
pub(super) struct Inputs<'a> {
    pub binary_name: &'a str,
    pub extra_args: &'a [String],
    /// The LiteLLM proxy (safe mode) is in use; it passes
    /// `--setting-sources ""` and keeps its own behaviour.
    pub proxy: bool,
    /// This binary is older than the install stamp (#1526). Only extra hooks
    /// with handlers are applied then, in the scoped file (#3547).
    pub newer_stamp: bool,
    pub target: Option<&'a HookTarget>,
    pub amplihack_home: &'a Path,
    pub extra_hooks: Option<&'a ExtraHooks>,
    /// Issue #3643: the launch's own settings file carries the two
    /// skill-listing keys.
    pub compact_skill_listing: bool,
}

/// Whether the user passed `--settings` (either form) before a literal `--`.
pub(super) fn user_passed_settings(extra_args: &[String]) -> bool {
    extra_args
        .iter()
        .take_while(|arg| arg.as_str() != "--")
        .any(|arg| arg == "--settings" || arg.starts_with("--settings="))
}

/// The production [`prepare_with`], with its inputs read from this process.
pub(super) fn prepare(
    binary_name: &str,
    extra_args: &[String],
    extra_hooks: Option<&ExtraHooks>,
    compact_skill_listing: bool,
) -> Inject {
    if binary_name != "claude" {
        return Inject::Skip("not claude");
    }
    let skipped = |why| {
        if compact_skill_listing {
            skill_listing_not_applied(why);
        }
        settle_skip(Inject::Skip(why), extra_hooks)
    };
    let Ok(amplihack_home) = super::contract_file::contract_home() else {
        return skipped("no amplihack home");
    };
    if !amplihack_home.is_absolute() {
        return skipped("amplihack home is not absolute");
    }
    let proxy = amplihack_utils::litellm_proxy::proxy_requested();
    // An unreadable stamp counts as newer: never write over a newer install.
    let newer_stamp = !crate::commands::install::binary_is_current();
    let configured = extra_hooks.is_some_and(ExtraHooks::has_handlers);
    // An older binary with extra hooks uses the installed hooks binary, as
    // the user's settings do, so each amplihack hook runs once (#3547).
    let target = if proxy || (!configured && (newer_stamp || user_passed_settings(extra_args))) {
        None
    } else {
        hook_target()
    };
    let inject = prepare_with(&Inputs {
        binary_name,
        extra_args,
        proxy,
        newer_stamp,
        target: target.as_ref(),
        amplihack_home: &amplihack_home,
        extra_hooks,
        compact_skill_listing,
    });
    settle_skip(inject, extra_hooks)
}

/// Issue #3643: one notice when a launch with a compact skill listing cannot
/// carry the keys. The launch goes on without them.
fn skill_listing_not_applied(reason: &str) {
    append_launch_notice(&format!(
        "amplihack: {} not applied: {reason}",
        super::claude_step_settings::SKILL_LISTING_ENV
    ));
}

/// Decides what a launch that cannot pass its settings file does.
///
/// With extra hooks configured, every reason the file is not passed (no
/// hooks binary, a runtime directory that is not private, no amplihack home)
/// stops the launch with an error naming the extra hooks
/// file: the operator asked for those hooks, and a step that ran without
/// them would drop them silently (#3457, point 3). Claude safe mode is the
/// one exception, and it is reported by name before this is reached. Without
/// extra hooks nothing changes: the launch goes on without `--settings`.
pub(super) fn settle_skip(inject: Inject, extra_hooks: Option<&ExtraHooks>) -> Inject {
    let why = match &inject {
        Inject::Skip(why) => *why,
        Inject::NotPrivate => "the launch settings directory is not private",
        _ => return inject,
    };
    match extra_hooks {
        Some(extra) if extra.has_handlers() => Inject::Error(format!(
            "cannot apply extra hooks file {}: {why}",
            extra.path.display()
        )),
        _ => inject,
    }
}

/// Writes the launch file when it applies and returns its path, or why no
/// `--settings` is passed. A failed write logs one warning; the launch goes
/// on without the flag. A binary older than the install stamp writes only a
/// scoped file for extra hooks with handlers, never the shared file.
pub(super) fn prepare_with(i: &Inputs<'_>) -> Inject {
    if i.binary_name != "claude" {
        return Inject::Skip("not claude");
    }
    if i.proxy {
        if i.compact_skill_listing {
            skill_listing_not_applied("the LiteLLM proxy is in use");
        }
        return Inject::Skip("LiteLLM proxy in use");
    }
    let extra = i.extra_hooks.filter(|extra| extra.has_handlers());
    let caller_settings = user_passed_settings(i.extra_args);
    if i.compact_skill_listing && caller_settings {
        skill_listing_not_applied("the caller passed --settings, which takes precedence");
    }
    // The caller's own settings take precedence over the skill-listing keys.
    let compact = i.compact_skill_listing && !caller_settings;
    if extra.is_none() && caller_settings {
        eprintln!(
            "amplihack: you passed --settings, so amplihack does not add its hooks settings \
             file; ~/.claude/settings.json still holds the hooks."
        );
        return Inject::Skip("user passed --settings");
    }
    if i.newer_stamp && extra.is_none() {
        return keys_only(i, compact, "older binary than the install stamp");
    }
    let Some(target) = i.target else {
        // Extra hooks without a hooks binary stop the launch, as before.
        if extra.is_some() {
            return Inject::Skip("no hooks binary");
        }
        return keys_only(i, compact, "no hooks binary");
    };
    if !home_is_private(i.amplihack_home) {
        if compact {
            skill_listing_not_applied("the launch settings directory is not private");
        }
        return Inject::NotPrivate;
    }
    let path = i.amplihack_home.join(LAUNCH_FILE);
    if let Some(extra) = extra {
        let settings = match scoped_settings(target, extra, compact) {
            Ok(settings) => settings,
            Err(error) => return Inject::Error(error),
        };
        return match write_scoped(&path, &settings) {
            Ok(path) => Inject::Scoped(path),
            Err(WriteError::NotPrivate) => Inject::NotPrivate,
            Err(WriteError::Io(why)) => Inject::Error(format!(
                "could not write extra hook launch settings in {}: {why}",
                i.amplihack_home.display()
            )),
        };
    }
    if compact {
        let mut settings = Map::new();
        settings.insert("hooks".to_string(), block(target));
        match write_compact_scoped(&path, settings) {
            Ok(path) => return Inject::Scoped(path),
            // The shared file below is passed as it would be without the keys.
            Err(reason) => skill_listing_not_applied(&reason),
        }
    }
    match write_if_changed(&path, target) {
        Ok(()) => Inject::Path(path),
        Err(WriteError::NotPrivate) => Inject::NotPrivate,
        Err(WriteError::Io(reason)) => {
            tracing::warn!("launch hooks settings file not written: {reason}");
            eprintln!(
                "amplihack: warning: {} not written ({reason}); launching without it.",
                path.display()
            );
            Inject::Skip("write failed")
        }
    }
}

pub(super) enum WriteError {
    NotPrivate,
    Io(String),
}

/// Issue #3643: a launch that passes no hooks file passes a scoped file
/// holding only the skill-listing keys when `compact` is set. Otherwise, or
/// when that file cannot be written, the launch's outcome is `Skip(reason)`.
fn keys_only(i: &Inputs<'_>, compact: bool, reason: &'static str) -> Inject {
    if !compact {
        return Inject::Skip(reason);
    }
    if !home_is_private(i.amplihack_home) {
        skill_listing_not_applied("the launch settings directory is not private");
        return Inject::Skip(reason);
    }
    match write_compact_scoped(&i.amplihack_home.join(LAUNCH_FILE), Map::new()) {
        Ok(path) => Inject::Scoped(path),
        Err(why) => {
            skill_listing_not_applied(&why);
            Inject::Skip(reason)
        }
    }
}

/// Adds the two skill-listing keys to `settings`, as JSON numbers.
fn add_skill_listing_keys(settings: &mut Map<String, Value>) {
    settings.insert(
        SKILL_LISTING_BUDGET_FRACTION_KEY.to_string(),
        serde_json::json!(SKILL_LISTING_BUDGET_FRACTION),
    );
    settings.insert(
        SKILL_LISTING_MAX_DESC_CHARS_KEY.to_string(),
        serde_json::json!(SKILL_LISTING_MAX_DESC_CHARS),
    );
}

/// Writes `settings` with the skill-listing keys to the launch's own scoped
/// file, or says why it could not.
fn write_compact_scoped(
    path: &Path,
    mut settings: Map<String, Value>,
) -> Result<tempfile::TempPath, String> {
    add_skill_listing_keys(&mut settings);
    let bytes = settings_bytes(&Value::Object(settings))
        .map_err(|e| format!("the settings could not be serialised: {:?}", e.classify()))?;
    if bytes.len() > MAX_CLAUDE_SETTINGS_BYTES {
        return Err(format!(
            "the settings are {} bytes, over the {MAX_CLAUDE_SETTINGS_BYTES} bytes Claude accepts",
            bytes.len()
        ));
    }
    write_scoped(path, &bytes).map_err(|error| match error {
        WriteError::NotPrivate => "the launch settings directory is not private".to_string(),
        WriteError::Io(why) => format!("the launch settings file was not written: {why}"),
    })
}

/// The amplihack home must be a real directory owned by this user that no
/// group or other user can write (SR-15).
#[cfg(unix)]
pub(super) fn home_is_private(home: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::symlink_metadata(home).is_ok_and(|m| {
        m.is_dir() && m.uid() == amplihack_utils::secure_files::euid() && m.mode() & 0o022 == 0
    })
}

#[cfg(not(unix))]
pub(super) fn home_is_private(_home: &Path) -> bool {
    false
}

/// Creates or checks `runtime/` (0700, ours, not a symlink), tightening a
/// directory of ours that an older install left at a wider mode.
#[cfg(unix)]
pub(super) fn private_runtime_dir(dir: &Path) -> Result<(), WriteError> {
    use amplihack_utils::secure_files::{ensure_private_dir, euid};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if ensure_private_dir(dir).is_ok() {
        return Ok(());
    }
    let meta = std::fs::symlink_metadata(dir).map_err(|_| WriteError::NotPrivate)?;
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != euid() {
        return Err(WriteError::NotPrivate);
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
        .map_err(|e| WriteError::Io(format!("runtime dir mode not set: {}", e.kind())))?;
    tracing::info!("tightened {} to mode 0700", dir.display());
    ensure_private_dir(dir).map_err(|_| WriteError::NotPrivate)
}

#[cfg(not(unix))]
pub(super) fn private_runtime_dir(_dir: &Path) -> Result<(), WriteError> {
    Err(WriteError::NotPrivate)
}

#[cfg(unix)]
fn write_if_changed(path: &Path, target: &HookTarget) -> Result<(), WriteError> {
    use amplihack_utils::secure_files::{read_bounded_nofollow, write_private_atomic};
    let dir = path.parent().ok_or(WriteError::NotPrivate)?;
    private_runtime_dir(dir)?;
    let bytes = settings_bytes(&serde_json::json!({ "hooks": block(target) }))
        .map_err(|e| WriteError::Io(format!("serialise: {:?}", e.classify())))?;
    let limit = bytes.len() as u64 + 1;
    if let Ok(Some((current, _))) = read_bounded_nofollow(path, limit)
        && current == bytes
    {
        return Ok(());
    }
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or(WriteError::NotPrivate)?;
    write_private_atomic(dir, name, &bytes).map_err(|e| WriteError::Io(reason(&e)))
}

#[cfg(not(unix))]
fn write_if_changed(_path: &Path, _target: &HookTarget) -> Result<(), WriteError> {
    Err(WriteError::NotPrivate)
}

fn settings_bytes(settings: &Value) -> serde_json::Result<Vec<u8>> {
    let mut bytes = serde_json::to_vec_pretty(settings)?;
    bytes.push(b'\n');
    Ok(bytes)
}

const SCOPED_PREFIX: &str = "launch-hooks-";

/// Removes per-launch files whose launcher no longer exists. A launcher
/// killed outright cannot run its `TempPath` drop, so each launch clears
/// what earlier ones left. The owner's process id is part of the name; a
/// file whose process is alive (or whose name does not carry one) is kept.
#[cfg(unix)]
fn sweep_stale_scoped(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(rest) = name
            .to_str()
            .and_then(|n| n.strip_prefix(SCOPED_PREFIX))
            .and_then(|n| n.strip_suffix(".json"))
        else {
            continue;
        };
        let Some(pid) = rest
            .split('-')
            .next()
            .and_then(|p| p.parse::<libc::pid_t>().ok())
            .filter(|pid| *pid > 0)
        else {
            continue;
        };
        // SAFETY: signal 0 only checks that the process exists.
        let gone = unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        if gone && entry.file_type().is_ok_and(|t| t.is_file()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

// The shared file is still used by unconfigured launches. Give each child
// that takes extra hooks its own settings, held until the child exits.
#[cfg(unix)]
fn write_scoped(path: &Path, bytes: &[u8]) -> Result<tempfile::TempPath, WriteError> {
    use std::io::Write;
    let dir = path.parent().ok_or(WriteError::NotPrivate)?;
    private_runtime_dir(dir)?;
    sweep_stale_scoped(dir);
    let mut settings = tempfile::Builder::new()
        .prefix(&format!("{SCOPED_PREFIX}{}-", std::process::id()))
        .suffix(".json")
        .tempfile_in(dir)
        .map_err(|e| WriteError::Io(reason(&e)))?;
    settings
        .write_all(bytes)
        .map_err(|e| WriteError::Io(reason(&e)))?;
    Ok(settings.into_temp_path())
}

#[cfg(not(unix))]
fn write_scoped(_path: &Path, _bytes: &[u8]) -> Result<tempfile::TempPath, WriteError> {
    Err(WriteError::NotPrivate)
}

/// Read, validate, and retain only the hooks member of a caller settings file.
pub(super) fn load_extra_hooks(path: &Path) -> Result<ExtraHooks, String> {
    let object = read_settings(path, "extra hooks file")?;
    let ignored_keys = object
        .keys()
        .filter(|key| key.as_str() != "hooks")
        .cloned()
        .collect();
    let events = match object.get("hooks") {
        None => Map::new(),
        Some(hooks) => validate_hooks(hooks, path)?,
    };
    Ok(ExtraHooks {
        path: path.to_path_buf(),
        events,
        ignored_keys,
    })
}

fn read_settings(path: &Path, label: &str) -> Result<Map<String, Value>, String> {
    let context = format!("{label} {}", path.display());
    let file = open_extra_hooks(path).map_err(|error| format!("cannot open {context}: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("cannot inspect {context}: {error}"))?;
    if !metadata.is_file() {
        return Err(format!("{context} is not a regular file"));
    }
    #[cfg(unix)]
    {
        use crate::commands::install::hook_block::owner_refusal;
        use std::os::unix::fs::MetadataExt;
        if let Some(reason) = owner_refusal(metadata.uid(), amplihack_utils::secure_files::euid()) {
            return Err(format!("{context} is {reason}"));
        }
        if metadata.mode() & 0o022 != 0 {
            return Err(format!("{context} is writable by group or other users"));
        }
        if metadata.mode() & 0o400 == 0 {
            return Err(format!("{context} is not readable"));
        }
    }
    parse_settings(BufReader::new(file), &context)
}

fn parse_settings(reader: impl Read, context: &str) -> Result<Map<String, Value>, String> {
    // Keep the JSON grammar, but deserialize into the same duplicate-checking
    // tree used by recipe parsing before converting to a JSON map.
    let value: serde_yaml::Value = serde_json::from_reader(reader).map_err(|error| {
        let reason = if error.is_io() {
            "could not be read"
        } else if error.is_data() && error.to_string().starts_with("duplicate entry ") {
            "contains a duplicate JSON key"
        } else {
            "has invalid JSON"
        };
        format!(
            "{context} {reason} at line {}, column {}",
            error.line(),
            error.column()
        )
    })?;
    let value = serde_json::to_value(value).map_err(|_| format!("{context} has invalid JSON"))?;
    match value {
        Value::Object(object) => Ok(object),
        _ => Err(format!("{context} must contain a JSON object")),
    }
}

#[cfg(unix)]
fn open_extra_hooks(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|error| {
            if error.raw_os_error() == Some(libc::ELOOP) {
                amplihack_utils::secure_files::invalid("is a symlink")
            } else {
                error
            }
        })
}

#[cfg(not(unix))]
fn open_extra_hooks(_path: &Path) -> std::io::Result<std::fs::File> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "cannot verify file ownership on this platform",
    ))
}

impl ExtraHooks {
    pub(super) fn from_env(step: Option<&str>) -> anyhow::Result<Option<Self>> {
        let Some(path) = extra_hooks_path()? else {
            return Ok(None);
        };
        anyhow::ensure!(
            !path.as_os_str().is_empty(),
            "{EXTRA_HOOKS_FILE_ENV} names an empty file path"
        );
        let extra = load_extra_hooks(&path).map_err(anyhow::Error::msg)?;
        extra.report_ignored_keys(step);
        Ok(Some(extra))
    }

    fn report_ignored_keys(&self, step: Option<&str>) {
        use crate::commands::profile::limit_wait::{RECIPE_LOG_RELAY_ENV, append_recipe_log};

        if self.ignored_keys.is_empty() {
            return;
        }
        let step = step.map_or_else(String::new, |step| format!(" (step {step})"));
        let notice = format!(
            "amplihack: ignored settings keys in extra hooks file{step}: {:?}",
            self.ignored_keys
        );
        if std::env::var_os(RECIPE_LOG_RELAY_ENV).is_some() {
            match append_recipe_log(RECIPE_LOG_RELAY_ENV, &notice) {
                Ok(()) => return,
                Err(error) => eprintln!("amplihack: could not relay extra hook notice ({error})"),
            }
        }
        eprintln!("{notice}");
    }

    pub(super) fn has_handlers(&self) -> bool {
        self.events_with_handlers().next().is_some()
    }

    pub(super) fn events_with_handlers(&self) -> impl Iterator<Item = &str> {
        self.events.iter().filter_map(|(event, groups)| {
            groups
                .as_array()
                .is_some_and(|groups| {
                    groups.iter().any(|group| {
                        group["hooks"]
                            .as_array()
                            .is_some_and(|hooks| !hooks.is_empty())
                    })
                })
                .then_some(event.as_str())
        })
    }
}

pub(super) fn report_omissions(agent: &str, step: &str, events: &[&str]) {
    if !events.is_empty() {
        let events = events.join(",");
        let line =
            format!("amplihack: {agent} step {step} launched without extra hooks for {events}");
        append_launch_notice(&line);
    }
}

pub(crate) fn append_launch_notice(line: &str) {
    use crate::commands::profile::limit_wait::{
        RECIPE_LOG_ENV, RECIPE_LOG_RELAY_ENV, append_recipe_log,
    };

    let warning;
    let line = if std::env::var_os(RECIPE_LOG_ENV).is_some() {
        match append_recipe_log(RECIPE_LOG_ENV, line) {
            Ok(()) => return,
            Err(error) => {
                warning =
                    format!("amplihack: could not append to the recipe log ({error}). {line}");
                &warning
            }
        }
    } else {
        line
    };
    if std::env::var_os(RECIPE_LOG_RELAY_ENV).is_some() {
        match append_recipe_log(RECIPE_LOG_RELAY_ENV, line) {
            Ok(()) => return,
            Err(error) => {
                crate::commands::profile::end_client_line();
                eprintln!("amplihack: could not relay launch notice ({error})");
            }
        }
    }
    crate::commands::profile::end_client_line();
    eprintln!("{line}");
}

fn validate_hooks(value: &Value, path: &Path) -> Result<Map<String, Value>, String> {
    let invalid = |detail: &str| {
        format!(
            "extra hooks file {} has an invalid hooks schema: {detail}",
            path.display()
        )
    };
    let events = value
        .as_object()
        .ok_or_else(|| invalid("hooks must be an object"))?;
    for (event, groups) in events {
        if !CLAUDE_EVENTS.contains(&event.as_str()) {
            return Err(invalid(&format!("unknown event {event:?}")));
        }
        let groups = groups
            .as_array()
            .ok_or_else(|| invalid(&format!("{event} must be an array")))?;
        for group in groups {
            let handlers = group.get("hooks").and_then(Value::as_array);
            let valid_group = group.as_object().is_some_and(|group| {
                group.iter().all(|(key, value)| match key.as_str() {
                    "hooks" => true,
                    "matcher" => value.is_string(),
                    _ => false,
                })
            });
            let handlers = handlers.filter(|_| valid_group).ok_or_else(|| {
                invalid(&format!(
                    "{event} must contain matcher groups with a hooks array"
                ))
            })?;
            for handler in handlers {
                if !valid_command(handler) {
                    return Err(invalid(&format!(
                        "{event} contains an invalid command handler"
                    )));
                }
                if handler.get("if").is_some()
                    && !CLAUDE_CONDITIONAL_EVENTS.contains(&event.as_str())
                {
                    return Err(invalid(&format!("{event} does not support the `if` field")));
                }
            }
        }
    }
    Ok(events.clone())
}

// https://code.claude.com/docs/en/hooks#common-fields
const CLAUDE_CONDITIONAL_EVENTS: &[&str] = &[
    "PreToolUse",
    "PostToolUse",
    "PostToolUseFailure",
    "PermissionRequest",
    "PermissionDenied",
    "PreSkillShellCommand",
];

// Claude Code hook events.
const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "Setup",
    "UserPromptSubmit",
    "UserPromptExpansion",
    "PreSkillShellCommand",
    "PreToolUse",
    "PermissionRequest",
    "PermissionDenied",
    "PostToolUse",
    "PostToolUseFailure",
    "PostToolBatch",
    "Notification",
    "MessageDisplay",
    "SubagentStart",
    "SubagentStop",
    "TaskCreated",
    "TaskCompleted",
    "Stop",
    "StopFailure",
    "TeammateIdle",
    "InstructionsLoaded",
    "ConfigChange",
    "CwdChanged",
    "DirectoryAdded",
    "FileChanged",
    "WorktreeCreate",
    "WorktreeRemove",
    "PreCompact",
    "PostCompact",
    "PreModelSwitch",
    "PostModelSwitch",
    "Elicitation",
    "ElicitationResult",
    "SessionEnd",
];

fn valid_command(handler: &Value) -> bool {
    handler["type"] == "command"
        && handler["command"]
            .as_str()
            .is_some_and(|command| !command.trim().is_empty() && !command.contains('\0'))
        && handler.as_object().is_some_and(|handler| {
            handler.iter().all(|(key, value)| match key.as_str() {
                "type" | "command" => true,
                "if" | "statusMessage" => value.is_string(),
                "once" | "async" | "asyncRewake" => value.is_boolean(),
                "timeout" => value.as_f64().is_some_and(|seconds| seconds > 0.0),
                "shell" => matches!(value.as_str(), Some("bash" | "powershell")),
                "onFailure" => matches!(value.as_str(), Some("continue" | "block")),
                "args" => value.as_array().is_some_and(|args| {
                    args.iter()
                        .all(|arg| arg.as_str().is_some_and(|arg| !arg.contains('\0')))
                }),
                _ => false,
            })
        })
}

/// The launch settings file: amplihack's own hooks, then the extra hooks per
/// event, and the skill-listing keys when `compact` is set (#3643). Explicit
/// `--settings` sources stay on the command line, untouched.
fn scoped_settings(
    target: &HookTarget,
    extra: &ExtraHooks,
    compact: bool,
) -> Result<Vec<u8>, String> {
    let mut hooks = block(target);
    let own_events = hooks
        .as_object_mut()
        .expect("amplihack hooks are an object");
    for (event, groups) in &extra.events {
        let destination = event_groups(own_events, event);
        let mut seen = entries_in(destination);
        destination.extend(unique_groups(groups, &mut seen));
    }
    let mut settings = Map::new();
    settings.insert("hooks".to_string(), hooks);
    if compact {
        add_skill_listing_keys(&mut settings);
    }
    let bytes = settings_bytes(&Value::Object(settings)).map_err(|error| {
        format!(
            "could not serialize Claude settings for extra hooks file {}: {:?}",
            extra.path.display(),
            error.classify()
        )
    })?;
    if bytes.len() > MAX_CLAUDE_SETTINGS_BYTES {
        return Err(format!(
            "cannot apply extra hooks file {}: merged Claude settings are {} bytes, over the {MAX_CLAUDE_SETTINGS_BYTES} bytes (2 MiB) Claude accepts for --settings",
            extra.path.display(),
            bytes.len()
        ));
    }
    Ok(bytes)
}

fn event_groups<'a>(events: &'a mut Map<String, Value>, event: &str) -> &'a mut Vec<Value> {
    events
        .entry(event)
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("hook event is an array")
}

/// One hook entry within an event: its matcher and the whole hook object,
/// every field included. Two entries are the same only when both are equal.
#[derive(PartialEq)]
struct HookEntry {
    matcher: Option<String>,
    hook: Value,
}

fn unique_groups(groups: &Value, seen: &mut Vec<HookEntry>) -> Vec<Value> {
    let groups = groups.as_array().expect("validated hook event is an array");
    let mut unique = Vec::new();
    for group in groups {
        let matcher = group["matcher"].as_str();
        let mut filtered = group.clone();
        let handlers = filtered["hooks"]
            .as_array_mut()
            .expect("validated command array");
        handlers.retain(|hook| {
            let entry = HookEntry {
                matcher: matcher.map(str::to_owned),
                hook: hook.clone(),
            };
            let fresh = !seen.contains(&entry);
            if fresh {
                seen.push(entry);
            }
            fresh
        });
        if !handlers.is_empty() {
            unique.push(filtered);
        }
    }
    unique
}

fn entries_in(groups: &[Value]) -> Vec<HookEntry> {
    groups
        .iter()
        .flat_map(|group| {
            let matcher = group["matcher"].as_str().map(str::to_owned);
            group["hooks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(move |hook| HookEntry {
                    matcher: matcher.clone(),
                    hook: hook.clone(),
                })
        })
        .collect()
}
