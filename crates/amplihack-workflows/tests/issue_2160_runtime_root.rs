//! #2160: without AMPLIHACK_RUNTIME_ROOT or XDG_RUNTIME_DIR, the fallback
//! runtime folder is per user, under TMPDIR and private, as the shell helper
//! `workflow_runtime_root.sh` chooses it.
//!
//! One test only: it changes the process environment.

#![cfg(unix)]

use amplihack_utils::runtime_root::RuntimeRoot;
use amplihack_workflows::provenance::{ProvenanceEntry, log_provenance};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::Path;

#[test]
fn the_fallback_runtime_folder_is_per_user_and_private() {
    let tmp = tempfile::tempdir().unwrap();
    // SAFETY: this test binary has this one test and no other thread reads the
    // environment while it is changed.
    unsafe {
        std::env::set_var("TMPDIR", tmp.path());
        std::env::remove_var("XDG_RUNTIME_DIR");
        std::env::remove_var("AMPLIHACK_RUNTIME_ROOT");
        std::env::remove_var("AMPLIHACK_WORKFLOW_RUNTIME_DIR");
    }
    let entry = ProvenanceEntry::new("e", "d", "r", 1.0, Vec::new(), "p");
    log_provenance(Path::new("/invented/project"), "sub", "log.jsonl", &entry);

    let uid = std::fs::metadata(tmp.path()).unwrap().uid();
    let root = tmp.path().join(format!("amplihack-runtime-{uid}"));
    let meta = std::fs::metadata(&root).expect("the root is under TMPDIR and named for the user");
    assert_eq!(meta.permissions().mode() & 0o777, 0o700);

    // With TMPDIR unset the folder goes under /tmp; only the name is read.
    // SAFETY: as above.
    unsafe { std::env::remove_var("TMPDIR") };
    assert_eq!(
        RuntimeRoot::from_env().path(),
        Path::new("/tmp").join(format!("amplihack-runtime-{uid}"))
    );
}
