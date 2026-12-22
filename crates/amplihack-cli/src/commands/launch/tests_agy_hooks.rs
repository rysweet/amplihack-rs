//! Issue #3827: tests for amplihack's agy hooks file.

use super::*;
use std::path::Path;

fn bin() -> PathBuf {
    PathBuf::from("/opt/amplihack/bin/amplihack-hooks")
}

fn handlers(entry: &Value, event: &str) -> Vec<Value> {
    entry[event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| match item.get("hooks") {
            Some(Value::Array(hooks)) => hooks.clone(),
            _ => vec![item.clone()],
        })
        .collect()
}

#[test]
fn the_entry_uses_agys_four_events_and_both_handler_shapes() {
    let entry = owned_entry(&bin());
    let events: Vec<&str> = entry
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let mut sorted = events.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        ["PostToolUse", "PreToolUse", "SessionStart", "Stop"]
    );
    for event in ["PreToolUse", "PostToolUse"] {
        for item in entry[event].as_array().unwrap() {
            assert_eq!(item["matcher"], "*");
            assert!(item["hooks"].is_array());
        }
    }
    for event in ["SessionStart", "Stop"] {
        for item in entry[event].as_array().unwrap() {
            assert_eq!(item["type"], "command");
            assert!(item.get("hooks").is_none());
        }
    }
    for event in sorted {
        for handler in handlers(&entry, event) {
            let command = handler["command"].as_str().unwrap();
            assert!(
                command.starts_with("env AMPLIHACK_HOOK_PROTOCOL=agy "),
                "{command}"
            );
            assert!(command.contains("/opt/amplihack/bin/amplihack-hooks"));
            if let Some(timeout) = handler.get("timeout") {
                // agy reads seconds; no hook of amplihack's takes an hour.
                assert!(timeout.as_u64().unwrap() < 3600, "{timeout}");
            }
        }
    }
}

#[test]
fn table_entries_without_an_agy_event_are_named() {
    let missing: Vec<&str> = without_equivalent().iter().map(|h| h.event).collect();
    for event in ["UserPromptSubmit", "SessionEnd", "PreCompact"] {
        assert!(missing.contains(&event), "{event} in {missing:?}");
    }
    assert!(without_equivalent().iter().all(|h| agy_event(h).is_none()));
}

#[test]
fn reconcile_creates_keeps_foreign_hooks_and_does_not_rewrite() {
    let dir = tempfile::tempdir().unwrap();
    let agents = dir.path().join(AGENTS_DIR);
    let entry = owned_entry(&bin());
    assert!(reconcile(&agents, &entry).unwrap());
    let file = agents.join(HOOKS_FILE);
    let mut value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    value["user-own"] = json!({"Stop": [{"type": "command", "command": "true"}]});
    value[OWNED_KEY] = json!({"Stop": [{"type": "command", "command": "old"}]});
    fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    assert!(reconcile(&agents, &entry).unwrap());
    let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value[OWNED_KEY], entry);
    assert_eq!(value["user-own"]["Stop"][0]["command"], "true");
    assert!(!reconcile(&agents, &entry).unwrap());
}

#[cfg(unix)]
#[test]
fn reconcile_refuses_links_and_files_it_cannot_read() {
    let dir = tempfile::tempdir().unwrap();
    let entry = owned_entry(&bin());
    // A linked .agents folder.
    let real = dir.path().join("real");
    fs::create_dir_all(&real).unwrap();
    let linked = dir.path().join("linked");
    std::os::unix::fs::symlink(&real, &linked).unwrap();
    assert!(reconcile(&linked, &entry).is_err());
    assert!(!real.join(HOOKS_FILE).exists());
    // A linked hooks.json.
    let agents = dir.path().join("a");
    fs::create_dir_all(&agents).unwrap();
    let target = dir.path().join("elsewhere.json");
    fs::write(&target, "{}").unwrap();
    std::os::unix::fs::symlink(&target, agents.join(HOOKS_FILE)).unwrap();
    assert!(reconcile(&agents, &entry).is_err());
    assert_eq!(fs::read_to_string(&target).unwrap(), "{}");
    // Text that is not JSON, and JSON that is not an object, stay as they are.
    for bad in ["not json", "[1, 2]"] {
        let agents = dir.path().join(format!("b{}", bad.len()));
        fs::create_dir_all(&agents).unwrap();
        fs::write(agents.join(HOOKS_FILE), bad).unwrap();
        assert!(reconcile(&agents, &entry).is_err());
        assert_eq!(fs::read_to_string(agents.join(HOOKS_FILE)).unwrap(), bad);
    }
}

fn git(dir: &Path, args: &[&str]) -> bool {
    amplihack_git::command_in(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn a_checkout_gets_one_ignored_file_at_its_root() {
    let dir = tempfile::tempdir().unwrap();
    assert!(git(dir.path(), &["init", "-q"]), "git init");
    let below = dir.path().join("a/b");
    fs::create_dir_all(&below).unwrap();
    let old = owned_entry(Path::new("/old/amplihack-hooks"));
    let root_file = dir.path().join(".agents/hooks.json");
    for (cwd, entry) in [(&*below, &old), (dir.path(), &owned_entry(&bin()))] {
        let file = reconcile_workspace(cwd, entry).unwrap().expect("written");
        assert_eq!(
            file.canonicalize().unwrap(),
            root_file.canonicalize().unwrap()
        );
        let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(&value[OWNED_KEY], entry);
    }
    assert!(!below.join(AGENTS_DIR).exists());
    let exclude = fs::read_to_string(dir.path().join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude.matches("/.agents/hooks.json").count(),
        1,
        "{exclude}"
    );
}

#[test]
fn a_file_git_does_not_ignore_is_left_alone() {
    let dir = tempfile::tempdir().unwrap();
    assert!(git(dir.path(), &["init", "-q"]), "git init");
    let file = dir.path().join(".agents/hooks.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, "{}\n").unwrap();
    let entry = owned_entry(&bin());
    // The user's own, not tracked and not ignored.
    assert_eq!(reconcile_workspace(dir.path(), &entry).unwrap(), None);
    // Tracked.
    assert!(git(dir.path(), &["add", ".agents/hooks.json"]));
    assert_eq!(reconcile_workspace(dir.path(), &entry).unwrap(), None);
    assert_eq!(fs::read_to_string(&file).unwrap(), "{}\n");
    // Tracked and deleted: writing it again would be a change to commit.
    fs::remove_file(&file).unwrap();
    assert_eq!(reconcile_workspace(dir.path(), &entry).unwrap(), None);
    assert!(!file.exists());
}

#[test]
fn an_entry_already_in_an_unignored_file_is_accepted_only_once_git_ignores_it() {
    let dir = tempfile::tempdir().unwrap();
    let agents = dir.path().join(AGENTS_DIR);
    let file = agents.join(HOOKS_FILE);
    let entry = owned_entry(&bin());
    let old = owned_entry(Path::new("/old/amplihack-hooks"));
    // Written before the folder was a repository, by this hooks binary or an
    // older one: only amplihack's entry, so the file is excluded.
    for first in [&entry, &old] {
        let _ = fs::remove_dir_all(dir.path().join(".git"));
        let _ = fs::remove_file(&file);
        reconcile(&agents, first).unwrap();
        assert!(git(dir.path(), &["init", "-q"]), "git init");
        assert!(!git(
            dir.path(),
            &["check-ignore", "-q", ".agents/hooks.json"]
        ));
        assert!(reconcile_workspace(dir.path(), &entry).unwrap().is_some());
        assert!(git(
            dir.path(),
            &["check-ignore", "-q", ".agents/hooks.json"]
        ));
        let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(value, json!({OWNED_KEY: entry}));
    }
    // The user's hooks beside it, then the same file tracked, then a tracked
    // file with only amplihack's entry: left as they are, not excluded.
    let exclude = dir.path().join(".git/info/exclude");
    fs::write(&exclude, "").unwrap();
    let mixed = json!({OWNED_KEY: entry, "user-own": {"Stop": []}}).to_string();
    let only = json!({OWNED_KEY: entry}).to_string();
    for (text, track) in [(&mixed, false), (&mixed, true), (&only, true)] {
        fs::write(&file, text).unwrap();
        if track {
            assert!(git(dir.path(), &["add", ".agents/hooks.json"]));
        }
        assert_eq!(reconcile_workspace(dir.path(), &entry).unwrap(), None);
        assert_eq!(&fs::read_to_string(&file).unwrap(), text);
        assert_eq!(fs::read_to_string(&exclude).unwrap(), "");
    }
    // The repository's own rules bring the file back: git would still take it.
    assert!(git(
        dir.path(),
        &["rm", "-q", "-f", "--cached", ".agents/hooks.json"]
    ));
    fs::write(dir.path().join(".gitignore"), "!/.agents/hooks.json\n").unwrap();
    assert_eq!(reconcile_workspace(dir.path(), &entry).unwrap(), None);
}

#[test]
fn an_added_folder_goes_where_agy_reads_flags() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let folder = Path::new("/f");
    assert_eq!(
        with_folder(args(&["-p", "x"]), folder),
        ["--add-dir", "/f", "-p", "x"]
    );
    assert_eq!(with_folder(args(&[]), folder), ["--add-dir", "/f"]);
    assert_eq!(
        with_folder(args(&["acp"]), folder),
        ["acp", "--add-dir", "/f"]
    );
    assert!(takes_add_dir(&args(&["acp"])));
    assert!(!takes_add_dir(&args(&["agentview"])));
}

#[test]
fn management_subcommands_get_no_hooks() {
    let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(!wants_hooks(&args(&["models"])));
    assert!(!wants_hooks(&args(&["usage"])));
    assert!(wants_hooks(&args(&["-p", "hi"])));
    assert!(wants_hooks(&args(&[])));
    assert!(wants_hooks(&args(&["acp"])));
}
