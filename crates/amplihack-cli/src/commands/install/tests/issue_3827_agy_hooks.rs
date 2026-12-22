//! Issue #3827: what install and uninstall do for agy.

use super::super::agy::{AgyInstall, install_hooks};
use super::super::interactive::HookScope;
use super::super::uninstall::run_uninstall;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

/// The global hooks file agy's documentation names.
const GLOBAL: &str = ".gemini/config/hooks.json";

fn bin() -> &'static Path {
    Path::new("/opt/amplihack/bin/amplihack-hooks")
}

#[test]
fn a_repo_local_install_writes_the_workspace_file_and_keeps_other_hooks() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(".agents/hooks.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, r#"{"mine": {"Stop": []}}"#).unwrap();
    for _ in 0..2 {
        let done = install_hooks(true, HookScope::RepoLocal, dir.path(), bin()).unwrap();
        assert_eq!(done, AgyInstall::Installed(path.clone()));
    }
    let value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(value["mine"], json!({"Stop": []}));
    assert!(value["amplihack"]["PreToolUse"].is_array(), "{value}");
    assert_eq!(value.as_object().unwrap().len(), 2);
}

#[test]
fn a_global_install_and_a_machine_without_agy_write_nothing() {
    let dir = tempfile::tempdir().unwrap();
    for (detected, scope, want) in [
        (true, HookScope::Global, AgyInstall::AtLaunch),
        (false, HookScope::Global, AgyInstall::NotDetected),
        (false, HookScope::RepoLocal, AgyInstall::NotDetected),
    ] {
        let done = install_hooks(detected, scope, dir.path(), bin()).unwrap();
        assert_eq!(done, want);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn uninstall_removes_the_manifests_and_leaves_agys_global_hooks_file() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let home = tempfile::tempdir().unwrap();
    let previous = crate::test_support::set_home(home.path());
    let path = home.path().join(GLOBAL);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let users = r#"{"mine": {"Stop": []}}"#;
    fs::write(&path, users).unwrap();
    fs::create_dir_all(home.path().join(".amplihack/.claude/install")).unwrap();
    let manifests = home.path().join(".amplihack/.claude/.agents");
    fs::create_dir_all(&manifests).unwrap();
    fs::write(manifests.join("skills.json"), "{}").unwrap();
    let result = run_uninstall();
    crate::test_support::restore_home(previous);
    result.unwrap();
    assert!(!manifests.exists());
    assert_eq!(fs::read_to_string(&path).unwrap(), users);
}
