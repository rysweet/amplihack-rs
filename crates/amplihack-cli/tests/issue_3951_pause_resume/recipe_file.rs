//! Finding 4: a run started from a recipe file outside the search path
//! resumes from that file. When the file is gone, `recipe resume` names it,
//! exits 1 and starts nothing.
//!
//! The real runner runs the recipe, whose first step is the real
//! `await-answer` recipe waiting for a file the test writes.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::{Value, json};

use crate::issue_3129_goal_loop::support::{Harness, describe};
use crate::issue_3931_await_answer::fixture::PAUSED;

/// Its `name:` is not its file name, so no search by name finds it.
const RECIPE: &str = r#"name: "issue-3951-outside"
version: "1.0.0"
context:
  params: "{}"
  done_file: ""
  await_result: ""
steps:
  - id: "wait"
    type: "recipe"
    recipe: "await-answer"
    context:
      event_kind: "answer"
      event_params: "{{params}}"
      resume_step: "wait"
    output: "waited"
  - id: "done"
    type: "bash"
    command: |
      printf 'FLAVOUR\n' >> "$RECIPE_VAR_done_file"
"#;

struct Outside {
    h: Harness,
    recipe: PathBuf,
    answer: PathBuf,
    done: PathBuf,
}

impl Outside {
    /// Writes the recipe at `<base>/<relative>`.
    fn new(relative: &str) -> Self {
        let h = Harness::new();
        let recipe = h.base.join(relative);
        fs::create_dir_all(recipe.parent().unwrap()).unwrap();
        fs::write(&recipe, RECIPE.replace("FLAVOUR", "from the file")).unwrap();
        Self {
            recipe,
            answer: h.base.join("answer.txt"),
            done: h.base.join("done.log"),
            h,
        }
    }

    /// `recipe run <target>` until it pauses. Returns the run folder.
    fn run_to_pause(&self, target: &str) -> PathBuf {
        let params = format!("params={}", json!({"path": self.answer}));
        let done = format!("done_file={}", self.done.display());
        let o = self
            .h
            .command(&[
                "recipe",
                "run",
                target,
                "-c",
                &params,
                "-c",
                &done,
                "--format",
                "json",
                "-w",
                self.h.repo.to_str().unwrap(),
                "--no-detach",
            ])
            .output()
            .expect("amplihack recipe run");
        assert_eq!(o.status.code(), Some(PAUSED), "{}", describe(&o));
        let dirs: Vec<PathBuf> = fs::read_dir(self.h.work.join("runs"))
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("run.json").is_file())
            .collect();
        assert_eq!(dirs.len(), 1, "one run folder: {dirs:?}");
        dirs.into_iter().next().unwrap()
    }

    fn resume(&self, dir: &Path) -> Output {
        let id = dir.file_name().unwrap().to_str().unwrap();
        self.h
            .command(&["recipe", "resume", id, "--json"])
            .env(
                "RECIPE_RUNNER_RS_PATH",
                crate::issue_2539_step_recovery_fixture::real_runner(),
            )
            .output()
            .expect("amplihack recipe resume")
    }

    fn done(&self) -> Option<String> {
        fs::read_to_string(&self.done).ok()
    }

    /// A recipe in the search path that has the same `name:` and would say
    /// so if it ran.
    fn plant_namesake(&self) {
        fs::write(
            self.h
                .bundle_root
                .join("amplifier-bundle/recipes/issue-3951-outside.yaml"),
            RECIPE.replace("FLAVOUR", "from the namesake"),
        )
        .unwrap();
    }
}

fn run_json(dir: &Path) -> Value {
    serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap()
}

fn finishes_from_the_file(t: &Outside, dir: &Path) {
    fs::write(&t.answer, "yes").unwrap();
    let o = t.resume(dir);
    assert!(o.status.success(), "{}", describe(&o));
    assert_eq!(t.done().as_deref(), Some("from the file\n"));
    assert_eq!(run_json(dir)["outcome"], "success");
}

#[test]
fn a_run_started_from_a_file_outside_the_search_path_resumes_from_it() {
    let t = Outside::new("elsewhere/my-file.yaml");
    let dir = t.run_to_pause(t.recipe.to_str().unwrap());
    finishes_from_the_file(&t, &dir);
}

/// A recipe in the search path with the same name is another recipe.
#[test]
fn a_namesake_in_the_search_path_is_not_run_instead() {
    let t = Outside::new("elsewhere/my-file.yaml");
    t.plant_namesake();
    let dir = t.run_to_pause(t.recipe.to_str().unwrap());
    finishes_from_the_file(&t, &dir);
}

/// A run started by file name, where `name:` differs, resumes too.
#[test]
fn a_run_started_by_a_name_that_is_not_the_recipes_own_resumes() {
    let t = Outside::new("repo/.claude/recipes/my-file.yaml");
    assert!(t.recipe.starts_with(&t.h.repo), "{}", t.h.repo.display());
    let dir = t.run_to_pause("my-file");
    finishes_from_the_file(&t, &dir);
}

#[test]
fn a_resume_whose_recipe_file_is_gone_names_it_and_starts_nothing() {
    let t = Outside::new("elsewhere/my-file.yaml");
    t.plant_namesake();
    let dir = t.run_to_pause(t.recipe.to_str().unwrap());
    let before = run_json(&dir);
    let record = fs::read(dir.join("await.json")).unwrap();
    fs::write(&t.answer, "yes").unwrap();
    fs::remove_file(&t.recipe).unwrap();

    let o = t.resume(&dir);
    assert_eq!(o.status.code(), Some(1), "{}", describe(&o));
    assert!(
        String::from_utf8_lossy(&o.stderr).contains(t.recipe.to_str().unwrap()),
        "the missing file is named: {}",
        describe(&o)
    );
    assert_eq!(t.done(), None, "no step ran");
    assert_eq!(run_json(&dir), before, "no attempt was added");
    assert_eq!(before["outcome"], "paused");
    assert_eq!(
        fs::read(dir.join("await.json")).unwrap(),
        record,
        "the run stays paused"
    );
    assert!(!dir.join("answered.json").exists(), "no answer was used");

    // With the file back, the same run goes on.
    fs::write(&t.recipe, RECIPE.replace("FLAVOUR", "from the file")).unwrap();
    finishes_from_the_file(&t, &dir);
}
