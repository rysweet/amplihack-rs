use super::*;
use std::os::unix::fs::PermissionsExt;

fn private(dir: &Path) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).unwrap();
}

fn run_dir() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().canonicalize().unwrap().join("run-1");
    private(&dir);
    (tmp, dir)
}

fn found(run_dir: &Path, inputs: &[(&str, &str)], context: Value) -> Option<String> {
    let inputs = inputs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();
    known_pr(&FailedDrive {
        run_dir,
        inputs: &inputs,
        context: context.as_object().unwrap(),
        working_dir: Path::new("/"),
        state_dir: None,
        step: "",
        failure: "",
    })
    .as_ref()
    .map(url_of)
}

const URL: &str = "https://github.com/o/r/pull/7";

#[test]
fn a_run_that_names_no_pull_request_has_none() {
    let (_tmp, run) = run_dir();
    let context = json!({"build_result": "", "light_pr_url": "not a url", "build_preflight": "{}"});
    assert_eq!(found(&run, &[], context), None);
}

#[test]
fn the_operators_pull_request_comes_first() {
    let (_tmp, run) = run_dir();
    let context = json!({"light_pr_url": "https://github.com/o/r/pull/8"});
    assert_eq!(
        found(&run, &[("pr_url", URL)], context).as_deref(),
        Some(URL)
    );
}

#[test]
fn a_step_output_names_it_as_text_object_or_json_text() {
    let (_tmp, run) = run_dir();
    for value in [
        json!(format!("{URL}\n")),
        json!({"pr_url": URL}),
        json!(json!({"pr_url": URL}).to_string()),
        json!(json!(URL).to_string()),
    ] {
        let context = json!({"light_pr_url": value});
        assert_eq!(found(&run, &[], context).as_deref(), Some(URL));
    }
}

#[test]
fn a_build_in_the_run_folder_names_it() {
    let (_tmp, run) = run_dir();
    let build = run.join("build-goal/build.x");
    private(&run.join("build-goal"));
    private(&build);
    let record = build.join("pr.json");
    std::fs::write(&record, json!({"number": 7, "url": URL}).to_string()).unwrap();
    std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(found(&run, &[], json!({})).as_deref(), Some(URL));
}
