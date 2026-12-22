//! Issue #3827: install and uninstall of amplihack's hooks for agy.

use super::super::agy::{AgyInstall, install_hooks};
use super::super::interactive::HookScope;
use super::super::uninstall::run_uninstall;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

const GLOBAL: &str = ".gemini/config/hooks.json";

fn bin() -> &'static Path {
    Path::new("/opt/amplihack/bin/amplihack-hooks")
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn each_scope_writes_the_file_agy_reads_and_keeps_other_hooks() {
    for (scope, file) in [
        (HookScope::Global, GLOBAL),
        (HookScope::RepoLocal, ".agents/hooks.json"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, r#"{"mine": {"Stop": []}}"#).unwrap();
        for _ in 0..2 {
            let done = install_hooks(true, scope, dir.path(), dir.path(), bin()).unwrap();
            assert_eq!(done, AgyInstall::Installed(path.clone()));
        }
        let value = read(&path);
        assert_eq!(value["mine"], json!({"Stop": []}));
        assert!(value["amplihack"]["PreToolUse"].is_array(), "{value}");
        assert_eq!(value.as_object().unwrap().len(), 2);
    }
}

#[test]
fn a_machine_without_agy_gets_no_agy_folder() {
    let dir = tempfile::tempdir().unwrap();
    let done = install_hooks(false, HookScope::Global, dir.path(), dir.path(), bin()).unwrap();
    assert_eq!(done, AgyInstall::NotDetected);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn uninstall_takes_out_amplihacks_hooks_and_keeps_the_users() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for users in [json!({}), json!({"mine": {"Stop": []}})] {
        let home = tempfile::tempdir().unwrap();
        let previous = crate::test_support::set_home(home.path());
        let path = home.path().join(GLOBAL);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, users.to_string()).unwrap();
        install_hooks(true, HookScope::Global, home.path(), home.path(), bin()).unwrap();
        fs::create_dir_all(home.path().join(".amplihack/.claude/install")).unwrap();
        let manifests = home.path().join(".amplihack/.claude/.agents");
        fs::create_dir_all(&manifests).unwrap();
        fs::write(manifests.join("skills.json"), "{}").unwrap();
        let result = run_uninstall();
        crate::test_support::restore_home(previous);
        result.unwrap();
        assert!(!manifests.exists());
        if users == json!({}) {
            assert!(!path.exists());
        } else {
            assert_eq!(read(&path), users);
        }
    }
}
