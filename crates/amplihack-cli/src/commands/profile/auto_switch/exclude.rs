//! `amplihack profile auto-switch exclude` (issue #3696).
//!
//! A bare call lists the local exclude list and changes nothing. `--clear`,
//! `--add <names>` and `--remove <names>` edit it, and names given without
//! a flag replace it. Every change prints the list before and after. The
//! shared exclude file (issue #3695) is read for the report and never
//! written.

use super::config::{self, ExcludeFile, ReadMode, SharedExclude};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use anyhow::Result;
use std::path::Path;

/// One change to the local exclude list.
#[derive(Debug, Clone, PartialEq)]
pub enum Edit {
    /// Empty the list.
    Clear,
    /// Append each name not yet in the list, in the order given.
    Add(Vec<ProfileName>),
    /// Drop exactly these names and keep every other entry.
    Remove(Vec<ProfileName>),
    /// Replace the whole list with these names.
    Replace(Vec<ProfileName>),
}

/// The list after `edit`, and the names `Remove` was given that are not in
/// `list` (each once, in the order given). Pure: reads and writes nothing.
pub fn apply(edit: &Edit, list: &[ProfileName]) -> (Vec<ProfileName>, Vec<ProfileName>) {
    match edit {
        Edit::Clear => (Vec::new(), Vec::new()),
        Edit::Replace(names) => (names.clone(), Vec::new()),
        Edit::Add(names) => {
            let mut out = list.to_vec();
            for n in names {
                if !out.contains(n) {
                    out.push(n.clone());
                }
            }
            (out, Vec::new())
        }
        Edit::Remove(names) => {
            let out = list
                .iter()
                .filter(|n| !names.contains(n))
                .cloned()
                .collect();
            let mut absent: Vec<ProfileName> = Vec::new();
            for n in names {
                if !list.contains(n) && !absent.contains(n) {
                    absent.push(n.clone());
                }
            }
            (out, absent)
        }
    }
}

/// The names given, empty ones dropped, each checked by the name rules.
/// `None` when none is left, so the caller can refuse an empty list.
fn names(raw: &[String]) -> Result<Option<Vec<ProfileName>>, ProfileError> {
    let names = raw
        .iter()
        .filter(|n| !n.is_empty())
        .map(|n| ProfileName::parse(n))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((!names.is_empty()).then_some(names))
}

/// The edit the arguments ask for, or `None` for a bare call, which lists.
/// Every name is checked before anything is locked or written. Clap has
/// already refused the combinations that conflict.
pub fn edit_from(
    positional: &[String],
    clear: bool,
    add: Option<&[String]>,
    remove: Option<&[String]>,
) -> Result<Option<Edit>> {
    if clear {
        return Ok(Some(Edit::Clear));
    }
    if let Some(raw) = add {
        let names =
            names(raw)?.ok_or_else(|| anyhow::anyhow!("no profile names given to --add"))?;
        return Ok(Some(Edit::Add(names)));
    }
    if let Some(raw) = remove {
        let names =
            names(raw)?.ok_or_else(|| anyhow::anyhow!("no profile names given to --remove"))?;
        return Ok(Some(Edit::Remove(names)));
    }
    if positional.is_empty() {
        return Ok(None);
    }
    let names = names(positional)?.ok_or_else(|| {
        anyhow::anyhow!(
            "no profile names given; to empty the list, run: \
             amplihack profile auto-switch exclude --clear"
        )
    })?;
    Ok(Some(Edit::Replace(names)))
}

/// The bare call: the local list, and the shared file's names when one is
/// named. Read-only: takes no lock and writes nothing. An unreadable or
/// unsafe `.auto-switch` is an error, since its list cannot be shown.
pub fn listing(root: &Path) -> Result<String> {
    let file = config::read_exclude(root);
    let ExcludeFile::Read { names, .. } = &file else {
        return Err(ProfileError::AutoSwitchExcludeAtRisk(format!(
            "{} is unreadable or unsafe, so its exclude list cannot be shown; \
             every profile counts as excluded",
            root.join(config::FILE).display()
        ))
        .into());
    };
    let mut out = format!("auto-switch exclusions: {}\n", list(names));
    if let Some(line) = super::cli::shared_line(&config::shared_for(&file, root)) {
        out.push_str(&line);
        out.push('\n');
    }
    Ok(out)
}

/// Applies `edit` under the settings lock and returns what to print:
/// stdout (before, after, whether the file changed, the shared file) and
/// the stderr notes for names `--remove` did not find.
pub fn change(root: &Path, edit: &Edit) -> Result<(String, Vec<String>)> {
    let mut before = Vec::new();
    let mut absent = Vec::new();
    let c = config::update(root, ReadMode::Editable, |c| {
        before = c.exclude.clone();
        let (after, gone) = apply(edit, &c.exclude);
        c.exclude = after;
        absent = gone;
        Ok(())
    })?;
    let shared = config::shared_exclude(root, c.exclude_file.as_deref(), &config::env_lookup);
    let path = root.join(config::FILE);
    let mut out = format!("before: {}\nafter: {}\n", list(&before), list(&c.exclude));
    let verb = if before == c.exclude {
        "unchanged"
    } else {
        "changed"
    };
    out.push_str(&format!("{verb}: {}\n", path.display()));
    match &shared {
        SharedExclude::Unset => {}
        SharedExclude::Read(names) => {
            out.push_str(&format!(
                "shared exclude file: {} (not changed)\n",
                list(names)
            ));
        }
        SharedExclude::Unreadable => {
            out.push_str("shared exclude file: unreadable (not changed)\n")
        }
    }
    let notes = absent
        .iter()
        .map(|n| match &shared {
            SharedExclude::Read(names) if names.contains(n) => format!(
                "note: {n} is not in the local exclude list; it stays excluded through \
                 the shared exclude file, which this command does not change"
            ),
            _ => format!("note: {n} is not in the local exclude list"),
        })
        .collect();
    Ok((out, notes))
}

/// A list as every auto-switch line shows it: comma-separated, or `none`.
pub(super) fn list(names: &[ProfileName]) -> String {
    if names.is_empty() {
        "none".into()
    } else {
        names
            .iter()
            .map(ProfileName::as_str)
            .collect::<Vec<_>>()
            .join(", ")
    }
}
