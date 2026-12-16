//! Issue #3931: `recipe resume` starts a paused run again in the run folder
//! it already has, so the run keeps one run id across every pause.
//!
//! Only `recipe resume` reaches this, after it has checked the pause record
//! and that no attempt of the run is alive. The folder must be a real folder
//! of this user, not writable by others, holding a `run.json` whose run id is
//! the folder's name. The report is kept, with its attempts, and marked
//! running again under this process. A runtime folder a killed attempt left
//! is adopted when it is a private folder of this user, and made otherwise.
//!
//! Issue #3951: an adopted runtime folder may still hold the dead attempt's
//! `context/context.json`, or the `context.json.tmp` of a write the kill cut
//! short. They are removed the way `ContextFile` removes the file at the end
//! of an attempt (the named files, then the folder, never `remove_dir_all`),
//! so the new attempt can write its own. A `context` that
//! is a link or not a private folder of this user is refused by name.

use super::{
    RUN_JSON, RunReport, RunScope, RuntimeGuard, WorkRoot, create_private_dir_all, pid_start_ticks,
    runtime_dir_for,
};
use anyhow::{Context, Result, bail};
use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::Path;

/// The context folder and file a run writes in its runtime folder
/// (`recipe::run::context_transport`).
const CONTEXT_DIR_NAME: &str = "context";
const CONTEXT_FILE_NAME: &str = "context.json";
/// The name `write_atomic_0600` gives the file before it renames it.
const CONTEXT_TMP_NAME: &str = "context.json.tmp";

/// Checks that `dir` is a real folder of this user that no one else can
/// write.
fn check_private_dir(dir: &Path, what: &str) -> Result<()> {
    let meta = fs::symlink_metadata(dir)
        .with_context(|| format!("cannot inspect {what} {}", dir.display()))?;
    if !meta.file_type().is_dir() {
        bail!("{what} {} is not a real folder", dir.display());
    }
    // SAFETY: geteuid has no preconditions and cannot fail.
    if meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o022 != 0 {
        bail!(
            "{what} {} is not owned by the current user or is writable by others",
            dir.display()
        );
    }
    Ok(())
}

/// Removes the context folder a killed attempt left in `runtime_dir`: the
/// context file and its unfinished copy, then the folder. Nothing is followed through a link, and a
/// folder holding anything else is left in place with an error.
fn clear_dead_context(runtime_dir: &Path) -> Result<()> {
    let dir = runtime_dir.join(CONTEXT_DIR_NAME);
    match fs::symlink_metadata(&dir) {
        Ok(_) => check_private_dir(&dir, "leftover context folder")?,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(error).context(format!("cannot inspect {}", dir.display()));
        }
    }
    for name in [CONTEXT_FILE_NAME, CONTEXT_TMP_NAME] {
        let file = dir.join(name);
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {}
            Err(error) => {
                return Err(error).context(format!(
                    "cannot remove the leftover context file {}",
                    file.display()
                ));
            }
        }
    }
    fs::remove_dir(&dir).with_context(|| {
        format!(
            "cannot remove the leftover context folder {}",
            dir.display()
        )
    })
}

impl RunScope {
    /// Opens the existing run folder `<work root>/runs/<run_id>` for a new
    /// attempt of the same run.
    pub(crate) fn reopen(
        work_root: WorkRoot,
        run_id: &str,
        cwd: &Path,
    ) -> Result<(Self, RuntimeGuard)> {
        let run_dir = work_root.runs_dir().join(run_id);
        check_private_dir(&run_dir, "run folder")?;
        let mut report = RunReport::read(&run_dir)?;
        if report.run_id != run_id {
            bail!(
                "{} names run {:?}, not {run_id:?}",
                run_dir.join(RUN_JSON).display(),
                report.run_id
            );
        }
        let pid = std::process::id();
        report.pid = pid;
        report.pid_start_ticks = pid_start_ticks(pid);
        report.cwd = cwd.display().to_string();
        report.ended_at = None;
        report.outcome = super::Outcome::Interrupted.as_str().to_string();
        report.reason = None;
        report.undelivered = None;
        let runtime_dir = runtime_dir_for(&work_root.path, run_id);
        let scope = Self {
            work_root,
            run_id: run_id.to_string(),
            run_dir,
            cwd: cwd.to_path_buf(),
            report,
        };
        scope.write_report()?;
        match fs::symlink_metadata(&runtime_dir) {
            Ok(_) => {
                check_private_dir(&runtime_dir, "runtime folder")?;
                clear_dead_context(&runtime_dir)?;
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                create_private_dir_all(runtime_dir.parent().context("runtime parent")?)?;
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(&runtime_dir)
                    .with_context(|| {
                        format!("cannot create runtime folder {}", runtime_dir.display())
                    })?;
            }
            Err(error) => {
                return Err(error).context(format!("cannot inspect {}", runtime_dir.display()));
            }
        }
        let guard = RuntimeGuard::new(runtime_dir.clone())?;
        create_private_dir_all(&runtime_dir.join("tmp"))?;
        create_private_dir_all(&runtime_dir.join("artifacts"))?;
        Ok((scope, guard))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn root(dir: &Path) -> WorkRoot {
        WorkRoot {
            path: dir.to_path_buf(),
            explicit: true,
        }
    }

    fn ended_run(work: &Path) -> String {
        let (scope, guard) = RunScope::begin(root(work), "demo", work).unwrap();
        let run_id = scope.run_id.clone();
        let workspace = super::super::RunWorkspace::Scoped {
            scope: Box::new(scope),
            guard,
        };
        workspace
            .finish_checked(super::super::Outcome::Paused, Vec::new(), None, false)
            .unwrap();
        run_id
    }

    #[test]
    fn a_paused_run_reopens_under_its_own_run_id() {
        let work = tempfile::tempdir().unwrap();
        let run_id = ended_run(work.path());
        let before = RunReport::read(&work.path().join("runs").join(&run_id)).unwrap();
        assert_eq!(before.outcome, "paused");
        // The attempt's end, so nothing reads it as alive or as a process
        // that died. The run has not ended: readers check `paused` first
        // (`run_is_active`, `live_runs::run_end`; docs/reference/await-answer.md,
        // "Exit 86").
        assert!(before.ended_at.is_some());

        let (scope, guard) = RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap();
        assert_eq!(scope.run_id, run_id);
        let after = RunReport::read(&scope.run_dir).unwrap();
        assert_eq!(after.run_id, run_id);
        assert_eq!(after.started_at, before.started_at);
        assert_eq!(after.ended_at, None);
        assert_eq!(after.pid, std::process::id());
        assert!(guard.path().join("tmp").is_dir());
    }

    #[test]
    fn a_runtime_folder_left_by_a_killed_attempt_is_adopted() {
        let work = tempfile::tempdir().unwrap();
        let (scope, guard) = RunScope::begin(root(work.path()), "demo", work.path()).unwrap();
        let run_id = scope.run_id.clone();
        let runtime = guard.path().to_path_buf();
        // A killed attempt never releases its guard.
        std::mem::forget(guard);
        drop(scope);
        assert!(runtime.is_dir());
        let (_scope, guard) = RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap();
        assert_eq!(guard.path(), runtime);
    }

    /// A runtime folder left by a killed attempt, with `context` made by
    /// `make` in it. Returns the work root, run id and runtime folder.
    fn killed_with_context(
        make: impl FnOnce(&Path),
    ) -> (tempfile::TempDir, String, std::path::PathBuf) {
        let work = tempfile::tempdir().unwrap();
        let (scope, guard) = RunScope::begin(root(work.path()), "demo", work.path()).unwrap();
        let run_id = scope.run_id.clone();
        let runtime = guard.path().to_path_buf();
        std::mem::forget(guard);
        drop(scope);
        make(&runtime.join(CONTEXT_DIR_NAME));
        (work, run_id, runtime)
    }

    fn private_folder(dir: &Path) {
        fs::DirBuilder::new().mode(0o700).create(dir).unwrap();
    }

    #[test]
    fn a_context_folder_left_by_a_killed_attempt_is_removed() {
        let (work, run_id, runtime) = killed_with_context(|dir| {
            private_folder(dir);
            fs::write(dir.join(CONTEXT_FILE_NAME), "{}").unwrap();
        });
        let (_scope, guard) = RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap();
        assert_eq!(guard.path(), runtime);
        assert!(!runtime.join(CONTEXT_DIR_NAME).exists());
    }

    #[test]
    fn a_context_write_cut_short_by_the_kill_is_removed() {
        let (work, run_id, runtime) = killed_with_context(|dir| {
            private_folder(dir);
            fs::write(dir.join(CONTEXT_TMP_NAME), "{").unwrap();
        });
        RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap();
        assert!(!runtime.join(CONTEXT_DIR_NAME).exists());
    }

    #[test]
    fn an_empty_context_folder_left_by_a_killed_attempt_is_removed() {
        let (work, run_id, runtime) = killed_with_context(private_folder);
        RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap();
        assert!(!runtime.join(CONTEXT_DIR_NAME).exists());
    }

    #[test]
    fn a_context_link_or_shared_folder_is_refused_and_not_followed() {
        let target = tempfile::tempdir().unwrap();
        fs::write(target.path().join(CONTEXT_FILE_NAME), "{}").unwrap();
        let (work, run_id, runtime) =
            killed_with_context(|dir| std::os::unix::fs::symlink(target.path(), dir).unwrap());
        let error = RunScope::reopen(root(work.path()), &run_id, work.path()).unwrap_err();
        assert!(
            format!("{error:#}").contains(&runtime.join(CONTEXT_DIR_NAME).display().to_string())
        );
        assert!(
            target.path().join(CONTEXT_FILE_NAME).is_file(),
            "nothing removed through the link"
        );

        let (work, run_id, runtime) = killed_with_context(|dir| {
            private_folder(dir);
            fs::set_permissions(dir, fs::Permissions::from_mode(0o777)).unwrap();
            fs::write(dir.join(CONTEXT_FILE_NAME), "{}").unwrap();
        });
        assert!(RunScope::reopen(root(work.path()), &run_id, work.path()).is_err());
        assert!(
            runtime
                .join(CONTEXT_DIR_NAME)
                .join(CONTEXT_FILE_NAME)
                .is_file()
        );
    }

    #[test]
    fn a_context_folder_holding_another_entry_is_left_with_an_error() {
        let (work, run_id, runtime) = killed_with_context(|dir| {
            private_folder(dir);
            fs::write(dir.join(CONTEXT_FILE_NAME), "{}").unwrap();
            fs::write(dir.join("other"), "x").unwrap();
        });
        assert!(RunScope::reopen(root(work.path()), &run_id, work.path()).is_err());
        assert!(runtime.join(CONTEXT_DIR_NAME).join("other").is_file());
    }

    #[test]
    fn a_missing_foreign_or_mismatched_run_folder_is_refused() {
        let work = tempfile::tempdir().unwrap();
        assert!(RunScope::reopen(root(work.path()), "no-such-run", work.path()).is_err());

        let run_id = ended_run(work.path());
        let run_dir = work.path().join("runs").join(&run_id);
        fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(RunScope::reopen(root(work.path()), &run_id, work.path()).is_err());
        fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700)).unwrap();

        let other = work.path().join("runs").join("other-run");
        fs::create_dir(&other).unwrap();
        fs::set_permissions(&other, fs::Permissions::from_mode(0o700)).unwrap();
        fs::copy(run_dir.join(RUN_JSON), other.join(RUN_JSON)).unwrap();
        assert!(RunScope::reopen(root(work.path()), "other-run", work.path()).is_err());

        let link = work.path().join("runs").join("linked-run");
        std::os::unix::fs::symlink(&run_dir, &link).unwrap();
        assert!(RunScope::reopen(root(work.path()), "linked-run", work.path()).is_err());
    }
}
