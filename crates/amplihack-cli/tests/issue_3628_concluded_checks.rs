//! #3628: the quality loop and the finalisation rollup read a check with a
//! conclusion and a completion time as finished, whatever its status says.
//! `gh pr list` reports an unfinished check with an empty conclusion and the
//! zero completion time.

#![cfg(unix)]

use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

const CONCLUDED: &str = "2026-01-01T00:00:00Z";
const ZERO_TIME: &str = "0001-01-01T00:00:00Z";

fn bundle(relative: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle")
        .join(relative)
}

fn rollup(conclusion: &str, completed_at: &str) -> Value {
    json!([{"__typename":"CheckRun","name":"build","status":"IN_PROGRESS",
        "conclusion":conclusion,"completedAt":completed_at}])
}

fn run(script: &str, args: &[&str], path: &str, input: &str) -> String {
    let mut child = Command::new("bash")
        .args(["-c", script, "_"])
        .args(args)
        .env("PATH", path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn the_finalisation_rollup_reads_a_concluded_check_as_finished() {
    let tool = bundle("tools/workflow_finalization_pr_signal.sh");
    let path = std::env::var("PATH").unwrap();
    for (conclusion, completed_at, class) in [
        ("SUCCESS", CONCLUDED, "green"),
        ("FAILURE", CONCLUDED, "failing"),
        ("", ZERO_TIME, "pending"),
    ] {
        let view = json!({"statusCheckRollup": rollup(conclusion, completed_at)});
        let got = run(
            r#". "$1"; _finalization_pr_rollup_class"#,
            &[tool.to_str().unwrap()],
            &path,
            &view.to_string(),
        );
        assert_eq!(got.trim(), class, "{view}");
    }
}

#[test]
fn the_quality_loop_reads_a_concluded_check_as_finished() {
    let recipe: serde_yaml::Value =
        serde_yaml::from_str(&fs::read_to_string(bundle("recipes/quality-loop.yaml")).unwrap())
            .unwrap();
    let survey = recipe["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|step| step["id"].as_str() == Some("survey-open-prs"))
        .and_then(|step| step["command"].as_str())
        .unwrap();
    for (conclusion, completed_at, bucket) in
        [("SUCCESS", CONCLUDED, "green"), ("", ZERO_TIME, "stale")]
    {
        let dir = tempfile::tempdir().unwrap();
        let prs = json!([{"number":1,"mergeable":"MERGEABLE","isDraft":false,
            "statusCheckRollup": rollup(conclusion, completed_at)}]);
        fs::write(dir.path().join("prs.json"), prs.to_string()).unwrap();
        let gh = dir.path().join("gh");
        fs::write(&gh, "#!/bin/sh\ncat \"$(dirname \"$0\")/prs.json\"\n").unwrap();
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).unwrap();
        let script = survey.replace("{{repo_path}}", dir.path().to_str().unwrap());
        let path = format!(
            "{}:{}",
            dir.path().display(),
            std::env::var("PATH").unwrap()
        );
        let out: Value = serde_json::from_str(&run(&script, &[], &path, "")).unwrap();
        assert_eq!(out[bucket].as_array().unwrap().len(), 1, "{out}");
    }
}
