use super::*;

// -------------------------------------------------------------------------
// format_recipe_run_result — output formatting
// -------------------------------------------------------------------------

fn make_result(success: bool) -> RecipeRunResult {
    RecipeRunResult {
        recipe_name: "test-recipe".to_string(),
        success,
        step_results: vec![RecipeRunStepResult {
            step_id: "step-1".to_string(),
            status: if success {
                "completed".to_string()
            } else {
                "failed".to_string()
            },
            output: "step output here".to_string(),
            error: if success {
                String::new()
            } else {
                "something broke".to_string()
            },
            ..Default::default()
        }],
        context: Default::default(),
        ..Default::default()
    }
}

/// JSON format must include recipe_name, success, and step_results.
#[test]
fn test_format_recipe_run_result_json_contains_required_fields() {
    let result = make_result(true);
    let json_str = format::format_recipe_run_result(&result, OutputFormat::Json, false)
        .expect("format failed");

    let parsed: serde_json::Value =
        serde_json::from_str(&json_str).expect("output must be valid JSON");

    assert_eq!(
        parsed["recipe_name"].as_str(),
        Some("test-recipe"),
        "JSON output must contain 'recipe_name'"
    );
    assert_eq!(
        parsed["success"].as_bool(),
        Some(true),
        "JSON output must contain 'success: true'"
    );
    assert!(
        parsed["step_results"].is_array(),
        "JSON output must contain 'step_results' array"
    );
    assert_eq!(
        parsed["step_results"][0]["step_id"].as_str(),
        Some("step-1"),
        "step_results must contain step_id"
    );
}

/// Table format success output must contain '✓' symbol and recipe name.
#[test]
fn test_format_recipe_run_result_table_shows_success_symbol() {
    let result = make_result(true);
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");

    assert!(
        table.contains("✓ Success") || table.contains("✓"),
        "Table output must show success symbol '✓'. Got:\n{table}"
    );
    assert!(
        table.contains("test-recipe"),
        "Table output must show the recipe name. Got:\n{table}"
    );
}

/// Table format failure output must contain '✗' symbol.
#[test]
fn test_format_recipe_run_result_table_shows_failure_symbol() {
    let result = make_result(false);
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");

    assert!(
        table.contains("✗ Failed") || table.contains("✗"),
        "Table output must show failure symbol '✗'. Got:\n{table}"
    );
    assert!(
        table.contains("something broke"),
        "Table output must show the step error message. Got:\n{table}"
    );
}

/// Table format must show step status symbol per status string.
#[test]
fn test_format_recipe_run_result_table_step_symbols() {
    let result = RecipeRunResult {
        recipe_name: "r".to_string(),
        success: true,
        step_results: vec![
            RecipeRunStepResult {
                step_id: "s1".to_string(),
                status: "completed".to_string(),
                output: String::new(),
                error: String::new(),
                ..Default::default()
            },
            RecipeRunStepResult {
                step_id: "s2".to_string(),
                status: "skipped".to_string(),
                output: String::new(),
                error: String::new(),
                ..Default::default()
            },
            RecipeRunStepResult {
                step_id: "s3".to_string(),
                status: "failed".to_string(),
                output: String::new(),
                error: String::new(),
                ..Default::default()
            },
        ],
        context: Default::default(),
        ..Default::default()
    };
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");

    assert!(table.contains("✓"), "completed step must show '✓'");
    assert!(table.contains("⊘"), "skipped step must show '⊘'");
    assert!(table.contains("✗"), "failed step must show '✗'");
}

// -------------------------------------------------------------------------
// recipe run correlation formatting — TDD tests for issue #753
// -------------------------------------------------------------------------

fn make_correlated_result() -> RecipeRunResult {
    serde_json::from_value(serde_json::json!({
        "recipe_name": "default-workflow",
        "success": true,
        "run_id": "5b60657b-76ef-4f49-8a22-8b89ed75f43e",
        "log_pointer": {
            "run_id": "5b60657b-76ef-4f49-8a22-8b89ed75f43e",
            "recipe_name": "default-workflow",
            "status": "success",
            "worktree": "/tmp/amplihack-worktree",
            "branch": "feat/issue-753",
            "child_pid": 41822,
            "exit_code": 0,
            "runner_path": "/tmp/bin/recipe-runner-rs",
            "log_paths": {
                "jsonl": "/tmp/default-workflow.jsonl"
            }
        },
        "step_results": []
    }))
    .expect("correlated result fixture must deserialize")
}

#[test]
fn test_format_recipe_run_result_table_shows_run_id_and_log_pointer_summary() {
    let result = make_correlated_result();
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");

    assert!(
        table.contains("Run ID: 5b60657b-76ef-4f49-8a22-8b89ed75f43e"),
        "table output must show stable recipe run id. Got:\n{table}"
    );
    assert!(
        table.contains("Log pointer:"),
        "table output must include a concise final pointer summary. Got:\n{table}"
    );
    assert!(
        table.contains("status=success"),
        "log pointer summary must include final status. Got:\n{table}"
    );
    assert!(
        table.contains("branch=feat/issue-753"),
        "log pointer summary must include branch when known. Got:\n{table}"
    );
    assert!(
        table.contains("worktree=/tmp/amplihack-worktree"),
        "log pointer summary must include worktree when known. Got:\n{table}"
    );
    assert!(
        table.contains("child_pid=41822"),
        "log pointer summary must include child PID when known. Got:\n{table}"
    );
}

#[test]
fn log_pointer_summary_writes_a_free_text_reason_as_one_json_string() {
    // #3427: the reason holds spaces, semicolons and quotes; a key=value
    // reader of the line must get it whole.
    let reason =
        r#"the build loop ended handoff with no pull request; branch feat/x; detail="a b""#;
    let mut result = make_correlated_result();
    let pointer = result.log_pointer.as_mut().expect("pointer");
    pointer.status = "failure".to_string();
    pointer.reason = Some(reason.to_string());
    let line = format::format_log_pointer_summary(pointer);
    let (_, tail) = line.split_once(" reason=").expect("reason written");
    let parsed: String = serde_json::from_str(tail).expect("reason is one JSON string at the end");
    assert_eq!(parsed, reason, "{line}");
    assert!(line.starts_with("status=failure "), "{line}");
}

#[test]
fn test_format_recipe_run_result_json_preserves_run_id_and_log_pointer_fields() {
    let result = make_correlated_result();
    let json_str = format::format_recipe_run_result(&result, OutputFormat::Json, false)
        .expect("format failed");
    let parsed: serde_json::Value =
        serde_json::from_str(&json_str).expect("output must be valid JSON");

    assert_eq!(
        parsed["run_id"].as_str(),
        Some("5b60657b-76ef-4f49-8a22-8b89ed75f43e"),
        "JSON output must preserve additive run_id field"
    );
    assert_eq!(
        parsed["log_pointer"]["status"].as_str(),
        Some("success"),
        "JSON output must preserve additive log_pointer status"
    );
    assert_eq!(
        parsed["log_pointer"]["runner_path"].as_str(),
        Some("/tmp/bin/recipe-runner-rs"),
        "JSON output must preserve additive log_pointer runner path"
    );
}

#[test]
fn test_format_recipe_run_result_yaml_preserves_run_id_and_log_pointer_fields() {
    let result = make_correlated_result();
    let yaml_str = format::format_recipe_run_result(&result, OutputFormat::Yaml, false)
        .expect("format failed");
    let parsed: serde_yaml::Value =
        serde_yaml::from_str(&yaml_str).expect("output must be valid YAML");

    assert_eq!(
        parsed["run_id"].as_str(),
        Some("5b60657b-76ef-4f49-8a22-8b89ed75f43e"),
        "YAML output must preserve additive run_id field"
    );
    assert_eq!(
        parsed["log_pointer"]["status"].as_str(),
        Some("success"),
        "YAML output must preserve additive log_pointer status"
    );
}

// -------------------------------------------------------------------------
// find_recipe_runner_binary — error message quality
// -------------------------------------------------------------------------

/// When recipe-runner-rs is not installed and RECIPE_RUNNER_RS_PATH is not
/// set, find_recipe_runner_binary must return an Err with an actionable
/// error message directing the user to install the binary.
#[test]
fn test_find_recipe_runner_binary_error_message_is_actionable() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if which_recipe_runner_available() {
        return;
    }
    let previous_runner = std::env::var_os("RECIPE_RUNNER_RS_PATH");
    unsafe { std::env::remove_var("RECIPE_RUNNER_RS_PATH") };

    let result = binary::find_recipe_runner_binary();
    restore_recipe_runner_path(previous_runner);
    assert!(
        result.is_err(),
        "find_recipe_runner_binary must fail when binary is not installed. Got: {:?}",
        result.ok()
    );
    let msg = result.unwrap_err().to_string();
    assert!(
        msg.contains("recipe-runner-rs"),
        "Error message must name the binary. Got: {msg}"
    );
    assert!(
        msg.contains("cargo install") || msg.contains("RECIPE_RUNNER_RS_PATH"),
        "Error message must suggest how to fix the problem. Got: {msg}"
    );
}

/// When RECIPE_RUNNER_RS_PATH points to a non-existent file, the env override
/// must be ignored and discovery falls through to the standard locations.
#[test]
fn test_find_recipe_runner_binary_ignores_nonexistent_env_path() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let previous_runner = std::env::var_os("RECIPE_RUNNER_RS_PATH");
    unsafe {
        std::env::set_var(
            "RECIPE_RUNNER_RS_PATH",
            "/nonexistent/path/recipe-runner-rs",
        )
    };

    let result = binary::find_recipe_runner_binary();

    restore_recipe_runner_path(previous_runner);

    match result {
        Ok(path) => {
            assert!(
                path.is_file(),
                "Resolved binary must be a real file. Got: {path:?}"
            );
            assert_ne!(
                path,
                std::path::PathBuf::from("/nonexistent/path/recipe-runner-rs"),
                "Must not return the invalid env path"
            );
        }
        Err(e) => {
            assert!(
                e.to_string().contains("recipe-runner-rs"),
                "Error must mention the binary name. Got: {e}"
            );
        }
    }
}

fn restore_recipe_runner_path(previous_runner: Option<std::ffi::OsString>) {
    match previous_runner {
        Some(value) => unsafe { std::env::set_var("RECIPE_RUNNER_RS_PATH", value) },
        None => unsafe { std::env::remove_var("RECIPE_RUNNER_RS_PATH") },
    }
}

#[test]
fn test_meaningful_stderr_tail_skips_progress_noise() {
    let tail = execute::meaningful_stderr_tail(
        "▶ step-02b-analyze-codebase\n  [agent] ... working\nreal error one\n✓ step-02b-analyze-codebase\nreal error two\n",
    );

    assert_eq!(tail, "real error one\nreal error two");
}

#[test]
fn test_meaningful_stderr_tail_reports_discarded_lines() {
    let tail = execute::meaningful_stderr_tail(
        "error one\nerror two\nerror three\nerror four\nerror five\nerror six\n",
    );

    assert!(
        tail.contains("error two"),
        "tail should retain recent lines: {tail}"
    );
    assert!(
        tail.contains("[truncated: discarded 1 stderr lines]"),
        "tail should report omitted diagnostics: {tail}"
    );
}

#[test]
fn test_meaningful_stderr_tail_includes_prior_buffer_drops() {
    let tail = execute::meaningful_stderr_tail_with_prior_drops(
        "error one\nerror two\nerror three\nerror four\nerror five\nerror six\n",
        300,
    );

    assert!(
        tail.contains("[truncated: discarded 301 stderr lines]"),
        "tail should include lines discarded before bounded tail capture: {tail}"
    );
}

/// Returns true if recipe-runner-rs appears to be available on this system.
fn which_recipe_runner_available() -> bool {
    crate::rust_toolchain::find_recipe_runner().is_some()
}

// =========================================================================
// Issue #1619 (TDD): the Model tiers section is additive.
//
// The run summary gains a section naming the model and effort each step ran
// on. The step status line and the `    Output: ` line are a machine-read
// contract — `amplifier-bundle/tools/autodrive_loop.sh` parses them with awk
// to read the LOOP_HEALTH verdict (issue #1512) — so this pins their exact
// shape before the section is added. `tests_autodrive_health_log.rs` runs the
// script's own awk over this output; this test states the shape in one place
// so a reviewer can see what must not move.
// =========================================================================

#[test]
fn the_machine_read_step_lines_keep_their_exact_shape() {
    let result = RecipeRunResult {
        recipe_name: "tiered".to_string(),
        success: true,
        step_results: vec![RecipeRunStepResult {
            step_id: "step-04-enforce-loop-verdict".to_string(),
            status: "completed".to_string(),
            output: "LOOP_HEALTH: HEALTHY".to_string(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");
    assert!(
        table.contains("  ✓ step-04-enforce-loop-verdict: completed"),
        "two spaces, the symbol, the label, a colon and the status — adding a model \
         tiers section must not reshape this line:\n{table}"
    );
    assert!(
        table.contains("    Output: LOOP_HEALTH: HEALTHY"),
        "four spaces and `Output: ` — the awk in autodrive_loop.sh reads this:\n{table}"
    );
}

#[test]
fn a_run_with_no_tiered_launch_prints_no_model_tiers_section() {
    let result = make_result(true);
    let table = format::format_recipe_run_result(&result, OutputFormat::Table, false)
        .expect("format failed");
    assert!(
        !table.contains("Model tiers:"),
        "the section appears only when a launch recorded a tier; an empty heading is \
         noise in every summary that has nothing to report:\n{table}"
    );
}
