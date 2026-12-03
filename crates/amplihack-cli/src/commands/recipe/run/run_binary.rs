//! The `amplihack` a recipe run uses for its whole life (issue #3580).
//!
//! An install switches the published `amplihack` link to a new release.
//! Binary selection keeps steps on the run's selected release across that
//! switch.
//!
//! The first run of a tree records the resolved path of its own executable
//! in [`RUN_BINARY_ENV`] and puts that executable's folder first on `PATH`.
//! A run started inside another run keeps the value it inherited, so every
//! agent step, shell step and sub-recipe of the tree uses one binary. A run
//! started after the install is not inside an older run, and records the
//! new release.
//!
//! The path is resolved through links, so it names the release folder and
//! not the published link. On Linux an install's cleanup keeps a release
//! that a live process names in its environment, and elsewhere no release
//! is removed (`install::release_layout`).

use anyhow::{Context, Result};
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The variable that names the run's `amplihack`. The bundle's shell tools
/// read it before they fall back to `PATH`.
pub(super) const RUN_BINARY_ENV: &str = "AMPLIHACK_BIN";

/// Set by a recipe run for everything it starts, so its presence says this
/// run is inside another.
const RECIPE_RUN_ID_ENV: &str = "AMPLIHACK_RECIPE_RUN_ID";

/// What [`choose`] decided.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct RunBinary {
    pub(super) path: PathBuf,
    /// The inherited value that could not be used, when there was one.
    pub(super) unusable_inherited: Option<PathBuf>,
}

/// The binary for this run, read from the process.
///
/// `None` when the process cannot name its own executable. The run then sets
/// no binary of its own and continues, with a notice on standard error: a
/// run is not ended for want of this record.
pub(super) fn resolve() -> Option<RunBinary> {
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(error) => {
            eprintln!(
                "amplihack: cannot name the running amplihack executable ({error}); \
                 this run's steps find amplihack on PATH (#3580)"
            );
            return None;
        }
    };
    // Resolved through links: on macOS `current_exe` is the path the process
    // was started by, which may be the published link an install repoints.
    let own = own.canonicalize().unwrap_or(own);
    let nested = std::env::var_os(RECIPE_RUN_ID_ENV).is_some_and(|id| !id.is_empty());
    let chosen = choose(nested, std::env::var_os(RUN_BINARY_ENV), own);
    if let Some(gone) = &chosen.unusable_inherited {
        eprintln!(
            "amplihack: the enclosing run's binary {} is not an absolute path to a file; \
             this run uses {} (#3580)",
            gone.display(),
            chosen.path.display()
        );
    }
    Some(chosen)
}

/// A run inside another run keeps the binary it inherited, when that is
/// still an absolute path to a file. Every other run uses its own
/// executable: a value left in a login shell does not decide for a run that
/// no run started.
pub(super) fn choose(nested: bool, inherited: Option<OsString>, own: PathBuf) -> RunBinary {
    let inherited = inherited
        .filter(|value| nested && !value.is_empty())
        .map(PathBuf::from);
    match inherited {
        Some(path) if path.is_absolute() && path.is_file() => RunBinary {
            path,
            unusable_inherited: None,
        },
        unusable => RunBinary {
            path: own,
            unusable_inherited: unusable,
        },
    }
}

impl RunBinary {
    /// The folder to put first on `PATH`, so a step that starts `amplihack`
    /// by name starts this one.
    pub(super) fn dir(&self) -> Result<&Path> {
        self.path
            .parent()
            .context("the run's amplihack executable has no parent folder")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("amplihack");
        std::fs::write(&path, "").unwrap();
        (dir, path)
    }

    #[test]
    fn a_nested_run_keeps_the_inherited_binary() {
        let (_dir, inherited) = file();
        let chosen = choose(
            true,
            Some(inherited.clone().into()),
            "/own/amplihack".into(),
        );
        assert_eq!(chosen.path, inherited);
        assert_eq!(chosen.unusable_inherited, None);
    }

    #[test]
    fn a_run_no_run_started_uses_its_own_binary() {
        let (_dir, inherited) = file();
        let chosen = choose(false, Some(inherited.into()), "/own/amplihack".into());
        assert_eq!(chosen.path, PathBuf::from("/own/amplihack"));
        assert_eq!(chosen.unusable_inherited, None);
    }

    #[test]
    fn a_nested_run_whose_inherited_binary_is_gone_uses_its_own_and_says_so() {
        let (dir, inherited) = file();
        drop(dir);
        let chosen = choose(
            true,
            Some(inherited.clone().into()),
            "/own/amplihack".into(),
        );
        assert_eq!(chosen.path, PathBuf::from("/own/amplihack"));
        assert_eq!(chosen.unusable_inherited, Some(inherited));
    }

    #[test]
    fn a_nested_run_with_no_inherited_binary_uses_its_own() {
        let chosen = choose(true, None, "/own/amplihack".into());
        assert_eq!(chosen.path, PathBuf::from("/own/amplihack"));
        assert_eq!(chosen.unusable_inherited, None);
    }
}
