//! Private directory creation for hook state under the amplihack state root.
//!
//! Hook state (pre-compact transcripts, original prompts, tool metrics) is
//! sensitive, so every directory a hook creates under
//! `<state root>/runtime/sessions/<key>` or `<state root>/runtime/projects/<hex16>`
//! is created with mode `0700` on Unix (#1963, HARD-1). Directories that
//! already exist keep their mode.

use amplihack_types::session_state_dir_under;
use sha2::{Digest, Sha256};
use std::io;
use std::path::{Path, PathBuf};

pub(crate) const NO_STATE_ROOT: &str = "no amplihack state root (set HOME or point AMPLIHACK_HOME \
    at a directory that is not a Git checkout. Use absolute paths without '..')";

/// The project key: the first 16 lowercase hex digits of the SHA-256 of the
/// canonicalised project path, or of the path as given if it cannot be
/// canonicalised. The path itself never appears in a path component.
pub(crate) fn project_key(project_root: &Path) -> String {
    let canonical = project_root
        .canonicalize()
        .unwrap_or_else(|_| project_root.to_path_buf());
    let digest = Sha256::digest(canonical.as_os_str().as_encoded_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// Named sessions follow the user across directories. Without an ID, scope
/// workflow tracking and classification to the working directory (#2150).
/// A subdirectory keeps even a literal ID equal to the fallback distinct.
pub(crate) fn workflow_state_dir(
    root: &Path,
    session_id: Option<&str>,
    fallback: &str,
) -> io::Result<PathBuf> {
    if let Some(id) = session_id.filter(|id| !id.trim().is_empty()) {
        return Ok(session_state_dir_under(root, Some(id)));
    }
    let project = std::env::current_dir()?;
    Ok(session_state_dir_under(root, Some(fallback)).join(project_key(&project)))
}

/// Create `dir` and any missing ancestors, each with mode `0700` on Unix.
///
/// Existing directories are left as they are. On other platforms this is
/// `std::fs::create_dir_all`.
pub(crate) fn create_private_dir_all(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    }
    #[cfg(not(unix))]
    {
        std::fs::create_dir_all(dir)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn creates_every_missing_level_private() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("a").join("b").join("c");
        create_private_dir_all(&dir).unwrap();
        assert_eq!(mode(&tmp.path().join("a")), 0o700);
        assert_eq!(mode(&tmp.path().join("a/b")), 0o700);
        assert_eq!(mode(&dir), 0o700);
    }

    #[test]
    fn existing_directory_keeps_its_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let existing = tmp.path().join("existing");
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir_all(&existing.join("child")).unwrap();
        assert_eq!(mode(&existing), 0o755);
        assert_eq!(mode(&existing.join("child")), 0o700);
    }

    #[test]
    fn regular_file_in_the_way_is_an_error() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(create_private_dir_all(&file.join("child")).is_err());
    }
}
