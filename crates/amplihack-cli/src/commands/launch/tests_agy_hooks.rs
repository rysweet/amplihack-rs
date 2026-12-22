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
    let first = reconcile(&agents, &entry).unwrap();
    assert_eq!(
        first,
        Reconciled {
            created: true,
            written: true
        }
    );
    let file = agents.join(HOOKS_FILE);
    let mut value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    value["user-own"] = json!({"Stop": [{"type": "command", "command": "true"}]});
    value[OWNED_KEY] = json!({"Stop": [{"type": "command", "command": "old"}]});
    fs::write(&file, serde_json::to_vec(&value).unwrap()).unwrap();
    let second = reconcile(&agents, &entry).unwrap();
    assert_eq!(
        second,
        Reconciled {
            created: false,
            written: true
        }
    );
    let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value[OWNED_KEY], entry);
    assert_eq!(value["user-own"]["Stop"][0]["command"], "true");
    let third = reconcile(&agents, &entry).unwrap();
    assert!(!third.written);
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

#[test]
fn the_global_file_is_read_for_amplihacks_key_only() {
    let home = tempfile::tempdir().unwrap();
    assert!(!global_holds_ours(home.path()));
    let config = home.path().join(".gemini/config");
    fs::create_dir_all(&config).unwrap();
    fs::write(config.join(HOOKS_FILE), r#"{"other": {}}"#).unwrap();
    assert!(!global_holds_ours(home.path()));
    fs::write(config.join(HOOKS_FILE), r#"{"amplihack": {}}"#).unwrap();
    assert!(global_holds_ours(home.path()));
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
fn a_created_file_is_excluded_from_git_once() {
    let dir = tempfile::tempdir().unwrap();
    assert!(git(dir.path(), &["init", "-q"]), "git init");
    exclude_from_git(dir.path(), ".agents/hooks.json").unwrap();
    exclude_from_git(dir.path(), ".agents/hooks.json").unwrap();
    let exclude = fs::read_to_string(dir.path().join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude.matches("/.agents/hooks.json").count(),
        1,
        "{exclude}"
    );
    // Outside a checkout nothing happens.
    let plain = tempfile::tempdir().unwrap();
    exclude_from_git(plain.path(), ".agents/hooks.json").unwrap();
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
