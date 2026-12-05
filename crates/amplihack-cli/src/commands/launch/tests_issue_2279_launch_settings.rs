//! Issue #2279 (C9, D5, R8, AC8): `amplihack claude` passes the hooks block
//! as its own settings source, `--settings <AMPLIHACK_HOME>/runtime/
//! launch-hooks-settings.json`, so a stripped `~/.claude/settings.json`
//! cannot leave a session without amplihack's hooks.
//!
//! API this file pins (in `launch::hook_settings` unless noted):
//! - `LAUNCH_FILE = "runtime/launch-hooks-settings.json"` (relative to AMPLIHACK_HOME)
//! - `Inject::Path` points to the shared unconfigured settings file.
//! - `struct Inputs<'a> { binary_name, extra_args, proxy, newer_stamp,
//!    target: Option<&HookTarget>, amplihack_home: &Path }`
//! - `prepare_with(&Inputs) -> Inject` (pure apart from the file write);
//!   production `prepare` fills `Inputs` from the
//!   environment.
//! - `user_passed_settings(extra_args) -> bool`
//! - `command::build_command_for_dir(.., contract_file, hook_settings: Option<&Path>)`
//!
//! Claude is never run: the tests read the built `Command` and the file.

use super::command::build_command_for_dir;
use super::hook_settings::{
    Inject, Inputs, LAUNCH_FILE, load_extra_hooks, prepare_with, user_passed_settings,
};
use crate::binary_finder::BinaryInfo;
use crate::commands::install::hook_block::{self, HookTarget};
use crate::test_support::home_env_lock;
use serde_json::Value;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

fn target() -> HookTarget {
    HookTarget {
        bin: PathBuf::from("/opt/amplihack-test/bin/amplihack-hooks"),
        limit_resume: true,
    }
}

fn private_home() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    fs::set_permissions(d.path(), fs::Permissions::from_mode(0o700)).unwrap();
    d
}

fn args(a: &[&str]) -> Vec<String> {
    a.iter().map(|s| s.to_string()).collect()
}

fn inputs<'a>(
    home: &'a Path,
    extra: &'a [String],
    t: &'a HookTarget,
    extra_hooks: Option<&'a super::hook_settings::ExtraHooks>,
) -> Inputs<'a> {
    Inputs {
        binary_name: "claude",
        extra_args: extra,
        proxy: false,
        newer_stamp: false,
        target: Some(t),
        amplihack_home: home,
        extra_hooks,
        compact_skill_listing: false,
    }
}

fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

// ── prepare ───────────────────────────────────────────────────────────────

#[test]
fn prepare_writes_a_hooks_only_file_at_0600_in_a_0700_runtime_dir() {
    let home = private_home();
    let t = target();
    let extra = args(&[]);
    let Inject::Path(path) = prepare_with(&inputs(home.path(), &extra, &t, None)) else {
        panic!("expected a path");
    };
    assert_eq!(path, home.path().join(LAUNCH_FILE));
    assert_eq!(mode(&path), 0o600);
    assert_eq!(mode(path.parent().unwrap()), 0o700);
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let keys: Vec<&String> = v.as_object().unwrap().keys().collect();
    assert_eq!(keys, vec!["hooks"], "only hooks: no env, no other key");
    assert_eq!(v["hooks"], hook_block::block(&t));
}

#[test]
fn prepare_rewrites_only_when_the_bytes_differ() {
    let home = private_home();
    let t = target();
    let extra = args(&[]);
    let Inject::Path(path) = prepare_with(&inputs(home.path(), &extra, &t, None)) else {
        panic!("expected a path");
    };
    let ino = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
    prepare_with(&inputs(home.path(), &extra, &t, None));
    assert_eq!(
        std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap()),
        ino,
        "an unchanged file is not replaced"
    );
    let other = HookTarget {
        bin: PathBuf::from("/opt/amplihack-test/bin2/amplihack-hooks"),
        limit_resume: true,
    };
    prepare_with(&inputs(home.path(), &extra, &other, None));
    let v: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["hooks"], hook_block::block(&other));
}

#[test]
fn not_claude_is_skipped() {
    let home = private_home();
    let t = target();
    let extra = args(&[]);
    for name in ["copilot", "codex", "amplifier"] {
        let mut i = inputs(home.path(), &extra, &t, None);
        i.binary_name = name;
        assert!(matches!(prepare_with(&i), Inject::Skip(_)), "{name}");
    }
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn the_litellm_proxy_is_skipped() {
    let home = private_home();
    let t = target();
    let extra = args(&[]);
    let mut i = inputs(home.path(), &extra, &t, None);
    i.proxy = true;
    assert!(matches!(prepare_with(&i), Inject::Skip(_)));
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn a_user_settings_flag_is_skipped_in_both_forms() {
    let home = private_home();
    let t = target();
    for extra in [
        args(&["--settings", "/opt/mine.json"]),
        args(&["--model", "x", "--settings=/opt/mine.json"]),
    ] {
        assert!(user_passed_settings(&extra), "{extra:?}");
        assert!(matches!(
            prepare_with(&inputs(home.path(), &extra, &t, None)),
            Inject::Skip(_)
        ));
    }
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn a_settings_flag_after_a_literal_double_dash_does_not_suppress_injection() {
    let home = private_home();
    let t = target();
    let extra = args(&["--", "--settings", "/opt/mine.json"]);
    assert!(!user_passed_settings(&extra));
    assert!(matches!(
        prepare_with(&inputs(home.path(), &extra, &t, None)),
        Inject::Path(_)
    ));
}

#[test]
fn a_newer_install_stamp_is_skipped_as_an_older_binary() {
    let home = private_home();
    let t = target();
    let extra = args(&[]);
    let mut i = inputs(home.path(), &extra, &t, None);
    i.newer_stamp = true;
    let Inject::Skip(reason) = prepare_with(&i) else {
        panic!("expected Skip");
    };
    assert!(reason.contains("older binary"), "{reason}");
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn no_hooks_binary_is_skipped() {
    let home = private_home();
    let extra = args(&[]);
    let t = target();
    let mut i = inputs(home.path(), &extra, &t, None);
    i.target = None;
    assert!(matches!(prepare_with(&i), Inject::Skip(_)));
}

#[test]
fn a_group_writable_amplihack_home_is_skipped() {
    let home = private_home();
    fs::set_permissions(home.path(), fs::Permissions::from_mode(0o770)).unwrap();
    let t = target();
    let extra = args(&[]);
    assert!(matches!(
        prepare_with(&inputs(home.path(), &extra, &t, None)),
        Inject::NotPrivate
    ));
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn a_symlinked_runtime_dir_is_skipped_and_its_target_untouched() {
    let home = private_home();
    let elsewhere = private_home();
    symlink(elsewhere.path(), home.path().join("runtime")).unwrap();
    let t = target();
    let extra = args(&[]);
    assert!(matches!(
        prepare_with(&inputs(home.path(), &extra, &t, None)),
        Inject::NotPrivate
    ));
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
}

#[test]
fn extra_hooks_are_appended_and_duplicate_commands_are_removed() {
    let home = private_home();
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(
        file.path(),
        serde_json::json!({
            "ignored": true,
            "hooks": {
                "SessionStart": [{"hooks": [
                    {"type": "command", "command": "record-start"},
                    {"type": "command", "command": "record-start"}
                ]}],
                "PostToolUse": [{"hooks": [
                    {"type": "command", "command": "record-tool"}
                ]}]
            }
        })
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600)).unwrap();
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let result = prepare_with(&inputs(home.path(), &args, &t, Some(&extra)));
    let Inject::Scoped(path) = result else {
        panic!("expected launch settings path")
    };
    let configured_bytes = fs::read(&path).unwrap();
    let Inject::Path(default) = prepare_with(&inputs(home.path(), &args, &t, None)) else {
        panic!("expected default settings path")
    };
    let mut baseline = serde_json::to_vec_pretty(&serde_json::json!({
        "hooks": hook_block::block(&t)
    }))
    .unwrap();
    baseline.push(b'\n');
    assert_eq!(fs::read(default).unwrap(), baseline);
    assert_eq!(fs::read(&path).unwrap(), configured_bytes);
    let settings: Value = serde_json::from_slice(&configured_bytes).unwrap();
    let start = settings["hooks"]["SessionStart"].as_array().unwrap();
    let extra_start = start.last().unwrap()["hooks"].as_array().unwrap();
    assert_eq!(extra_start.len(), 1);
    assert_eq!(extra_start[0]["command"], "record-start");
    let tools = settings["hooks"]["PostToolUse"].as_array().unwrap();
    assert_eq!(tools.last().unwrap()["hooks"][0]["command"], "record-tool");
}

fn extra_file(settings: Value) -> tempfile::NamedTempFile {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), settings.to_string()).unwrap();
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600)).unwrap();
    file
}

#[test]
fn deduplication_keeps_hooks_that_differ_in_any_field() {
    let home = private_home();
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"matcher": "a", "hooks": [
            {"type": "command", "command": "fixture-hook", "args": ["one"]},
            {"type": "command", "command": "fixture-hook", "args": ["two"]},
            {"type": "command", "command": "fixture-hook", "args": ["one"]},
            {"type": "command", "command": "fixture-hook", "args": ["one"], "timeout": 5},
            {"type": "command", "command": "fixture-hook", "args": ["one"], "async": true}
        ]},
        {"matcher": "b", "hooks": [
            {"type": "command", "command": "fixture-hook", "args": ["one"]}
        ]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let Inject::Scoped(path) = prepare_with(&inputs(home.path(), &args, &t, Some(&extra))) else {
        panic!("expected launch settings path")
    };
    let settings: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let own = hook_block::block(&t)["SessionStart"]
        .as_array()
        .unwrap()
        .len();
    let groups = &settings["hooks"]["SessionStart"].as_array().unwrap()[own..];
    let kept = |matcher: &str| -> Vec<Value> {
        groups
            .iter()
            .filter(|group| group["matcher"] == matcher)
            .flat_map(|group| group["hooks"].as_array().unwrap().clone())
            .collect()
    };
    assert_eq!(kept("a").len(), 4);
    assert_eq!(kept("b").len(), 1);
}

#[test]
fn a_merged_settings_file_over_the_claude_limit_stops_the_launch() {
    let home = private_home();
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "x".repeat(2 * 1024 * 1024)}]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let Inject::Error(error) = prepare_with(&inputs(home.path(), &args, &t, Some(&extra))) else {
        panic!("expected an error")
    };
    assert!(error.contains(&file.path().display().to_string()));
}

#[test]
fn a_non_utf8_setting_value_is_an_error_naming_the_setting() {
    use std::os::unix::ffi::OsStrExt;
    let _guard = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let name = super::hook_settings::EXTRA_HOOKS_FILE_ENV;
    let previous = std::env::var_os(name);
    unsafe { std::env::set_var(name, std::ffi::OsStr::from_bytes(b"/tmp/\xff.json")) };
    let result = super::hook_settings::extra_hooks_path();
    match previous {
        Some(value) => unsafe { std::env::set_var(name, value) },
        None => unsafe { std::env::remove_var(name) },
    }
    assert!(result.unwrap_err().to_string().contains(name));
}

#[test]
fn an_other_writable_extra_hooks_file_is_rejected() {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), b"{\"hooks\":{}}\n").unwrap();
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o602)).unwrap();
    let error = load_extra_hooks(file.path()).unwrap_err();
    assert!(error.contains(&file.path().display().to_string()));
    assert!(error.contains("writable"));
}

#[test]
fn malformed_extra_hooks_are_rejected() {
    let file = tempfile::NamedTempFile::new().unwrap();
    fs::write(file.path(), b"{\"hooks\":{\"SessionStart\":{}}}").unwrap();
    fs::set_permissions(file.path(), fs::Permissions::from_mode(0o600)).unwrap();
    let error = load_extra_hooks(file.path()).unwrap_err();
    assert!(error.contains(&file.path().display().to_string()));
    assert!(error.contains("schema"));
}

// ── the built Command ─────────────────────────────────────────────────────

fn claude() -> BinaryInfo {
    BinaryInfo {
        name: "claude".to_string(),
        path: PathBuf::from("/opt/amplihack-test/bin/claude"),
        version: Some("2.1.322".to_string()),
    }
}

fn argv(cmd: &std::process::Command) -> Vec<String> {
    cmd.get_args()
        .map(|a: &OsStr| a.to_string_lossy().into_owned())
        .collect()
}

#[test]
fn the_command_carries_settings_path_before_the_users_arguments() {
    let _guard = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let settings = PathBuf::from("/opt/amplihack-test/home/runtime/launch-hooks-settings.json");
    let contract = PathBuf::from("/opt/amplihack-test/home/private/system-prompt-append.md");
    let extra = args(&["--print", "hello"]);
    let cmd = build_command_for_dir(
        &claude(),
        false,
        false,
        false,
        &extra,
        None,
        false,
        None,
        Some(&contract),
        Some(&settings),
    )
    .unwrap();
    let a = argv(&cmd);
    let at = a
        .iter()
        .position(|x| x == "--settings")
        .unwrap_or_else(|| panic!("--settings missing: {a:?}"));
    assert_eq!(a[at + 1], settings.to_string_lossy());
    let user = a.iter().position(|x| x == "--print").unwrap();
    assert!(
        at < user,
        "--settings goes before the user's arguments: {a:?}"
    );
    assert!(
        !a.iter().any(|x| x.contains("\"hooks\"")),
        "a path, never inline JSON (#2030): {a:?}"
    );
}

#[test]
fn no_settings_path_means_no_settings_flag() {
    let _guard = home_env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let contract = PathBuf::from("/opt/amplihack-test/home/private/system-prompt-append.md");
    let extra = args(&[]);
    let cmd = build_command_for_dir(
        &claude(),
        false,
        false,
        false,
        &extra,
        None,
        false,
        None,
        Some(&contract),
        Default::default(),
    )
    .unwrap();
    assert!(!argv(&cmd).iter().any(|x| x == "--settings"));
}

// ── extra hooks turn every skip into an abort ─────────────────────────────

#[test]
fn extra_hooks_turn_every_skip_reason_into_an_error_naming_the_file() {
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "fixture-hook"}]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let named = file.path().display().to_string();
    for skip in [
        Inject::Skip("older binary than the install stamp"),
        Inject::Skip("no hooks binary"),
        Inject::Skip("no amplihack home"),
        Inject::NotPrivate,
    ] {
        let Inject::Error(error) = super::hook_settings::settle_skip(skip, Some(&extra)) else {
            panic!("expected an error")
        };
        assert!(error.contains(&named), "{error}");
    }
}

#[test]
fn without_extra_hooks_a_skip_stays_a_skip() {
    assert!(matches!(
        super::hook_settings::settle_skip(Inject::Skip("no hooks binary"), None),
        Inject::Skip(_)
    ));
    assert!(matches!(
        super::hook_settings::settle_skip(Inject::NotPrivate, None),
        Inject::NotPrivate
    ));
}

// #3547: a run started before an install keeps its extra hooks.
#[test]
fn a_newer_stamp_with_extra_hooks_writes_only_the_scoped_file() {
    let home = private_home();
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "fixture-hook"}]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let mut i = inputs(home.path(), &args, &t, Some(&extra));
    i.newer_stamp = true;
    let Inject::Scoped(scoped) = prepare_with(&i) else {
        panic!("expected a scoped file");
    };
    let v: Value = serde_json::from_slice(&fs::read(&scoped).unwrap()).unwrap();
    let commands: Vec<&str> = v["hooks"]["SessionStart"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|group| group["hooks"].as_array().unwrap())
        .filter_map(|hook| hook["command"].as_str())
        .collect();
    assert!(commands.iter().any(|c| c.contains(t.bin.to_str().unwrap())));
    assert_eq!(commands.last(), Some(&"fixture-hook"));
    assert!(!home.path().join(LAUNCH_FILE).exists());
}

#[test]
fn a_newer_stamp_with_extra_hooks_and_no_hooks_binary_aborts() {
    let home = private_home();
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "fixture-hook"}]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let mut i = inputs(home.path(), &args, &t, Some(&extra));
    i.newer_stamp = true;
    i.target = None;
    let skip = prepare_with(&i);
    assert!(matches!(
        super::hook_settings::settle_skip(skip, Some(&extra)),
        Inject::Error(_)
    ));
    assert!(!home.path().join("runtime").exists());
}

#[test]
fn a_launch_clears_files_left_by_a_launcher_that_was_killed() {
    let home = private_home();
    let file = extra_file(serde_json::json!({"hooks": {"SessionStart": [
        {"hooks": [{"type": "command", "command": "fixture-hook"}]}
    ]}}));
    let extra = load_extra_hooks(file.path()).unwrap();
    let args = args(&[]);
    let t = target();
    let first = prepare_with(&inputs(home.path(), &args, &t, Some(&extra)));
    let runtime = home.path().join("runtime");
    // Pid 2^22 + 1 is above the Linux default pid_max, so no such process.
    let dead = runtime.join("launch-hooks-4194305-abcdef.json");
    let alive = runtime.join(format!("launch-hooks-{}-abcdef.json", std::process::id()));
    let foreign = runtime.join("launch-hooks-notapid.json");
    for path in [&dead, &alive, &foreign] {
        fs::write(path, b"{}").unwrap();
    }
    let second = prepare_with(&inputs(home.path(), &args, &t, Some(&extra)));
    assert!(!dead.exists());
    assert!(alive.exists());
    assert!(foreign.exists());
    assert!(matches!(first, Inject::Scoped(_)) && matches!(second, Inject::Scoped(_)));
}
