//! The runtime root that holds locks, reflection, logs, metrics and provenance
//! folders, chosen as `workflow_runtime_root.sh` chooses it (issues #1995 and
//! #2160): `AMPLIHACK_RUNTIME_ROOT` when set, otherwise
//! `$XDG_RUNTIME_DIR/amplihack-runtime`, otherwise
//! `${TMPDIR:-/tmp}/amplihack-runtime-<uid>`.
//!
//! A given root is used as it is given. In a chosen root, each folder from the
//! `amplihack-runtime` one down is mode 700, and one that is a symlink or that
//! another user owns is refused.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Where the runtime folders go, and who named the place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuntimeRoot {
    /// `AMPLIHACK_RUNTIME_ROOT`: nothing that exists is changed.
    Given(PathBuf),
    /// Chosen here, so it must be this user's own.
    Chosen(PathBuf),
}

impl RuntimeRoot {
    /// Read the environment.
    pub fn from_env() -> Self {
        let var =
            |name: &str| std::env::var_os(name).filter(|v| !v.to_string_lossy().trim().is_empty());
        if let Some(root) = var("AMPLIHACK_RUNTIME_ROOT") {
            return Self::Given(root.into());
        }
        if let Some(dir) = var("XDG_RUNTIME_DIR") {
            return Self::Chosen(Path::new(&dir).join("amplihack-runtime"));
        }
        let tmp = var("TMPDIR").map_or_else(|| PathBuf::from("/tmp"), PathBuf::from);
        Self::Chosen(tmp.join(fallback_name()))
    }

    /// The root itself.
    pub fn path(&self) -> &Path {
        match self {
            Self::Given(path) | Self::Chosen(path) => path,
        }
    }

    /// Make the folder `relative` below the root and return its path.
    pub fn create(&self, relative: impl AsRef<Path>) -> io::Result<PathBuf> {
        match self {
            Self::Given(root) => {
                let dir = root.join(relative);
                fs::create_dir_all(&dir)?;
                Ok(dir)
            }
            Self::Chosen(root) => {
                if let Some(parent) = root.parent() {
                    fs::create_dir_all(parent)?;
                }
                private_dir(root)?;
                let mut dir = root.clone();
                for part in relative.as_ref().components() {
                    dir.push(part);
                    private_dir(&dir)?;
                }
                Ok(dir)
            }
        }
    }
}

#[cfg(unix)]
fn fallback_name() -> String {
    // SAFETY: geteuid has no preconditions and cannot fail.
    format!("amplihack-runtime-{}", unsafe { libc::geteuid() })
}

#[cfg(not(unix))]
fn fallback_name() -> String {
    "amplihack-runtime".to_string()
}

#[cfg(unix)]
fn private_dir(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    let meta = fs::symlink_metadata(dir)?;
    // SAFETY: as in `fallback_name`.
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!(
                "runtime folder '{}' is a symlink or not this user's own (issue #1995)",
                dir.display()
            ),
        ));
    }
    fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn private_dir(dir: &Path) -> io::Result<()> {
    fs::create_dir_all(dir)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn a_chosen_root_is_private_and_a_symlink_in_it_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let root = RuntimeRoot::Chosen(tmp.path().join("amplihack-runtime"));
        let logs = root.create("logs").unwrap();
        for dir in [root.path(), logs.as_path()] {
            assert_eq!(
                fs::metadata(dir).unwrap().permissions().mode() & 0o777,
                0o700
            );
        }
        let elsewhere = tmp.path().join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        symlink(&elsewhere, root.path().join("locks")).unwrap();
        assert!(root.create("locks").is_err());
        assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());
    }
}
