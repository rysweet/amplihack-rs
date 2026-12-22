//! Issue #3827: amplihack's skills and agents for an `amplihack agy` launch.
//!
//! agy loads skills and custom agents from the `.agents` folder of each
//! folder in its workspace, and a discovery manifest there (`skills.json`,
//! `agents.json`) can name ones kept elsewhere
//! (<https://antigravity.google/docs/customization-discovery.md>). The page
//! allows absolute paths in a workspace's manifest, but agy 1.6.1 refuses
//! every path that leaves the folder holding the manifest, and skips a link
//! whose target does. So the folder added to the workspace is the installed
//! framework itself, `~/.amplihack/.claude`, with `--add-dir`: its manifests
//! name skills and agents inside it. Nothing is copied or linked, and
//! nothing is written in the user's checkout.
//!
//! The manifests are amplihack's own, in amplihack's own folder. Each launch
//! writes them again when the installed skills or the user's `lists.*`
//! settings have changed, by an atomic rename. `amplihack uninstall` removes
//! them.

use super::agy_hooks::{AGENTS_DIR, plain_dir};
use crate::copilot_setup::fs_helpers::walk_files;
use amplihack_utils::list_selection::ListSelection;
use anyhow::{Context, Result};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// `path` below `root`, with `/` between its parts.
fn below(root: &Path, path: &Path) -> Result<String> {
    Ok(path
        .strip_prefix(root)?
        .to_string_lossy()
        .replace('\\', "/"))
}

/// The listed skills below `root`, nested ones included, as their folders'
/// paths from it.
fn skills(root: &Path, selection: &ListSelection) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for file in walk_files(root)? {
        if file.file_name().is_some_and(|name| name == "SKILL.md")
            && let Some(dir) = file.parent()
            && let Some(name) = dir.file_name()
            && selection.includes_skill(&name.to_string_lossy())
        {
            found.push(below(root, dir)?);
        }
    }
    found.sort();
    Ok(found)
}

/// The listed agents below `root`, as their files' paths from it.
fn agents(root: &Path, selection: &ListSelection) -> Result<Vec<String>> {
    let mut found = Vec::new();
    for file in walk_files(root)? {
        if file.extension().is_some_and(|ext| ext == "md")
            && selection.includes_agent(&below(root, &file.with_extension(""))?)
        {
            found.push(below(root, &file)?);
        }
    }
    found.sort();
    Ok(found)
}

/// Writes the manifest `name` in `dir`, listing `items` of the framework's
/// folder `path`, unless it already says so.
fn write_manifest(dir: &Path, name: &str, path: &str, items: &[String]) -> Result<()> {
    // An empty `include_only` might mean "all", so an empty list has no entry.
    let entries = if items.is_empty() {
        json!([])
    } else {
        json!([{"path": path, "include_only": items}])
    };
    let text = serde_json::to_string_pretty(&json!({ "entries": entries }))? + "\n";
    let target = dir.join(name);
    if fs::read_to_string(&target).is_ok_and(|now| now == text) {
        return Ok(());
    }
    let mut staged = tempfile::NamedTempFile::new_in(dir)?;
    staged.write_all(text.as_bytes())?;
    staged
        .persist(&target)
        .with_context(|| format!("cannot write {}", target.display()))?;
    Ok(())
}

/// Writes the manifests of the framework at `staged`, and says whether it
/// holds a listed skill or agent.
fn reconcile(staged: &Path, selection: &ListSelection) -> Result<bool> {
    let skills = skills(&staged.join("skills"), selection)?;
    let agents = agents(&staged.join("agents"), selection)?;
    if skills.is_empty() && agents.is_empty() {
        return Ok(false);
    }
    let dir = staged.join(AGENTS_DIR);
    plain_dir(&dir)?;
    write_manifest(&dir, "skills.json", "skills", &skills)?;
    write_manifest(&dir, "agents.json", "agents", &agents)?;
    Ok(true)
}

/// The folder to add to agy's workspace for a launch with `args`, `None`
/// for a subcommand of agy's or when no skill or agent is installed. A
/// failure is a warning: agy still starts, without them.
pub(crate) fn prepare(args: &[String]) -> Option<PathBuf> {
    if args.first().is_some_and(|arg| !arg.starts_with('-')) {
        return None;
    }
    let result = crate::commands::install::paths::staging_claude_dir().and_then(|staged| {
        Ok(reconcile(&staged, &crate::user_config::list_selection())?.then_some(staged))
    });
    match result {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!(
                "amplihack: warning: amplihack skills and agents not added to this agy launch: \
                 {error:#}."
            );
            None
        }
    }
}

#[cfg(test)]
#[path = "tests_agy_assets.rs"]
mod tests;
