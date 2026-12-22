//! Issue #3827: amplihack's hooks for an `amplihack agy` launch.
//!
//! agy reads hooks from the `.agents/hooks.json` of its workspace
//! (<https://antigravity.google/docs/hooks.md>). The file is an object keyed
//! by hook name; each value holds event arrays. amplihack owns one key,
//! [`OWNED_KEY`], and never touches the others.
//!
//! At every launch, before agy starts, amplihack puts its entry in the file
//! at the root of the git checkout, or in the step's folder outside a
//! checkout, with [`reconcile`]: under a lock on the `.agents` folder,
//! refusing a linked folder or file and a file that is not a JSON object, by
//! an atomic rename, and read back afterwards. A file that already holds the
//! same entry is not rewritten. agy 1.6.1 also loads the root's file when it
//! starts in a folder below, and runs every file it loads, so one file for
//! each checkout means that no hook runs twice.
//!
//! The entry names this machine's hooks binary, so it must not be committed.
//! A file amplihack creates is added to the checkout's `info/exclude`, and so
//! is an untracked one that holds only amplihack's entry, from a launch made
//! before the folder was a repository. When git does not ignore the file (the
//! repository tracks it, or it holds the user's hooks), it is left as it is.
//! The entry then goes into a private folder that agy gets with `--add-dir`
//! and that is removed when agy exits. agy 1.6.1 loads the hooks of an added
//! folder as it does the workspace's.
//!
//! The entry in the checkout stays after agy exits: removing it could take
//! the hooks from another launch running in the same checkout, and the entry
//! is the same for every launch with the same hooks binary.
//!
//! agy's documentation also names a global hooks file. amplihack neither
//! reads nor writes it: agy has not been seen to load it
//! (`docs/reference/agy-agent-binary.md`).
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

use super::agy_hooks_git::{checkout_root, exclude_from_git, ignored_by_git, tracked_by_git};
use crate::commands::install::hook_block::{
    TableHook, find_hook_target, quoted_hooks_binary, table,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use tempfile::TempDir;

/// The hook name amplihack's entry has in a `hooks.json` file.
pub(crate) const OWNED_KEY: &str = "amplihack";
/// The workspace hooks folder and file, relative to the workspace folder.
pub(crate) const AGENTS_DIR: &str = ".agents";
pub(crate) const HOOKS_FILE: &str = "hooks.json";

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
/// folder) to `desired`, and says whether the file was written; see the
/// module documentation.
pub(crate) fn reconcile(dir: &Path, desired: &Value) -> Result<bool> {
    plain_dir(dir)?;
    let _lock = FolderLock::take(dir)?;
    let path = dir.join(HOOKS_FILE);
    let original = regular_json(&path)?;
    if original.as_ref().and_then(|v| v.get(OWNED_KEY)) == Some(desired) {
        return Ok(false);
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
    Ok(true)
}

/// Whether the hooks file at `path` holds amplihack's entry and nothing else.
fn holds_only_our_entry(path: &Path) -> bool {
    matches!(
        regular_json(path),
        Ok(Some(Value::Object(map))) if map.len() == 1 && map.contains_key(OWNED_KEY)
    )
}

/// Puts `entry` in the hooks file of the workspace holding `cwd` and returns
/// the file. `None`: nothing was written, because git would see the file as
/// a change to commit. Git is asked before an entry already in the file is
/// accepted: the file may be older than the repository around it.
pub(crate) fn reconcile_workspace(cwd: &Path, entry: &Value) -> Result<Option<PathBuf>> {
    let root = checkout_root(cwd);
    let dir = root.as_deref().unwrap_or(cwd).join(AGENTS_DIR);
    let file = dir.join(HOOKS_FILE);
    if let Some(root) = &root
        && !ignored_by_git(root)
    {
        let ours = fs::symlink_metadata(&file).is_err() || holds_only_our_entry(&file);
        if !ours || tracked_by_git(root) {
            return Ok(None);
        }
        exclude_from_git(root)?;
        // The repository's own rules can still bring the file back.
        if !ignored_by_git(root) {
            return Ok(None);
        }
    }
    reconcile(&dir, entry)?;
    Ok(Some(file))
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

/// Whether agy takes `--add-dir` in a launch with `args`: as a flag of its
/// own, or of its `acp` subcommand.
fn takes_add_dir(args: &[String]) -> bool {
    args.first()
        .is_none_or(|arg| arg.starts_with('-') || arg == "acp")
}

/// What a launch did about hooks.
#[derive(Debug)]
pub(crate) enum Prepared {
    /// amplihack's hooks are in place for agy: in the workspace file, or in
    /// the private folder given here, which must live until agy exits.
    Applied(Option<TempDir>),
    /// Not added. `Some(text)` is a warning for the user; `None` is an agy
    /// subcommand that runs no agent and needs no hooks.
    Skipped(Option<String>),
}

/// Puts `entry` where the agy started with `args` in `cwd` reads it.
fn deliver(args: &[String], cwd: &Path, entry: &Value) -> Result<Option<TempDir>> {
    if reconcile_workspace(cwd, entry)?.is_some() {
        return Ok(None);
    }
    ensure!(
        takes_add_dir(args),
        "git does not ignore this repository's {AGENTS_DIR}/{HOOKS_FILE}, and this agy \
         subcommand takes no added folder"
    );
    let folder = tempfile::Builder::new()
        .prefix("amplihack-agy-hooks-")
        .tempdir()
        .context("cannot create a private folder for agy's hooks")?;
    reconcile(&folder.path().join(AGENTS_DIR), entry)?;
    Ok(Some(folder))
}

/// Puts amplihack's hooks where the agy started in `cwd` reads them.
pub(crate) fn prepare(args: &[String], cwd: &Path) -> Prepared {
    if !wants_hooks(args) {
        return Prepared::Skipped(None);
    }
    let target = match find_hook_target() {
        Ok(target) => target,
        Err(reason) => {
            let reason = reason.to_string();
            return Prepared::Skipped(Some(format!(
                "{}. `amplihack install` puts them in place",
                reason.trim_end_matches('.')
            )));
        }
    };
    match deliver(args, cwd, &owned_entry(&target.bin)) {
        Ok(folder) => Prepared::Applied(folder),
        Err(error) => Prepared::Skipped(Some(format!("{error:#}"))),
    }
}

/// `args` with `folder` added to agy's workspace. An agy subcommand stays the
/// first argument.
pub(crate) fn with_folder(mut args: Vec<String>, folder: &Path) -> Vec<String> {
    let at = usize::from(args.first().is_some_and(|arg| !arg.starts_with('-')));
    args.splice(
        at..at,
        [
            "--add-dir".to_string(),
            folder.to_string_lossy().into_owned(),
        ],
    );
    args
}

pub(crate) fn report_skip(reason: &str) {
    eprintln!("amplihack: warning: agy starts without amplihack's hooks: {reason}.");
}

#[cfg(test)]
#[path = "tests_agy_hooks.rs"]
mod tests;
