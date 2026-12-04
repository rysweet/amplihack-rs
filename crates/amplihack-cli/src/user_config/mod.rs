//! Persistent user defaults (issue #1606): `~/.amplihack/config.toml` and a
//! project's `.amplihack/config.toml`.
//!
//! Precedence, per key, highest first: a command-line flag (applied by the
//! consumer) > the key's environment variable > the project file > the user
//! file > the legacy `~/.amplihack/config` JSON (only while its migration has
//! not completed) > the built-in default. The contract is
//! `docs/reference/user-config.md`.
//!
//! The getters below return what the files say and never fail: every consumer
//! keeps parsing its own environment variable exactly as before, so an
//! existing variable always wins and keeps its old meaning.

pub(crate) mod edit;
pub(crate) mod files;
pub(crate) mod load;
pub(crate) mod migrate;
pub(crate) mod safe;
pub(crate) mod schema;
pub(crate) mod schema_governor;

#[cfg(test)]
mod tests_home_check;
#[cfg(test)]
mod tests_lists;
#[cfg(test)]
mod tests_load;
#[cfg(test)]
mod tests_schema;

use std::fmt;
use std::path::{Path, PathBuf};

pub(crate) use load::{Effective, Entry, LoadCtx, load};
use safe::{display_path, display_safe};
pub(crate) use schema::Value;

/// An error from `amplihack config`, with the exit code it maps to.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ConfigError {
    #[error("{0}: unknown key")]
    UnknownKey(String),
    #[error("{key}: {reason}")]
    InvalidValue { key: String, reason: String },
    #[error("{0}: can only be set in the user file")]
    UserOnly(String),
    #[error("--project: not in a git repository")]
    NoProject,
    #[error("{path}: {reason}")]
    File { path: String, reason: String },
    #[error("{0}")]
    Runtime(String),
}

impl ConfigError {
    /// `2` for a usage error, `1` for a runtime or state error.
    pub(crate) fn exit_code(&self) -> i32 {
        match self {
            ConfigError::UnknownKey(_)
            | ConfigError::InvalidValue { .. }
            | ConfigError::UserOnly(_)
            | ConfigError::NoProject => 2,
            ConfigError::File { .. } | ConfigError::Runtime(_) => 1,
        }
    }
}

/// A problem found in a config file. Every part is escaped for printing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Diagnostic {
    pub path: String,
    pub key: Option<String>,
    pub reason: String,
}

impl Diagnostic {
    pub(crate) fn file(path: &Path, reason: String) -> Self {
        Self {
            path: display_path(path),
            key: None,
            reason: display_safe(&reason),
        }
    }

    pub(crate) fn key(path: &Path, key: &str, reason: String) -> Self {
        Self {
            path: display_path(path),
            key: Some(display_safe(key)),
            reason: display_safe(&reason),
        }
    }
}

impl fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "{}: {key}: {}", self.path, self.reason),
            None => write!(f, "{}: {}", self.path, self.reason),
        }
    }
}

/// Where an effective value came from. A command-line flag outranks all of
/// these, but it is applied by the consuming command and never loaded here.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    Env(&'static str),
    /// The variable is set but invalid; the value shown is the layers below.
    EnvInvalid {
        var: &'static str,
        reason: String,
    },
    Project(PathBuf),
    User(PathBuf),
    Legacy(PathBuf),
    Default,
}

impl Origin {
    /// The short label: `env`, `project`, `user`, `legacy`, `default`.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Origin::Env(_) | Origin::EnvInvalid { .. } => "env",
            Origin::Project(_) => "project",
            Origin::User(_) => "user",
            Origin::Legacy(_) => "legacy",
            Origin::Default => "default",
        }
    }
}

/// As printed after `# ` by `config list --show-origin`.
impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Origin::Default => f.write_str(self.label()),
            Origin::Env(var) => write!(f, "env ({var})"),
            Origin::EnvInvalid { reason, .. } => write!(f, "env (invalid: {reason})"),
            Origin::Project(path) | Origin::User(path) | Origin::Legacy(path) => {
                write!(f, "{} ({})", self.label(), display_path(path))
            }
        }
    }
}

/// Set (to anything non-empty) by the test helper
/// `tests/support/isolated_amplihack.rs` on every `amplihack` a test starts,
/// and never anywhere else.
pub(crate) const TEST_HOME_GUARD_ENV: &str = "AMPLIHACK_TEST_HOME_GUARD";

/// Whether this process is a test, or was started by one: unit tests always,
/// and anything with [`TEST_HOME_GUARD_ENV`] set.
fn test_guard() -> bool {
    cfg!(test) || std::env::var_os(TEST_HOME_GUARD_ENV).is_some_and(|v| !v.is_empty())
}

/// `$HOME`, when set and non-empty.
///
/// Under the test guard only a HOME inside the temp dir is used: a test must
/// never read or migrate the developer's real config (issue #1542, review of
/// #1647). A test that forgets to give its process a temp HOME then sees no
/// user config at all.
pub(crate) fn home_dir() -> Option<PathBuf> {
    match home_or_reason() {
        Ok(home) => Some(home),
        Err(reason) => {
            // Said once per process, on stderr, and only when the guard
            // discarded a HOME that is set: that is the case a guarded run
            // could otherwise mistake for a missing HOME. A HOME that is
            // genuinely unset needs no notice, and the command that reports
            // it must still print only its own line (issue #2783).
            if test_guard() && std::env::var_os("HOME").is_some_and(|home| !home.is_empty()) {
                static SAID: std::sync::Once = std::sync::Once::new();
                SAID.call_once(|| eprintln!("amplihack: {reason}"));
            }
            None
        }
    }
}

/// `$HOME`, or why there is no user config: HOME is unset, or the test guard
/// discarded it.
fn home_or_reason() -> Result<PathBuf, String> {
    let Some(home) = std::env::var_os("HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
    else {
        return Err("HOME is not set".to_string());
    };
    if test_guard() && !under_temp_dir(&home) {
        return Err(format!(
            "{TEST_HOME_GUARD_ENV} is set and HOME ({}) is outside the temp dir ({}); the user \
             config is not read or written",
            display_path(&home),
            display_path(&std::env::temp_dir())
        ));
    }
    Ok(home)
}

/// Why no user file applies, for an error message.
pub(crate) fn home_unavailable() -> String {
    home_or_reason()
        .err()
        .unwrap_or_else(|| "HOME is not set".to_string())
}

/// Whether the test guard forbids touching files under `path`: set, and
/// `path` outside the temp dir.
pub(crate) fn guard_forbids(path: &Path) -> bool {
    test_guard() && !under_temp_dir(path)
}

/// Whether `path` lies under a base the test home check accepts: the temp dir,
/// read on each call because tests change `TMPDIR`.
///
/// The unit tests of this library also accept `/var/tmp` and `/tmp` (issue
/// #2931): `scratch_base()` puts fixtures there when `TMPDIR` lies inside a
/// framework install, and neither folder holds a user's configuration. The
/// shipped binary keeps the temp dir alone, whatever its environment says.
fn under_temp_dir(path: &Path) -> bool {
    #[cfg_attr(not(test), allow(unused_mut))]
    let mut bases = vec![std::env::temp_dir()];
    #[cfg(test)]
    bases.extend(test_build_bases().iter().cloned());
    under_any(path, &bases)
}

/// `/var/tmp` and `/tmp`, as written and resolved, for [`under_temp_dir`] in
/// the library's own tests. Computed once: neither changes during a run, and
/// neither is read from the environment.
#[cfg(test)]
fn test_build_bases() -> &'static [PathBuf] {
    static BASES: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    BASES.get_or_init(|| {
        let mut bases = Vec::new();
        for literal in ["/var/tmp", "/tmp"] {
            let literal = PathBuf::from(literal);
            if let Ok(canonical) = literal.canonicalize()
                && canonical != literal
            {
                bases.push(canonical);
            }
            bases.push(literal);
        }
        bases
    })
}

/// Whether `path` lies under one of `bases`, compared by component after
/// links are resolved.
///
/// A `..` component is refused before any comparison. The deepest ancestor
/// that exists is resolved and the rest of the path appended, so a leaf that
/// is not made yet is judged by where it would be made. An entry that exists
/// and cannot be resolved (a dangling link, a loop) is refused: where it leads
/// is unknown.
pub(crate) fn under_any(path: &Path, bases: &[PathBuf]) -> bool {
    use std::path::Component;
    if path.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Some(resolved) = resolve_deepest_existing(path) else {
        return false;
    };
    bases.iter().any(|base| {
        let base = base.canonicalize().unwrap_or_else(|_| base.clone());
        resolved.starts_with(&base)
    })
}

/// `path` with its deepest existing ancestor resolved, or `None` when an
/// ancestor exists and cannot be resolved, or none exists.
fn resolve_deepest_existing(path: &Path) -> Option<PathBuf> {
    let mut rest = Vec::new();
    let mut current = path;
    loop {
        if current.symlink_metadata().is_ok() {
            let mut resolved = current.canonicalize().ok()?;
            resolved.extend(rest.iter().rev());
            return Some(resolved);
        }
        rest.push(current.file_name()?);
        current = current.parent()?;
    }
}

/// Load the config the way this process sees it: `$HOME`, the process
/// environment, the project file for `cwd`, and the migration enabled.
pub(crate) fn load_for(cwd: &Path) -> Effective {
    let read_project = !test_guard() || under_temp_dir(cwd);
    load(&LoadCtx {
        home: home_dir(),
        cwd: cwd.to_path_buf(),
        read_project,
        env: &|name| std::env::var(name).ok(),
        migrate: true,
    })
}

/// [`load_for`] for keys that only the user file can set.
pub(crate) fn load_user_only() -> Effective {
    load(&LoadCtx {
        home: home_dir(),
        cwd: PathBuf::from("/"),
        read_project: false,
        env: &|name| std::env::var(name).ok(),
        migrate: true,
    })
}

/// Selection for assets a tool discovers. Framework staging stays complete.
pub(crate) fn list_selection() -> amplihack_utils::list_selection::ListSelection {
    use amplihack_utils::list_selection::{ListSelection, ListSet};

    let config = load_user_only();
    let set = config
        .entry("lists.set")
        .value
        .as_ref()
        .and_then(Value::as_text)
        .and_then(|value| value.parse::<ListSet>().ok())
        .unwrap_or_default();
    let enabled = config
        .entry("lists.enabled")
        .value
        .as_ref()
        .and_then(Value::as_list)
        .unwrap_or_default()
        .iter()
        .filter_map(|value| value.parse().ok());
    ListSelection::new(set, enabled)
}

/// What the user config says about `agent.binary` for a run in `cwd`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentBinaryConfig {
    /// No user config file could be read.
    NotRead,
    /// The user config file was read and does not set `agent.binary`.
    Unset,
    Set(String),
}

/// The configured `agent.binary` for a run in `cwd`, from the files only.
pub(crate) fn configured_agent_binary(cwd: &Path) -> AgentBinaryConfig {
    let effective = load_for(cwd);
    if let Some(value) = effective
        .file_value("agent.binary")
        .and_then(Value::as_text)
    {
        return AgentBinaryConfig::Set(value.to_string());
    }
    let readable = effective
        .user_file
        .as_deref()
        .is_some_and(|path| matches!(safe::read_bounded(path), Ok(Some(_))));
    if readable {
        AgentBinaryConfig::Unset
    } else {
        AgentBinaryConfig::NotRead
    }
}

/// The overflow harnesses for an agent step in `cwd`, in order (issue
/// #1621): `AMPLIHACK_OVERFLOW_HARNESSES`, else `agent.overflow_harnesses`.
/// Empty when neither is set, or either says `off` or `none`, which is
/// today's behaviour. A value that fails validation is reported by the load
/// and counts as unset.
pub(crate) fn overflow_harnesses(cwd: &Path) -> Vec<String> {
    load_for(cwd)
        .entry("agent.overflow_harnesses")
        .value
        .as_ref()
        .and_then(Value::as_list)
        .map(<[String]>::to_vec)
        .unwrap_or_default()
}

/// The configured `paths.home`, from the user file only. The caller checks
/// that it is still an existing directory this user owns.
pub(crate) fn configured_home() -> Option<PathBuf> {
    load_user_only()
        .file_value("paths.home")
        .and_then(Value::as_text)
        .map(PathBuf::from)
}

/// The saved NODE_OPTIONS consent (`node.heap_consent`, or the legacy file's
/// while its migration has not completed).
pub(crate) fn heap_consent() -> Option<bool> {
    load_user_only()
        .file_value("node.heap_consent")
        .and_then(Value::as_bool)
}

/// The configured `node.max_old_space_mb` override.
pub(crate) fn max_old_space_mb() -> Option<u64> {
    load_user_only()
        .file_value("node.max_old_space_mb")
        .and_then(Value::as_int)
}

/// `recipe.verbose` from the files (default `false`).
pub(crate) fn recipe_verbose(cwd: &Path) -> bool {
    load_for(cwd)
        .file_value("recipe.verbose")
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// `recipe.step_timeout` from the files.
pub(crate) fn recipe_step_timeout(cwd: &Path) -> Option<u64> {
    load_for(cwd)
        .file_value("recipe.step_timeout")
        .and_then(Value::as_int)
}

/// The effective `text.routing` (issue #3247): `false` only for `off`. The
/// value comes from the same code the hook program reads it with.
pub(crate) fn routing_text_on(cwd: &Path) -> bool {
    load_for(cwd)
        .entry("text.routing")
        .value
        .as_ref()
        .and_then(Value::as_text)
        != Some("off")
}

/// `recipe.detach = "tmux"` from the files: whether `recipe run` detaches
/// when neither `--detach` nor `--no-detach` is given.
pub(crate) fn recipe_detach(cwd: &Path) -> bool {
    load_for(cwd)
        .entry("recipe.detach")
        .value
        .as_ref()
        .and_then(Value::as_text)
        == Some("tmux")
}

/// The effective `recipe.tmux_session_pattern` (the default when unset).
pub(crate) fn tmux_session_pattern(cwd: &Path) -> String {
    load_for(cwd)
        .entry("recipe.tmux_session_pattern")
        .value
        .as_ref()
        .and_then(Value::as_text)
        .unwrap_or(schema::DEFAULT_SESSION_PATTERN)
        .to_string()
}

/// The configured `recipe.log_dir`, from the user file only.
pub(crate) fn recipe_log_dir() -> Option<PathBuf> {
    load_user_only()
        .file_value("recipe.log_dir")
        .and_then(Value::as_text)
        .map(PathBuf::from)
}

/// The key an installation adds dangerous-command entries with (#2589).
pub(crate) const POLICY_DENY_COMMANDS: &str = "policy.deny_commands";

/// The dangerous-command entries this installation adds to amplihack's
/// shipped list, from the user file only (issue #2589).
///
/// Never fails: a missing, unreadable, insecure or invalid user file
/// contributes no entry, and the shipped defaults, which live in code, are
/// written either way. The diagnostics `load` raises are printed once per
/// process on stderr, so a rejected entry is not silent.
pub(crate) fn policy_deny_commands() -> Vec<String> {
    // Quietly: this runs on the launch path, where stderr is the channel the
    // agent and the tests read, and a HOME the test guard discards is not a
    // problem to report here. No HOME means no additions, and the shipped
    // defaults, which live in code, are written either way.
    load(&LoadCtx {
        home: home_or_reason().ok(),
        cwd: PathBuf::from("/"),
        read_project: false,
        env: &|name| std::env::var(name).ok(),
        migrate: false,
    })
    .file_value(POLICY_DENY_COMMANDS)
    .and_then(Value::as_list)
    .map(<[String]>::to_vec)
    .unwrap_or_default()
}

/// `orchestrator.max_depth` from the files. Consumers apply it only where the
/// built-in default applied before, below `AMPLIHACK_MAX_DEPTH` and any
/// sealed tree ceiling.
pub(crate) fn max_depth(cwd: &Path) -> Option<u32> {
    load_for(cwd)
        .file_value("orchestrator.max_depth")
        .and_then(Value::as_int)
        .and_then(|depth| u32::try_from(depth).ok())
}

/// The key that turns the rotator's daily session archive on or off.
pub(crate) const SESSIONS_DAILY_ARCHIVE: &str = "sessions.daily_archive";
/// Days for `sessions archive` and the daily run, unless `--days` is given.
pub(crate) const SESSIONS_ARCHIVE_DAYS: &str = "sessions.archive_days";
/// DEST for `sessions archive`, `restore` and the daily run, unless
/// `--dest` is given.
pub(crate) const SESSIONS_ARCHIVE_DEST: &str = "sessions.archive_dest";

/// `sessions.daily_archive` (default `true`), for the rotator's daily
/// `sessions archive --apply` run (issue #1746); see [`sessions_key`].
pub(crate) fn sessions_daily_archive(home: &Path) -> Result<bool, String> {
    Ok(sessions_key(home, SESSIONS_DAILY_ARCHIVE)?
        .and_then(|value| value.as_bool())
        .unwrap_or(true))
}

/// The key that marks a supervised session as standing (issue #2912).
pub(crate) const AGENT_STANDING: &str = "agent.standing";

/// `agent.standing` (default `false`), read by the `amplihack claude
/// --supervise` wrapper to decide whether to relaunch its session with
/// `claude --continue` after the process exits (issue #2912).
///
/// The caller reads an `Err` as `false` and warns, so a file it cannot make
/// sense of never turns relaunching on.
pub(crate) fn agent_standing(home: &Path) -> Result<bool, String> {
    Ok(sessions_key(home, AGENT_STANDING)?
        .and_then(|value| value.as_bool())
        .unwrap_or(false))
}

/// One user-file key from `<home>/.amplihack/config.toml`, or `None` when
/// the file does not set it (issue #1746). Named for the `sessions.*` keys
/// it was written for; `agent.standing` reads the same way (issue #2912).
/// The project file is not read, so only a user-only key belongs here. The
/// command and the rotator call this each time they need the key, so a
/// running rotator follows `config set` without a restart, and both always
/// use the same values.
///
/// Fails closed, because the archive removes files and a wrong DEST splits
/// the archive: `Err` with the reason when the user file cannot be read or
/// parsed, when it holds an invalid value for `name` or is writable by
/// others, or when the test guard forbids `home`. The caller then does not
/// run.
pub(crate) fn sessions_key(home: &Path, name: &str) -> Result<Option<Value>, String> {
    if guard_forbids(home) {
        return Err(format!(
            "{TEST_HOME_GUARD_ENV} is set and HOME ({}) is outside the temp dir",
            display_path(home)
        ));
    }
    let effective = load(&LoadCtx {
        home: Some(home.to_path_buf()),
        cwd: PathBuf::from("/"),
        read_project: false,
        env: &|_| None,
        migrate: false,
    });
    let user = display_path(&files::user_file(home));
    let problem = effective
        .diagnostics
        .iter()
        .find(|d| d.path == user && d.key.as_deref().is_none_or(|key| key == name));
    if let Some(d) = problem {
        return Err(d.to_string());
    }
    Ok(effective.file_value(name).cloned())
}

/// Save `consent` as `node.heap_consent` in the user file, without syncing it
/// to disk. Only the launch-path consent save calls this; see the module
/// comment of [`edit`] (issue #1992) for why the sync is skipped. The key is
/// fixed here rather than passed in, so no other key can reach the unsynced
/// write in any build.
pub(crate) fn save_heap_consent_nosync(consent: bool) -> Result<PathBuf, ConfigError> {
    let def = schema::known_key("node.heap_consent")?;
    let value = Value::Bool(consent);
    let home = home_dir().ok_or_else(|| {
        ConfigError::Runtime(format!("{}; cannot find the user file", home_unavailable()))
    })?;
    let path = files::user_file(&home);
    edit::set_value_nosync(&path, def, &value)?;
    edit::tighten_owned_dir(&home.join(".amplihack"));
    Ok(path)
}
