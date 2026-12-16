//! Finding 1: a run killed with SIGKILL leaves its runtime folder, with the
//! context folder of the dead attempt in it. `recipe resume` starts the run
//! again all the same.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::issue_3931_await_answer::fixture::Paused;
use crate::support::recipe_guide::{private_file, show, stdout};

fn run_id(dir: &Path) -> String {
    dir.file_name().unwrap().to_str().unwrap().to_string()
}

/// The runtime folder of `run_id`: `runs/<id>/runtime`, or `r/<12 hex>`
/// when that path would be too long. Whichever of the two exists.
fn runtime_dirs(work_root: &Path, run_id: &str) -> Vec<PathBuf> {
    let short: String = run_id
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(12)
        .collect();
    [
        work_root.join("runs").join(run_id).join("runtime"),
        work_root.join("r").join(short),
    ]
    .into_iter()
    .filter(|d| d.is_dir())
    .collect()
}

#[test]
fn a_run_killed_with_its_context_folder_left_behind_resumes_to_success() {
    killed_run_resumes(false);
}

/// The kill came between the write of `context.json.tmp` and its rename.
#[test]
fn a_run_killed_during_the_context_write_resumes_to_success() {
    killed_run_resumes(true);
}

fn killed_run_resumes(during_the_write: bool) {
    let p = Paused::new("answer", "{}");
    let answer = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": answer}).to_string(),
        // The runner reports `context_file_v1`, so the context reaches it
        // through `<runtime>/context/context.json`, as with the pinned runner.
        extra_env: vec![("RUNNER_CONTEXT_FILE".into(), "1".into())],
        ..p
    };
    let dir = p.run_and_die(&["-c", "task_description=survive"]);
    let id = run_id(&dir);
    let work_root = dir.parent().unwrap().parent().unwrap();
    let runtime = runtime_dirs(work_root, &id);
    assert_eq!(runtime.len(), 1, "one runtime folder: {runtime:?}");
    assert!(
        runtime[0].join("context").is_dir(),
        "the killed attempt left its context folder in {}",
        runtime[0].display()
    );
    if during_the_write {
        private_file(&runtime[0].join("context/context.json.tmp"), "{");
    }

    let o = p.resume(&id);
    assert!(o.status.success(), "{}", show(&o));
    let first: Value = serde_json::from_str(stdout(&o).lines().next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", show(&o)));
    assert_eq!(first["event"], "process-died", "{}", show(&o));
    assert_eq!(first["run_id"].as_str(), Some(id.as_str()));
    assert_eq!(p.attempts(), 2, "the step ran again: {}", show(&o));
    assert_eq!(p.run_dir(2), dir, "the resumed attempt keeps its run id");
    let context = p.f.record("context.2");
    assert!(context.contains("survive"), "{context}");
    assert!(context.contains("process-died"), "{context}");
    assert_eq!(p.agent_calls(), 1, "the resumed step ran");
    let run: Value = serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["run_id"].as_str(), Some(id.as_str()));
    assert_eq!(run["outcome"], "success", "{run}");
}
