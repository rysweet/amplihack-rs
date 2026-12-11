//! Issue #1658 (E): install wiring for `amplihack-hooks limit-resume`.
//!
//! `StopFailure`, matcher `rate_limit`, timeout `LIMIT_RESUME_TIMEOUT_SECS`
//! and `asyncRewake: true`. `asyncRewake` appears on that wrapper only; every
//! other wrapper is written exactly as before.

use super::helpers::create_exe_stub;
use super::*;
use amplihack_utils::rotator_status::{
    LIMIT_RESUME_TIMEOUT_MARGIN, LIMIT_RESUME_TIMEOUT_SECS, MAX_WAIT,
};
use serde_json::{Value, json};

const PLUGIN_HOOKS: &str = include_str!("../../../../../../claude-plugin/hooks.json");

fn subcmd(spec: &HookSpec) -> &'static str {
    let HookCommandKind::BinarySubcmd { subcmd } = &spec.cmd;
    subcmd
}

fn stop_failure_spec() -> &'static HookSpec {
    let found: Vec<&HookSpec> = AMPLIHACK_HOOK_SPECS
        .iter()
        .filter(|s| s.event == "StopFailure")
        .collect();
    assert_eq!(found.len(), 1, "exactly one StopFailure spec");
    found[0]
}

/// The wrapper shape every existing spec had before #1658, built without
/// `build_hook_wrapper`.
fn legacy_wrapper(spec: &HookSpec, bin: &std::path::Path) -> Value {
    let mut hook = json!({
        "type": "command",
        "command": format!("\"{}\" {}", bin.display(), subcmd(spec)),
    });
    if let Some(t) = spec.timeout {
        hook["timeout"] = json!(t);
    }
    let mut w = json!({});
    if let Some(m) = spec.matcher {
        w["matcher"] = json!(m);
    }
    w["hooks"] = json!([hook]);
    w
}

// ── Spec and contract ───────────────────────────────────────────────────────

#[test]
fn stop_failure_spec_runs_limit_resume_on_rate_limit_with_async_rewake() {
    let spec = stop_failure_spec();
    assert_eq!(subcmd(spec), "limit-resume");
    assert_eq!(spec.matcher, Some("rate_limit"));
    assert_eq!(spec.timeout, Some(LIMIT_RESUME_TIMEOUT_SECS));
    assert!(spec.async_rewake);
}

#[test]
fn only_the_resume_specs_have_async_rewake() {
    // Issue #3777: `move-resume` on `Stop` runs in the background beside
    // `limit-resume` on `StopFailure`.
    for spec in AMPLIHACK_HOOK_SPECS.iter() {
        assert_eq!(
            spec.async_rewake,
            matches!(subcmd(spec), "limit-resume" | "move-resume"),
            "{} {}",
            spec.event,
            subcmd(spec)
        );
    }
}

#[test]
fn wait_plus_the_margin_is_shorter_than_the_registered_timeout() {
    // Issue #2085: the hook waits on events, not a poll interval; the
    // margin keeps its own deadline inside the timeout Claude Code enforces.
    assert!((MAX_WAIT + LIMIT_RESUME_TIMEOUT_MARGIN).as_secs() < LIMIT_RESUME_TIMEOUT_SECS);
    assert_eq!(
        LIMIT_RESUME_TIMEOUT_SECS, 608_400,
        "the registered value stays"
    );
}

// ── Wrapper JSON ────────────────────────────────────────────────────────────

#[test]
fn stop_failure_wrapper_json() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let w = hooks::build_hook_wrapper(stop_failure_spec(), &bin);
    assert_eq!(
        w,
        json!({
            "matcher": "rate_limit",
            "hooks": [{
                "type": "command",
                "command": format!("\"{}\" limit-resume", bin.display()),
                "timeout": LIMIT_RESUME_TIMEOUT_SECS,
                "asyncRewake": true
            }]
        })
    );
}

#[test]
fn every_other_wrapper_is_byte_identical_to_before() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    for spec in AMPLIHACK_HOOK_SPECS.iter().filter(|s| !s.async_rewake) {
        let built = hooks::build_hook_wrapper(spec, &bin);
        let want = legacy_wrapper(spec, &bin);
        assert_eq!(
            serde_json::to_string(&built).unwrap(),
            serde_json::to_string(&want).unwrap(),
            "{} {}",
            spec.event,
            subcmd(spec)
        );
        assert!(
            !serde_json::to_string(&built)
                .unwrap()
                .contains("asyncRewake")
        );
    }
}

// ── wrapper_matches ─────────────────────────────────────────────────────────

#[test]
fn wrapper_without_async_rewake_does_not_match_the_stop_failure_spec() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let spec = stop_failure_spec();
    let good = hooks::build_hook_wrapper(spec, &bin);
    assert!(hooks::wrapper_matches(&good, spec, "amplihack"));

    let mut stale = good.clone();
    stale["hooks"][0]
        .as_object_mut()
        .unwrap()
        .remove("asyncRewake");
    assert!(!hooks::wrapper_matches(&stale, spec, "amplihack"));

    let mut off = good.clone();
    off["hooks"][0]["asyncRewake"] = json!(false);
    assert!(!hooks::wrapper_matches(&off, spec, "amplihack"));
}

#[test]
fn wrapper_with_async_rewake_does_not_match_a_plain_spec() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let stop = AMPLIHACK_HOOK_SPECS
        .iter()
        .find(|s| s.event == "Stop")
        .unwrap();
    let mut w = hooks::build_hook_wrapper(stop, &bin);
    assert!(hooks::wrapper_matches(&w, stop, "amplihack"));
    w["hooks"][0]["asyncRewake"] = json!(true);
    assert!(!hooks::wrapper_matches(&w, stop, "amplihack"));
}

// ── hook_block::merge ───────────────────────────────────────────────────────

fn full_target(bin: &std::path::Path) -> hook_block::HookTarget {
    hook_block::HookTarget {
        bin: bin.to_path_buf(),
        limit_resume: true,
    }
}

fn amplihack_stop_failure_wrappers(settings: &Value) -> Vec<&Value> {
    settings["hooks"]["StopFailure"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|w| {
                    w["hooks"][0]["command"]
                        .as_str()
                        .is_some_and(|c| c.ends_with("limit-resume"))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn install_registers_stop_failure_once_and_is_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let mut settings = json!({});
    hook_block::merge(&mut settings, &full_target(&bin));
    hook_block::merge(&mut settings, &full_target(&bin));
    let found = amplihack_stop_failure_wrappers(&settings);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0]["hooks"][0]["asyncRewake"], json!(true));
}

#[test]
fn install_replaces_a_stale_stop_failure_wrapper_without_async_rewake() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let mut settings = json!({
        "hooks": {"StopFailure": [{
            "matcher": "rate_limit",
            "hooks": [{
                "type": "command",
                "command": format!("\"{}\" limit-resume", bin.display()),
                "timeout": 60
            }]
        }]}
    });
    hook_block::merge(&mut settings, &full_target(&bin));
    let found = amplihack_stop_failure_wrappers(&settings);
    assert_eq!(found.len(), 1, "{settings:#}");
    assert_eq!(found[0]["hooks"][0]["asyncRewake"], json!(true));
    assert_eq!(
        found[0]["hooks"][0]["timeout"],
        json!(LIMIT_RESUME_TIMEOUT_SECS)
    );
}

#[test]
fn install_keeps_unrelated_user_stop_failure_hooks() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let user = json!({
        "matcher": "overloaded",
        "hooks": [{"type": "command", "command": "/usr/local/bin/notify-me"}]
    });
    let mut settings = json!({"hooks": {"StopFailure": [user.clone()]}});
    hook_block::merge(&mut settings, &full_target(&bin));
    let all = settings["hooks"]["StopFailure"].as_array().unwrap();
    assert!(all.contains(&user), "user hook dropped: {settings:#}");
    assert_eq!(amplihack_stop_failure_wrappers(&settings).len(), 1);
}

// ── Claude Code version gate (#1659) ────────────────────────────────────────

#[test]
fn claude_code_before_2_1_306_is_too_old_for_limit_resume() {
    for old in ["2.1.305", "2.1.77", "2.0.99", "1.9.0"] {
        assert!(settings::too_old_for_limit_resume(old), "{old}");
    }
    for ok in ["2.1.306", "2.1.310", "2.2.0", "3.0.0"] {
        assert!(!settings::too_old_for_limit_resume(ok), "{ok}");
    }
    assert!(
        !settings::too_old_for_limit_resume("unknown"),
        "unknown is not old"
    );
}

#[test]
fn too_old_a_claude_gets_no_stop_failure_and_loses_a_stale_one() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let user = json!({
        "matcher": "overloaded",
        "hooks": [{"type": "command", "command": "/usr/local/bin/notify-me"}]
    });
    let mut settings = json!({});
    settings::register_hooks(&mut settings, &bin, true);
    settings["hooks"]["StopFailure"]
        .as_array_mut()
        .unwrap()
        .push(user.clone());

    settings::register_hooks(&mut settings, &bin, false);
    assert_eq!(
        settings["hooks"]["StopFailure"],
        json!([user]),
        "{settings:#}"
    );
    assert!(settings["hooks"].get("SessionStart").is_some());
    assert!(settings::missing_hook_registrations(&settings, false).is_empty());
    assert!(settings::validate_amplihack_native_hook_contract(&settings, false, &bin).is_empty());

    let mut only_ours = json!({});
    settings::register_hooks(&mut only_ours, &bin, true);
    settings::register_hooks(&mut only_ours, &bin, false);
    assert!(
        only_ours["hooks"].get("StopFailure").is_none(),
        "{only_ours:#}"
    );
}

#[test]
fn wrapper_with_an_outdated_timeout_does_not_match() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let spec = stop_failure_spec();
    let mut w = hooks::build_hook_wrapper(spec, &bin);
    w["hooks"][0]["timeout"] = json!(18_000);
    assert!(!hooks::wrapper_matches(&w, spec, "amplihack"));
    w["hooks"][0].as_object_mut().unwrap().remove("timeout");
    assert!(!hooks::wrapper_matches(&w, spec, "amplihack"));
}

// ── Claude Code plugin manifest ─────────────────────────────────────────────

#[test]
fn plugin_manifest_registers_the_same_stop_failure_entry() {
    let manifest: Value = serde_json::from_str(PLUGIN_HOOKS).unwrap();
    let wrappers = manifest["hooks"]["StopFailure"]
        .as_array()
        .expect("claude-plugin/hooks.json has StopFailure");
    assert_eq!(wrappers.len(), 1);
    let w = &wrappers[0];
    assert_eq!(w["matcher"], json!("rate_limit"));
    let hooks = w["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    let h = &hooks[0];
    assert_eq!(h["type"], json!("command"));
    assert_eq!(
        h["command"],
        json!("\"${CLAUDE_PLUGIN_ROOT}/claude-plugin/bin/amplihack-hook\" limit-resume")
    );
    assert_eq!(h["timeout"], json!(LIMIT_RESUME_TIMEOUT_SECS));
    assert_eq!(h["asyncRewake"], json!(true));
}

/// Issue #3777: the plugin registers `move-resume` on `Stop` as the
/// install does, after the `stop` hook.
#[test]
fn plugin_manifest_registers_the_move_resume_entry() {
    let manifest: Value = serde_json::from_str(PLUGIN_HOOKS).unwrap();
    let wrappers = manifest["hooks"]["Stop"].as_array().unwrap();
    assert_eq!(wrappers.len(), 1);
    let hooks = wrappers[0]["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 2);
    assert!(!hooks[0].to_string().contains("asyncRewake"));
    assert_eq!(
        hooks[1],
        json!({
            "type": "command",
            "command": "\"${CLAUDE_PLUGIN_ROOT}/claude-plugin/bin/amplihack-hook\" move-resume",
            "timeout": LIMIT_RESUME_TIMEOUT_SECS,
            "asyncRewake": true
        })
    );
}

#[test]
fn plugin_manifest_has_async_rewake_nowhere_else() {
    let manifest: Value = serde_json::from_str(PLUGIN_HOOKS).unwrap();
    for (event, wrappers) in manifest["hooks"].as_object().unwrap() {
        if event == "StopFailure" {
            continue;
        }
        if event == "Stop" {
            // Only `move-resume`, checked above (#3777).
            continue;
        }
        assert!(
            !wrappers.to_string().contains("asyncRewake"),
            "{event} must not carry asyncRewake"
        );
    }
}

// ── #1660 leftovers on the implicit path (crusty #1687 round 1) ────────────

/// settings.json as #1660 left it: every hook registered, `StopFailure`
/// included, written literally rather than by this build.
fn settings_from_1660(bin: &std::path::Path) -> Value {
    let mut settings = json!({});
    settings::register_hooks(&mut settings, bin, false);
    settings["hooks"]["StopFailure"] = json!([{
        "matcher": "rate_limit",
        "hooks": [{
            "type": "command",
            "command": format!("\"{}\" limit-resume", bin.display()),
            "timeout": LIMIT_RESUME_TIMEOUT_SECS,
            "asyncRewake": true
        }]
    }]);
    settings
}

fn write_settings(dir: &std::path::Path, settings: &Value) -> std::path::PathBuf {
    let path = dir.join("settings.json");
    std::fs::write(&path, settings.to_string()).unwrap();
    path
}

#[test]
fn a_1660_stop_failure_entry_is_a_limit_resume_registration() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    assert!(settings::has_limit_resume_registration(
        &settings_from_1660(&bin)
    ));

    // A user's own StopFailure hook is not ours.
    let mut users_only = json!({});
    settings::register_hooks(&mut users_only, &bin, false);
    users_only["hooks"]["StopFailure"] = json!([{
        "matcher": "rate_limit",
        "hooks": [{"type": "command", "command": "/usr/local/bin/notify-me"}]
    }]);
    assert!(!settings::has_limit_resume_registration(&users_only));
}

/// Issue #2279: the launch repair sees a #1660 entry as drift for an old
/// `claude` (`extra` StopFailure) and as current for a current one.
#[test]
fn a_1660_entry_is_extra_drift_only_for_an_old_claude() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let settings = settings_from_1660(&bin);
    let old = hook_block::HookTarget {
        bin: bin.clone(),
        limit_resume: false,
    };
    assert_eq!(
        hook_block::drift(&settings, &old).extra,
        vec!["StopFailure".to_string()]
    );
    // Issue #3777: for a current claude the #1660 file lacks only the
    // `Stop` `move-resume` entry this build adds.
    let current = hook_block::drift(&settings, &full_target(&bin));
    assert_eq!(current.missing, vec!["Stop".to_string()]);
    assert!(current.extra.is_empty() && current.differing.is_empty());
}

/// The repair the bootstrap runs on a flagged file removes the entry.
#[test]
fn the_bootstrap_repair_removes_a_1660_entry_for_an_old_claude() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let mut settings = settings_from_1660(&bin);
    settings::register_hooks(&mut settings, &bin, false);
    assert!(!settings::has_limit_resume_registration(&settings));
    assert!(
        settings["hooks"].get("StopFailure").is_none(),
        "{settings:#}"
    );
}

fn implicit_notice(path: &std::path::Path, old_claude: Option<&str>) -> String {
    let mut notice = Vec::new();
    warn_implicit_hook_drift_for(&mut notice, path, old_claude);
    String::from_utf8(notice).unwrap()
}

/// The implicit re-stage reports a #1660 entry to a user whose Claude Code
/// is too old, and names `amplihack install`.
#[test]
fn the_implicit_restage_reports_a_1660_entry_for_an_old_claude() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let path = write_settings(temp.path(), &settings_from_1660(&bin));

    let notice = implicit_notice(&path, Some("2.1.76"));
    assert!(notice.contains("StopFailure"), "{notice}");
    assert!(notice.contains("2.1.76"), "{notice}");
    assert!(notice.contains("amplihack install"), "{notice}");
    assert!(notice.contains("ignores the whole file"), "{notice}");

    // A current claude keeps the entry; it is told only of the `Stop`
    // `move-resume` entry this build adds (issue #3777).
    let current = implicit_notice(&path, None);
    assert!(current.contains("Stop (move-resume)"), "{current}");
    assert!(!current.contains("StopFailure"), "{current}");
}

/// An old `claude` with no `StopFailure` entry: nothing to report.
#[test]
fn the_implicit_restage_is_silent_for_an_old_claude_without_the_entry() {
    let temp = tempfile::tempdir().unwrap();
    let bin = create_exe_stub(temp.path(), "amplihack-hooks");
    let mut settings = json!({});
    settings::register_hooks(&mut settings, &bin, false);
    let path = write_settings(temp.path(), &settings);

    assert_eq!(implicit_notice(&path, Some("2.1.76")), "");
}
