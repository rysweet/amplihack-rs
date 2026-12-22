//! Issue #3827: tests for the manifests that give agy amplihack's skills and
//! agents.

use super::*;
use amplihack_utils::list_selection::ListSet;
use serde_json::Value;

fn staged(root: &Path) -> PathBuf {
    let staged = root.join("staged");
    for skill in ["pdf", "unlisted"] {
        let dir = staged.join("skills").join(skill);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("SKILL.md"), "x").unwrap();
    }
    staged
}

fn manifest(staged: &Path, name: &str) -> Value {
    serde_json::from_slice(&fs::read(staged.join(".agents").join(name)).unwrap()).unwrap()
}

#[test]
fn the_users_list_setting_decides_what_the_manifest_names() {
    let dir = tempfile::tempdir().unwrap();
    let staged = staged(dir.path());
    assert!(reconcile(&staged, &ListSelection::new(ListSet::All, [])).unwrap());
    assert_eq!(
        manifest(&staged, "skills.json")["entries"][0]["include_only"],
        json!(["pdf", "unlisted"])
    );
    assert!(reconcile(&staged, &ListSelection::default()).unwrap());
    assert_eq!(
        manifest(&staged, "skills.json")["entries"][0]["include_only"],
        json!(["pdf"])
    );
}

#[test]
fn an_empty_list_names_no_folder_to_scan() {
    let dir = tempfile::tempdir().unwrap();
    let staged = staged(dir.path());
    reconcile(&staged, &ListSelection::default()).unwrap();
    assert_eq!(manifest(&staged, "agents.json")["entries"], json!([]));
}

#[test]
fn nothing_installed_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let absent = dir.path().join("absent");
    assert!(!reconcile(&absent, &ListSelection::default()).unwrap());
    assert!(!absent.exists());
}
