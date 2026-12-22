//! Issue #3827: amplihack's hooks for an `amplihack agy` launch.
//!
//! agy reads hooks from `<workspace>/.agents/hooks.json` and from
//! `~/.gemini/config/hooks.json` (<https://antigravity.google/docs/hooks.md>).
//! The file is an object keyed by hook name; each value holds event arrays.
//! amplihack owns one key, [`OWNED_KEY`], and never touches the others.
//!
//! At launch, before agy starts, amplihack writes its entry into the step's
//! working directory with [`reconcile`]: under a lock on the `.agents`
//! folder, refusing a linked folder or file and a file that is not a JSON
//! object, by an atomic rename, and read back afterwards. A file that already
//! holds the same entry is not rewritten. When agy's global file already
//! holds amplihack's entry, the workspace write is skipped so that no hook
//! runs twice. When amplihack creates the file in a git checkout, the file is
//! added to the checkout's `info/exclude`, so a recipe worktree does not
//! commit it. A file the user already had is merged and not excluded.
//!
//! The entry stays after agy exits: removing it could take the hooks from
//! another launch running in the same folder, and the entry is the same
//! for every launch with the same hooks binary.
//!
//! Each hook is `env AMPLIHACK_HOOK_PROTOCOL=agy <amplihack-hooks> <sub>`;
//! `amplihack-hooks` maps the payloads and answers (`protocol/agy.rs`).
//! Timeouts are in seconds, as agy reads them. agy matches tool hooks by its
//! own tool names, so tool hooks use the `*` matcher and amplihack's check
//! reads the tool name itself.
//!
//! | amplihack (Claude Code) event | agy event      |
//! |-------------------------------|----------------|
//! | `SessionStart`                | `SessionStart` |
//! | `PreToolUse`                  | `PreToolUse`   |
//! | `PostToolUse`                 | `PostToolUse`  |
//! | `Stop`                        | `Stop`         |
//!
//! agy has no event for `UserPromptSubmit`, `SessionEnd`, `PreCompact` or
//! `StopFailure`, and runs no hook in the background, so those entries of
//! amplihack's table have no equivalent (`docs/reference/agy-agent-binary.md`).

use crate::commands::install::hook_block::{TableHook, hook_target, quoted_hooks_binary, table};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The hook name amplihack's entry has in a `hooks.json` file.
pub(crate) const OWNED_KEY: &str = "amplihack";
/// The workspace hooks folder and file, relative to the working directory.
pub(crate) const AGENTS_DIR: &str = ".agents";
pub(crate) const HOOKS_FILE: &str = "hooks.json";
/// The global hooks file, relative to the user's home.
pub(crate) const GLOBAL_FILE: &str = ".gemini/config/hooks.json";

/// agy's event for an entry of amplihack's hook table, `None` when agy has
/// none.
pub(crate) fn agy_event(hook: &TableHook) -> Option<&'static str> {
    if hook.background {
        return None;
    }
    Some(match hook.event {
        "SessionStart" => "SessionStart",
        "PreToolUse" => "PreToolUse",
        "PostToolUse" => "PostToolUse",
        "Stop" => "Stop",
        _ => return None,
    })
}

/// The entries of amplihack's hook table that agy has no event for.
#[cfg(test)]
pub(crate) fn without_equivalent() -> Vec<TableHook> {
    table()
        .into_iter()
        .filter(|hook| agy_event(hook).is_none())
        .collect()
}

/// amplihack's entry for `hooks.json`: agy's events, in table order. Tool
/// events take matcher groups; the others take handlers directly.
pub(crate) fn owned_entry(bin: &Path) -> Value {
    let quoted = quoted_hooks_binary(bin);
    let mut events = Map::new();
    for hook in table() {
        let Some(event) = agy_event(&hook) else {
            continue;
        };
        let mut handler = Map::new();
        handler.insert("type".into(), json!("command"));
        handler.insert(
            "command".into(),
            json!(format!(
                "env AMPLIHACK_HOOK_PROTOCOL=agy {quoted} {}",
                hook.subcommand
            )),
        );
        if let Some(secs) = hook.timeout_secs {
            handler.insert("timeout".into(), json!(secs));
        }
        let item = if matches!(event, "PreToolUse" | "PostToolUse") {
            json!({"matcher": "*", "hooks": [Value::Object(handler)]})
        } else {
            Value::Object(handler)
        };
        let slot = events
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(items) = slot {
            items.push(item);
        }
    }
    Value::Object(events)
}

/// `original` with amplihack's entry set to `desired` and every other key
/// kept.
pub(crate) fn merged(original: Option<Value>, desired: &Value) -> Result<Value> {
    let mut value = original.unwrap_or_else(|| json!({}));
    let map = value
        .as_object_mut()
        .context("agy hooks.json must hold a JSON object; repair it by hand")?;
    map.insert(OWNED_KEY.to_string(), desired.clone());
    Ok(value)
}

/// What [`reconcile`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reconciled {
    /// The file did not exist before.
    pub created: bool,
    /// The file was written.
    pub written: bool,
}

/// The JSON in `path`, `None` when it does not exist. A link, a file that is
/// not regular and text that is not JSON are refused.
fn regular_json(path: &Path) -> Result<Option<Value>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            ensure!(
                meta.is_file() && !meta.file_type().is_symlink(),
                "refusing {}: it is not a regular file",
                path.display()
            );
            let value = serde_json::from_slice(&fs::read(path)?).with_context(|| {
                format!("{} is not valid JSON; repair it by hand", path.display())
            })?;
            Ok(Some(value))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Holds an exclusive lock on the hooks folder while it lives.
struct FolderLock(fs::File);

impl FolderLock {
    fn take(dir: &Path) -> Result<Self> {
        let file = fs::File::open(dir)
            .with_context(|| format!("cannot open {} to lock it", dir.display()))?;
        fs2::FileExt::lock_exclusive(&file)
            .with_context(|| format!("cannot lock {}", dir.display()))?;
        Ok(Self(file))
    }
}

impl Drop for FolderLock {
    fn drop(&mut self) {
        let _ = fs2::FileExt::unlock(&self.0);
    }
}

/// Creates `dir` when it does not exist, and refuses a link or a file in its
/// place.
pub(crate) fn plain_dir(dir: &Path) -> Result<()> {
    fs::create_dir_all(dir).with_context(|| format!("cannot create {}", dir.display()))?;
    let meta = fs::symlink_metadata(dir)?;
    ensure!(
        meta.is_dir() && !meta.file_type().is_symlink(),
        "refusing {}: it is not a plain folder",
        dir.display()
    );
    Ok(())
}

/// Sets amplihack's entry in the `hooks.json` inside `dir` (an `.agents`
/// folder or agy's global config folder) to `desired`; see the module
/// documentation.
pub(crate) fn reconcile(dir: &Path, desired: &Value) -> Result<Reconciled> {
    plain_dir(dir)?;
    let _lock = FolderLock::take(dir)?;
    let path = dir.join(HOOKS_FILE);
    let original = regular_json(&path)?;
    let created = original.is_none();
    if original.as_ref().and_then(|v| v.get(OWNED_KEY)) == Some(desired) {
        return Ok(Reconciled {
            created,
            written: false,
        });
    }
    let value = merged(original.clone(), desired)?;
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    if original.is_some() {
        staged
            .as_file()
            .set_permissions(fs::metadata(&path)?.permissions())?;
    }
    staged.write_all(serde_json::to_string_pretty(&value)?.as_bytes())?;
    staged.write_all(b"\n")?;
    staged.as_file().sync_all()?;
    ensure!(
        regular_json(&path)? == original,
        "{} changed while amplihack was writing it; launch again",
        path.display()
    );
    staged
        .persist(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    ensure!(
        regular_json(&path)? == Some(value),
        "{} did not hold amplihack's hooks after writing",
        path.display()
    );
    Ok(Reconciled {
        created,
        written: true,
    })
}

/// Takes amplihack's entry out of the `hooks.json` inside `dir`, and says
/// whether there was one. Other hooks stay; a file left with none is removed.
pub(crate) fn remove_owned(dir: &Path) -> Result<bool> {
    let path = dir.join(HOOKS_FILE);
    if !dir.is_dir() || regular_json(&path)?.is_none_or(|v| v.get(OWNED_KEY).is_none()) {
        return Ok(false);
    }
    let _lock = FolderLock::take(dir)?;
    let Some(Value::Object(mut map)) = regular_json(&path)? else {
        return Ok(false);
    };
    if map.remove(OWNED_KEY).is_none() {
        return Ok(false);
    }
    if map.is_empty() {
        fs::remove_file(&path).with_context(|| format!("cannot remove {}", path.display()))?;
        return Ok(true);
    }
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged
        .as_file()
        .set_permissions(fs::metadata(&path)?.permissions())?;
    staged.write_all(serde_json::to_string_pretty(&map)?.as_bytes())?;
    staged.write_all(b"\n")?;
    staged.as_file().sync_all()?;
    staged
        .persist(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    Ok(true)
}

/// Whether agy's global hooks file under `home` already holds an amplihack
/// entry. Only that file is read.
pub(crate) fn global_holds_ours(home: &Path) -> bool {
    matches!(
        regular_json(&home.join(GLOBAL_FILE)),
        Ok(Some(value)) if value.get(OWNED_KEY).is_some()
    )
}

/// Adds `path`, relative to `cwd`, to the `info/exclude` of the git checkout
/// holding `cwd`. Nothing happens outside a checkout or when git is missing.
pub(crate) fn exclude_from_git(cwd: &Path, path: &str) -> Result<()> {
    let ask = |args: &[&str]| -> Option<String> {
        let out = amplihack_git::command_in(cwd)
            .arg("rev-parse")
            .args(args)
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        let text = String::from_utf8_lossy(&out.stdout);
        Some(text.trim_end_matches(['\n', '\r']).to_string())
    };
    // `--show-prefix` is empty at the root of the checkout, else it ends
    // with a slash.
    let (Some(exclude), Some(prefix)) = (
        ask(&["--path-format=absolute", "--git-path", "info/exclude"]),
        ask(&["--show-prefix"]),
    ) else {
        return Ok(());
    };
    let exclude = PathBuf::from(exclude);
    let line = format!("/{prefix}{path}");
    let existing = fs::read_to_string(&exclude).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == line) {
        return Ok(());
    }
    if let Some(parent) = exclude.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&exclude)
        .with_context(|| format!("cannot open {}", exclude.display()))?;
    let sep = if existing.is_empty() || existing.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    writeln!(file, "{sep}# amplihack agy launch (issue #3827)\n{line}")?;
    Ok(())
}

/// agy 1.6.1's subcommands that manage it and run no agent
/// (`fixtures/agy-help-1.6.1.txt`). They need no hooks.
const MANAGEMENT: &[&str] = &[
    "agent",
    "agents",
    "changelog",
    "conversations",
    "help",
    "install",
    "login",
    "logout",
    "mcp",
    "mic-serve",
    "models",
    "plugin",
    "plugins",
    "remote-control",
    "server",
    "update",
    "usage",
];

/// Whether a launch with `args` runs an agent.
fn wants_hooks(args: &[String]) -> bool {
    !args
        .first()
        .is_some_and(|arg| MANAGEMENT.contains(&arg.as_str()))
}

/// What a launch did about hooks.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Prepared {
    /// amplihack's hooks are in place for agy.
    Applied,
    /// Not added. `Some(text)` is a warning for the user; `None` is a quiet
    /// skip.
    Skipped(Option<String>),
}

/// Puts amplihack's hooks where the agy started in `cwd` reads them.
pub(crate) fn prepare(args: &[String], cwd: &Path, home: Option<&Path>) -> Prepared {
    if !wants_hooks(args) {
        return Prepared::Skipped(None);
    }
    let Some(target) = hook_target() else {
        tracing::debug!("no hooks binary; agy launch has no amplihack hooks");
        return Prepared::Skipped(None);
    };
    if home.is_some_and(global_holds_ours) {
        return Prepared::Applied;
    }
    let dir = cwd.join(AGENTS_DIR);
    match reconcile(&dir, &owned_entry(&target.bin)) {
        Ok(done) => {
            if done.created
                && let Err(error) = exclude_from_git(cwd, &format!("{AGENTS_DIR}/{HOOKS_FILE}"))
            {
                tracing::warn!("agy hooks file not added to git's exclude list: {error:#}");
            }
            Prepared::Applied
        }
        Err(error) => Prepared::Skipped(Some(format!("{error:#}"))),
    }
}

pub(crate) fn report_skip(reason: &str) {
    eprintln!("amplihack: warning: amplihack hooks not added to this agy launch: {reason}.");
}

#[cfg(test)]
#[path = "tests_agy_hooks.rs"]
mod tests;
