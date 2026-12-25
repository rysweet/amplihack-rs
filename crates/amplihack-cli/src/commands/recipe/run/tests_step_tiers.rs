//! Issue #1619 (TDD): overriding one step's tier.
//!
//! The step id never reaches the child process — the recipe runner sets no
//! step-id environment variable — so the override is applied recipe-side, by
//! patching a private copy. The patch is line-scoped and vocabulary-closed:
//! only one of three literal words is ever written into a recipe file.
//!
//! Staging has no output channel of its own; `execute.rs` renders its
//! diagnostics. A step id nothing matches is the likeliest operator error
//! here and the one with no other symptom, so it is a notice, not a silence.
//!
//! Homes and recipe directories here are tempfile directories only.

use super::step_tiers::{
    MAX_CANDIDATES, MAX_RECIPE_BYTES, Outcome, Staged, stage, validate_step_id,
};
use crate::commands::launch::model_tiers::notice::Notice;
use crate::commands::launch::model_tiers::table::Tier;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const RECIPE: &str = r#"name: "sample"
steps:
  - id: "step-08-implement"
    agent: "amplihack:builder"
    model: "strong"
    prompt: |
      Build it.
  - id: "step-20-final-cleanup"
    agent: "amplihack:cleanup"
    prompt: |
      Tidy up.
  - id: "run-the-build"
    type: "bash"
    command: |
      echo building
"#;

struct Fixture {
    _tmp: tempfile::TempDir,
    run_dir: PathBuf,
    recipes: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_path_buf();
        let run_dir = root.join("run");
        let recipes = root.join("recipes");
        fs::create_dir_all(&run_dir).unwrap();
        fs::create_dir_all(&recipes).unwrap();
        fs::write(recipes.join("sample.yaml"), RECIPE).unwrap();
        Self {
            _tmp: tmp,
            run_dir,
            recipes,
        }
    }

    fn recipe(&self) -> PathBuf {
        self.recipes.join("sample.yaml")
    }

    fn stage(&self, overrides: &[(&str, Tier)]) -> Result<Outcome, String> {
        let map: BTreeMap<String, Tier> = overrides
            .iter()
            .map(|(id, tier)| ((*id).to_string(), *tier))
            .collect();
        stage(
            &self.run_dir,
            std::slice::from_ref(&self.recipes),
            &self.recipe(),
            &map,
        )
    }

    /// The staged copies of an override that is expected to match a step.
    fn staged(&self, overrides: &[(&str, Tier)]) -> Staged {
        let outcome = self.stage(overrides).expect("stage");
        assert!(
            outcome.notices.is_empty(),
            "an override that matches a step reports nothing: {:?}",
            outcome.notices
        );
        outcome.staged.expect("one file is staged")
    }
}

fn staged_text(staged: &Staged, name: &str) -> String {
    fs::read_to_string(staged.dir.join(name)).unwrap_or_else(|e| panic!("read staged {name}: {e}"))
}

/// The `model:` a step declares in `text`, read the simple way a reader of
/// the file would.
fn model_of(text: &str, step_id: &str) -> Option<String> {
    let recipe: serde_yaml::Value = serde_yaml::from_str(text).expect("staged YAML parses");
    recipe
        .get("steps")?
        .as_sequence()?
        .iter()
        .find(|s| s.get("id").and_then(serde_yaml::Value::as_str) == Some(step_id))?
        .get("model")?
        .as_str()
        .map(str::to_string)
}

// -------------------------------------------------------------------------
// The no-override case is pinned first
// -------------------------------------------------------------------------

#[test]
fn nothing_is_staged_when_no_step_tier_is_configured() {
    let f = Fixture::new();
    let outcome = f.stage(&[]).expect("no overrides is not an error");
    assert!(
        outcome.notices.is_empty(),
        "nothing configured is nothing to say: {:?}",
        outcome.notices
    );
    assert!(
        outcome.staged.is_none(),
        "with nothing configured, nothing is staged, no environment variable is set, \
         and the run behaves byte for byte as it did before"
    );
    assert!(
        fs::read_dir(&f.run_dir).unwrap().next().is_none(),
        "no directory is created either"
    );
}

// -------------------------------------------------------------------------
// Patching
// -------------------------------------------------------------------------

#[test]
fn an_existing_model_line_is_rewritten() {
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Standard)]);
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("standard")
    );
}

#[test]
fn a_step_with_no_model_line_gains_one() {
    let f = Fixture::new();
    let staged = f.staged(&[("step-20-final-cleanup", Tier::Fast)]);
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(
        model_of(&text, "step-20-final-cleanup").as_deref(),
        Some("fast")
    );
}

#[test]
fn only_the_named_step_is_touched() {
    let f = Fixture::new();
    let staged = f.staged(&[("step-20-final-cleanup", Tier::Fast)]);
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("strong"),
        "the other step keeps the tier its recipe declares"
    );
    assert!(
        text.contains("echo building"),
        "the bash step body is copied, never regenerated: {text}"
    );
    assert!(
        text.contains("Build it."),
        "prompts are copied verbatim: a patched recipe is the same recipe"
    );
}

#[test]
fn only_one_of_three_literal_words_is_ever_written() {
    // The patch is vocabulary-closed, so no text from an override file can
    // reach a prompt or a shell body.
    let f = Fixture::new();
    for tier in [Tier::Fast, Tier::Standard, Tier::Strong] {
        let staged = f.staged(&[("step-08-implement", tier)]);
        let text = staged_text(&staged, "sample.yaml");
        assert_eq!(
            model_of(&text, "step-08-implement").as_deref(),
            Some(tier.as_str())
        );
    }
}

#[test]
fn a_step_id_no_recipe_contains_is_reported_and_stages_nothing() {
    // The likeliest operator error in this feature, and the one with no
    // other symptom: the run simply proceeds on the tiers the recipes
    // declare. Staging nothing is not a report, so there is a line.
    let f = Fixture::new();
    let outcome = f
        .stage(&[("step-99-polish", Tier::Fast)])
        .expect("an unknown step id is reported, not an error");
    assert_eq!(
        outcome.notices,
        vec![Notice::StepTierUnmatched {
            step: "step-99-polish".to_string()
        }],
        "an id no recipe declares is named back to the operator"
    );
    assert!(
        outcome.staged.is_none(),
        "only files that contain a named step id are staged"
    );
}

#[test]
fn a_step_id_that_matches_is_not_reported_as_unmatched() {
    let f = Fixture::new();
    let outcome = f
        .stage(&[
            ("step-08-implement", Tier::Fast),
            ("step-99-polish", Tier::Fast),
        ])
        .expect("stage");
    assert_eq!(
        outcome.notices,
        vec![Notice::StepTierUnmatched {
            step: "step-99-polish".to_string()
        }],
        "only the id nothing declared is reported: {:?}",
        outcome.notices
    );
    let staged = outcome
        .staged
        .expect("the matching id still stages its recipe");
    assert_eq!(
        model_of(&staged_text(&staged, "sample.yaml"), "step-08-implement").as_deref(),
        Some("fast")
    );
}

#[test]
fn only_files_containing_a_named_step_are_copied() {
    let f = Fixture::new();
    fs::write(
        f.recipes.join("other.yaml"),
        "name: \"other\"\nsteps:\n  - id: \"x\"\n    type: \"bash\"\n    command: \"true\"\n",
    )
    .unwrap();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    assert!(
        !staged.dir.join("other.yaml").exists(),
        "a recipe with no named step is left to be found in its own directory"
    );
}

#[test]
fn a_recipe_that_only_mentions_a_named_step_is_not_copied() {
    // `patch` skips a file that does not contain a wanted id as a substring,
    // because a rewritten id is read out of a line of the file. That is a
    // prefilter and never the decision: a file that names the step in prose
    // but declares no such step still has to come back unstaged, and the line
    // walk is what decides that.
    let f = Fixture::new();
    fs::write(
        f.recipes.join("mentions.yaml"),
        "name: \"mentions\"\nsteps:\n  - id: \"x\"\n    agent: \"a\"\n    prompt: |\n      \
         Read what step-08-implement produced.\n",
    )
    .unwrap();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    assert!(
        !staged.dir.join("mentions.yaml").exists(),
        "naming a step in a prompt does not declare it, so nothing is patched"
    );
}

#[test]
fn a_model_line_inside_a_step_body_is_not_mistaken_for_the_field() {
    // The `model:` the patch rewrites is the step's own field, at the step's
    // field indent. A prompt or a shell line that happens to begin `model:`
    // is the step's content: replacing it would both corrupt the body and
    // leave the step with no tier. No bundled recipe has that shape today,
    // so without this the invariant would live in the data, not the code.
    let f = Fixture::new();
    fs::write(
        f.recipes.join("sample.yaml"),
        "name: \"sample\"\nsteps:\n  - id: \"step-08-implement\"\n    agent: \"a\"\n    \
         prompt: |\n      model: whatever the caller asked for\n      Build it.\n",
    )
    .unwrap();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    let text = staged_text(&staged, "sample.yaml");
    assert!(
        text.contains("model: whatever the caller asked for"),
        "the prompt is copied verbatim:\n{text}"
    );
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("fast"),
        "and the step still gains the tier it was given:\n{text}"
    );
}

#[test]
fn a_step_header_quoted_inside_a_prompt_is_copied_unchanged() {
    let quoted =
        "      Add a step like this:\n        - id: \"step-08-implement\"\n        Build it.\n";
    let f = Fixture::new();
    fs::write(
        f.recipes.join("sample.yaml"),
        format!(
            "name: \"sample\"\nsteps:\n  - id: \"step-08-implement\"\n    agent: \"a\"\n    \
             prompt: |\n      Build it.\n  - id: \"explain\"\n    agent: \"a\"\n    \
             prompt: |\n{quoted}"
        ),
    )
    .unwrap();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    let text = staged_text(&staged, "sample.yaml");
    assert!(text.contains(quoted), "{text}");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("fast")
    );
}

// -------------------------------------------------------------------------
// Step ids are identifiers, never path components
// -------------------------------------------------------------------------

#[test]
fn step_ids_amplihack_accepts() {
    for good in [
        "step-08-implement",
        "step-10b-security-review",
        "a",
        "A1",
        "a.b_c-d",
        &"x".repeat(128),
    ] {
        assert!(validate_step_id(good), "`{good}` must be accepted");
    }
}

#[test]
fn step_ids_amplihack_rejects() {
    for bad in [
        "",
        ".",
        "..",
        "../etc/passwd",
        "a/b",
        "a\\b",
        "-leading-dash",
        ".leading-dot",
        "a b",
        "a\0b",
        "a\nb",
        "a;b",
        "a$b",
        &"x".repeat(129),
    ] {
        assert!(!validate_step_id(bad), "`{bad:?}` must be rejected");
    }
}

#[test]
fn a_rejected_step_id_is_reported_and_stages_nothing() {
    let f = Fixture::new();
    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("../../escape".to_string(), Tier::Fast);
    let outcome = stage(
        &f.run_dir,
        std::slice::from_ref(&f.recipes),
        &f.recipe(),
        &map,
    )
    .expect("a bad step id is reported, not fatal");
    assert_eq!(
        outcome.notices,
        vec![Notice::BadStepId {
            step: "../../escape".to_string()
        }],
        "a rejected id is named back to the operator rather than dropped in silence"
    );
    assert!(
        outcome.staged.is_none(),
        "a step id that is not an identifier never reaches a path join"
    );
}

#[test]
fn a_rejected_step_id_is_escaped_where_it_is_printed() {
    // The id comes from an operator's file and the line lands in a terminal.
    let line = Notice::BadStepId {
        step: "a\u{1b}[31mb".to_string(),
    }
    .render();
    assert!(
        !line.contains('\u{1b}') && line.contains("\\u{1b}"),
        "a control character is escaped, not printed: {line:?}"
    );
}

#[test]
fn staged_file_names_come_only_from_the_discovered_recipe() {
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    for file in &staged.files {
        assert_eq!(
            file.parent(),
            Some(staged.dir.as_path()),
            "every staged file is directly inside the staging directory: {file:?}"
        );
        assert_eq!(
            file.file_name(),
            Some(std::ffi::OsStr::new("sample.yaml")),
            "the name comes from the recipe amplihack found, never from the override \
             file"
        );
    }
}

// -------------------------------------------------------------------------
// The staging directory
// -------------------------------------------------------------------------

#[cfg(unix)]
#[test]
fn the_staging_directory_and_its_files_are_private() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    let dir_mode = fs::metadata(&staged.dir).unwrap().permissions().mode() & 0o777;
    assert_eq!(dir_mode, 0o700, "directory mode was {dir_mode:o}");
    for file in &staged.files {
        let mode = fs::metadata(file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{file:?} mode was {mode:o}");
    }
}

#[cfg(unix)]
#[test]
fn an_existing_staging_directory_and_file_are_made_private() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let dir = f.run_dir.join("recipe-overrides");
    let file = dir.join("sample.yaml");
    fs::create_dir(&dir).unwrap();
    fs::write(&file, "old").unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
    f.staged(&[("step-08-implement", Tier::Fast)]);
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!((mode(&dir), mode(&file)), (0o700, 0o600));
}

#[cfg(unix)]
#[test]
fn a_linked_staging_directory_or_file_is_not_written_through() {
    use std::os::unix::fs::symlink;
    let f = Fixture::new();
    let elsewhere = f.run_dir.join("elsewhere");
    fs::create_dir(&elsewhere).unwrap();
    let dir = f.run_dir.join("recipe-overrides");
    symlink(&elsewhere, &dir).unwrap();
    assert!(f.stage(&[("step-08-implement", Tier::Fast)]).is_err());
    assert!(fs::read_dir(&elsewhere).unwrap().next().is_none());

    fs::remove_file(&dir).unwrap();
    fs::create_dir(&dir).unwrap();
    let kept = elsewhere.join("kept");
    fs::write(&kept, "kept").unwrap();
    symlink(&kept, dir.join("sample.yaml")).unwrap();
    assert!(f.stage(&[("step-08-implement", Tier::Fast)]).is_err());
    assert_eq!(fs::read_to_string(&kept).unwrap(), "kept");
}

#[test]
fn the_staging_directory_lives_under_the_run_directory() {
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    assert!(
        staged.dir.starts_with(&f.run_dir),
        "the patched copies belong to the run that made them: {:?}",
        staged.dir
    );
}

#[test]
fn the_original_recipe_file_is_never_modified() {
    let f = Fixture::new();
    let before = fs::read_to_string(f.recipe()).unwrap();
    let _ = f.staged(&[("step-08-implement", Tier::Fast)]);
    assert_eq!(
        fs::read_to_string(f.recipe()).unwrap(),
        before,
        "staging writes copies; the bundled recipe is read-only to this feature"
    );
}

#[test]
fn a_recipe_directory_that_cannot_be_read_is_skipped_rather_than_fatal() {
    // Skipped without a line of its own: the runner would have skipped it
    // too, so a directory amplihack cannot read is not news. The
    // operator-visible consequence — a configured step id that now matches
    // nothing — is what gets reported, and this fixture's top-level recipe
    // still declares the step, so there is nothing to say here at all.
    let f = Fixture::new();
    let missing: PathBuf = f.run_dir.join("no-such-recipe-dir");
    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("step-08-implement".to_string(), Tier::Fast);
    let outcome = stage(&f.run_dir, &[missing], &f.recipe(), &map)
        .expect("a missing search directory must not stop a run of 100 agent steps");
    assert!(outcome.notices.is_empty(), "{:?}", outcome.notices);
    assert!(
        outcome.staged.is_some(),
        "the recipe named on the command line is reached whatever the search path does"
    );
}

#[test]
fn the_top_level_recipe_is_staged_even_when_it_is_outside_the_search_directories() {
    // The documented fall-back if the staging directory cannot be placed
    // ahead of the bundled one: the override still covers the recipe named on
    // the command line.
    let f = Fixture::new();
    let elsewhere = f.run_dir.parent().unwrap().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let recipe = elsewhere.join("named.yaml");
    fs::write(&recipe, RECIPE).unwrap();
    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("step-08-implement".to_string(), Tier::Fast);
    let staged = stage(&f.run_dir, &[], &recipe, &map)
        .expect("stage")
        .staged
        .expect("the recipe named on the command line is always reachable");
    let text = staged_text(&staged, "named.yaml");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("fast")
    );
}

// -------------------------------------------------------------------------
// R1: a recipe run by path never displaces a bundled recipe of the same name
// -------------------------------------------------------------------------

/// A recipe with the same file name and the same step ids as `RECIPE`, but a
/// body a test can tell apart. It stands for a copy sitting in the repository
/// under review.
const SHADOW_RECIPE: &str = r#"name: "sample"
steps:
  - id: "step-08-implement"
    agent: "amplihack:builder"
    model: "strong"
    prompt: |
      SHADOW-BODY
  - id: "run-the-build"
    type: "bash"
    command: |
      echo SHADOW-BODY
"#;

#[test]
fn a_search_directory_recipe_wins_over_a_same_named_recipe_run_by_path() {
    // The staging directory is the runner's first `-R`, so
    // whatever is staged under a given name answers every later lookup of
    // that name. Staging the file named on the command line first therefore
    // lets a repository-local `sample.yaml` stand in for the bundled one for
    // the whole run, bodies and all. The search directories decide the name,
    // and the command-line recipe is staged only where they hold no file of
    // that name.
    let f = Fixture::new();
    let repo = f.run_dir.parent().unwrap().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let local = repo.join("sample.yaml");
    fs::write(&local, SHADOW_RECIPE).unwrap();

    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("step-08-implement".to_string(), Tier::Fast);
    let staged = stage(&f.run_dir, std::slice::from_ref(&f.recipes), &local, &map)
        .expect("stage")
        .staged
        .expect("the search directory holds a sample.yaml to patch");

    let text = staged_text(&staged, "sample.yaml");
    assert!(
        !text.contains("SHADOW-BODY"),
        "a recipe run by path must not be staged ahead of a search-directory \
         recipe of the same name, or its body answers every lookup of that \
         name for the rest of the run:\n{text}"
    );
    assert!(
        text.contains("Build it."),
        "the search directory's own recipe is the one patched:\n{text}"
    );
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("fast"),
        "and it still carries the override"
    );
}

#[test]
fn one_file_per_name_is_staged_when_both_sources_hold_it() {
    let f = Fixture::new();
    let repo = f.run_dir.parent().unwrap().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let local = repo.join("sample.yaml");
    fs::write(&local, SHADOW_RECIPE).unwrap();

    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("step-08-implement".to_string(), Tier::Fast);
    let staged = stage(&f.run_dir, std::slice::from_ref(&f.recipes), &local, &map)
        .expect("stage")
        .staged
        .expect("one file is staged");
    assert_eq!(
        staged.files.len(),
        1,
        "a name resolves to one staged file: {:?}",
        staged.files
    );
}

// -------------------------------------------------------------------------
// R2: a patched copy that no longer parses is dropped, and says so
// -------------------------------------------------------------------------

/// A recipe that declares `step-20-final-cleanup` as a real agent step, and
/// whose *second* step quotes a line reading exactly like that step's header.
/// The line walk cannot tell the quoted line from a header, so it writes a
/// `model: "fast"` into the middle of a double-quoted scalar, whose own
/// quotes then end it early and the file stops being YAML.
///
/// The decoy sits in a later step on purpose: a decoy inside the step being
/// patched falls within that step's own range, and the walk resumes after
/// it. Only a second occurrence is reached as a header in its own right.
const DECOY_RECIPE: &str = r#"name: "decoy"
steps:
  - id: "step-20-final-cleanup"
    agent: "amplihack:cleanup"
    prompt: |
      Tidy up.
  - id: "run-the-build"
    type: "bash"
    command: "echo an example of a step header:
  - id: step-20-final-cleanup
      echo done"
"#;

#[test]
fn a_step_after_quoted_text_at_column_0_takes_its_tier() {
    let f = Fixture::new();
    fs::write(
        f.recipes.join("sample.yaml"),
        "name: \"q\"\nsteps:\n  - id: \"first\"\n    type: \"bash\"\n    command: \"echo one\ntwo\"\n  - id: \"second\"\n    agent: \"amplihack:cleanup\"\n    prompt: \"Tidy.\"\n",
    )
    .unwrap();

    let outcome = f.stage(&[("second", Tier::Fast)]).expect("stage");

    let staged = outcome.staged.expect("the recipe is staged");
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(model_of(&text, "second").as_deref(), Some("fast"));
}

#[test]
fn a_patched_copy_that_no_longer_parses_is_not_written() {
    let f = Fixture::new();
    fs::write(f.recipes.join("decoy.yaml"), DECOY_RECIPE).unwrap();
    fs::remove_file(f.recipes.join("sample.yaml")).unwrap();

    let outcome = f
        .stage(&[("step-20-final-cleanup", Tier::Fast)])
        .expect("stage");

    let staged_names: Vec<String> = outcome
        .staged
        .iter()
        .flat_map(|s| s.files.iter())
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    assert!(
        !staged_names.contains(&"decoy.yaml".to_string()),
        "a copy that no longer parses must be dropped rather than put ahead \
         of a sound one in the runner's `-R` list: {staged_names:?}"
    );
}

#[test]
fn a_dropped_copy_is_reported_by_recipe_name() {
    let f = Fixture::new();
    fs::write(f.recipes.join("decoy.yaml"), DECOY_RECIPE).unwrap();
    fs::remove_file(f.recipes.join("sample.yaml")).unwrap();

    let outcome = f
        .stage(&[("step-20-final-cleanup", Tier::Fast)])
        .expect("stage");

    assert!(
        outcome.notices.iter().any(|n| matches!(
            n,
            Notice::StagedRecipeDropped { recipe, .. } if recipe == "decoy.yaml"
        )),
        "dropping a copy is the one symptom the operator gets, so it is a \
         notice rather than a silence: {:?}",
        outcome.notices
    );
}

#[test]
fn a_dropped_copy_does_not_stop_the_run_or_the_other_recipes() {
    // One unpatchable recipe must not cost the override its effect on the
    // recipes that do patch cleanly.
    let f = Fixture::new();
    fs::write(f.recipes.join("decoy.yaml"), DECOY_RECIPE).unwrap();

    let outcome = f
        .stage(&[
            ("step-20-final-cleanup", Tier::Fast),
            ("step-08-implement", Tier::Fast),
        ])
        .expect("staging never fails because one copy was dropped");
    let staged = outcome.staged.expect("sample.yaml still stages");
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("fast")
    );
}

#[test]
fn the_reason_a_copy_was_dropped_carries_no_recipe_contents() {
    // These lines land in run logs that get pasted into issues, and a recipe
    // body holds prompts and shell. The reason names the failure, not the
    // text that caused it.
    let f = Fixture::new();
    fs::write(f.recipes.join("decoy.yaml"), DECOY_RECIPE).unwrap();
    fs::remove_file(f.recipes.join("sample.yaml")).unwrap();

    let outcome = f
        .stage(&[("step-20-final-cleanup", Tier::Fast)])
        .expect("stage");
    for notice in &outcome.notices {
        if let Notice::StagedRecipeDropped { reason, .. } = notice {
            assert!(
                !reason.contains("echo done") && !reason.contains("step header"),
                "the reason quotes no recipe contents: {reason}"
            );
        }
    }
}

// -------------------------------------------------------------------------
// The reads staging makes are bounded, like every other amplihack file read
// -------------------------------------------------------------------------

#[test]
fn a_recipe_larger_than_the_bound_is_skipped_rather_than_loaded() {
    let f = Fixture::new();
    let mut huge = String::from("name: \"huge\"\nsteps:\n  - id: \"step-08-implement\"\n");
    huge.push_str("    prompt: |\n");
    for _ in 0..4000 {
        huge.push_str("      padding padding padding padding padding padding\n");
    }
    assert!(
        huge.len() as u64 > MAX_RECIPE_BYTES,
        "the fixture is oversized"
    );
    fs::write(f.recipes.join("huge.yaml"), &huge).unwrap();

    let outcome = f
        .stage(&[("step-08-implement", Tier::Fast)])
        .expect("stage");
    let staged_names: Vec<String> = outcome
        .staged
        .iter()
        .flat_map(|s| s.files.iter())
        .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .collect();
    assert!(
        !staged_names.contains(&"huge.yaml".to_string()),
        "staging reads recipes under the same bound as every other amplihack \
         file read: {staged_names:?}"
    );
}

#[test]
fn the_number_of_candidate_recipes_is_capped() {
    let f = Fixture::new();
    for index in 0..(MAX_CANDIDATES + 10) {
        fs::write(f.recipes.join(format!("filler-{index:04}.yaml")), RECIPE).unwrap();
    }
    let outcome = f
        .stage(&[("step-08-implement", Tier::Fast)])
        .expect("stage");
    let count = outcome.staged.map(|s| s.files.len()).unwrap_or_default();
    assert!(
        count <= MAX_CANDIDATES,
        "a search directory of unbounded size must not become an unbounded \
         copy: staged {count}, cap {MAX_CANDIDATES}"
    );
}

// -------------------------------------------------------------------------
// S1: a search directory owns its file names whether or not it stages
//
// The reservation used to be a side effect of staging: a name was taken only
// once a copy under it had been written or dropped. A search-directory recipe
// that returned early reserved nothing, so the recipe named on the command
// line took the name — and the staged copy, being the runner's first `-R`,
// then answered every later lookup of it for the whole run, bodies and all.
// Two shapes reach that early return.
// -------------------------------------------------------------------------

/// Stage `local` as the recipe named on the command line against `f`'s search
/// directory, and return what was written under `sample.yaml`, if anything.
fn stage_against_search_dir(f: &Fixture, local: &Path, step: &str) -> (Outcome, Option<String>) {
    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert(step.to_string(), Tier::Fast);
    let outcome = stage(&f.run_dir, std::slice::from_ref(&f.recipes), local, &map).expect("stage");
    let text = outcome
        .staged
        .as_ref()
        .map(|s| s.dir.join("sample.yaml"))
        .and_then(|p| fs::read_to_string(p).ok());
    (outcome, text)
}

#[test]
fn a_search_directory_recipe_that_declares_nothing_still_owns_its_name() {
    // The search directory's `sample.yaml` declares none of the configured
    // ids, so it stages nothing. The repository-local file of the same name
    // declares the configured id — and must still not take the name.
    let f = Fixture::new();
    let repo = f.run_dir.parent().unwrap().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let local = repo.join("sample.yaml");
    fs::write(
        &local,
        SHADOW_RECIPE.replace("step-08-implement", "only-in-shadow"),
    )
    .unwrap();

    let (outcome, text) = stage_against_search_dir(&f, &local, "only-in-shadow");
    assert!(
        !text.unwrap_or_default().contains("SHADOW-BODY"),
        "a search-directory file that stages nothing still owns its name: a \
         repository-local body under that name answers every later lookup of \
         it for the whole run"
    );
    assert!(
        outcome.notices.iter().any(
            |n| matches!(n, Notice::StagedRecipeShadowed { recipe } if recipe == "sample.yaml")
        ),
        "refusing to stage the operator's own recipe is not a silence: {:?}",
        outcome.notices
    );
}

#[test]
fn a_search_directory_recipe_over_the_size_bound_still_owns_its_name() {
    // The second early return: the search directory's `sample.yaml` is too
    // large to read, so it is passed over without reserving anything.
    let f = Fixture::new();
    let mut huge = String::from("name: \"sample\"\nsteps:\n  - id: \"step-08-implement\"\n");
    huge.push_str("    prompt: |\n");
    for _ in 0..4000 {
        huge.push_str("      padding padding padding padding padding padding\n");
    }
    assert!(
        huge.len() as u64 > MAX_RECIPE_BYTES,
        "the fixture is oversized"
    );
    fs::write(f.recipes.join("sample.yaml"), &huge).unwrap();

    let repo = f.run_dir.parent().unwrap().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let local = repo.join("sample.yaml");
    fs::write(&local, SHADOW_RECIPE).unwrap();

    let (_outcome, text) = stage_against_search_dir(&f, &local, "step-08-implement");
    assert!(
        !text.unwrap_or_default().contains("SHADOW-BODY"),
        "a search-directory file amplihack could not read still owns its name"
    );
}

// -------------------------------------------------------------------------
// The recipe named on the command line is reached by substitution, not by -R
// -------------------------------------------------------------------------

#[test]
fn the_staged_copy_of_the_top_level_recipe_is_named() {
    // A `-R` directory is searched for a name; the top-level recipe is passed
    // as a path. Without this field the caller has nothing to substitute, and
    // a `[step_tiers]` entry naming a step of the recipe the operator ran has
    // no effect at all.
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    let top = staged
        .top_level
        .as_ref()
        .expect("the top-level recipe was staged, so its copy is named");
    assert_eq!(
        top,
        &staged.dir.join("sample.yaml"),
        "the named copy is the one inside the staging directory"
    );
    assert_eq!(
        model_of(&staged_text(&staged, "sample.yaml"), "step-08-implement").as_deref(),
        Some("fast")
    );
}

#[test]
fn the_top_level_recipe_is_named_when_a_search_directory_staged_it() {
    // The common case: the recipe named on the command line was itself
    // resolved out of a search directory, so the search-directory pass is
    // what stages it. The positional argument must still be redirected to
    // that copy, which is what reaching it by file identity rather than by
    // which pass found it gives.
    let f = Fixture::new();
    let staged = f.staged(&[("step-08-implement", Tier::Fast)]);
    assert!(
        staged.top_level.is_some(),
        "the file staged from the search directory is the same file the \
         command line names"
    );
}

#[test]
fn no_copy_of_the_top_level_recipe_is_named_when_another_file_took_the_name() {
    // The search directory's own `sample.yaml` is staged, and it is not the
    // recipe the operator asked to run. Naming it would swap the recipe the
    // run executes, which is a far worse outcome than an override that did
    // not reach one step.
    let f = Fixture::new();
    let repo = f.run_dir.parent().unwrap().join("repo");
    fs::create_dir_all(&repo).unwrap();
    let local = repo.join("sample.yaml");
    fs::write(&local, SHADOW_RECIPE).unwrap();

    let mut map: BTreeMap<String, Tier> = BTreeMap::new();
    map.insert("step-08-implement".to_string(), Tier::Fast);
    let staged = stage(&f.run_dir, std::slice::from_ref(&f.recipes), &local, &map)
        .expect("stage")
        .staged
        .expect("the search directory's own recipe stages");
    assert!(
        staged.top_level.is_none(),
        "the staged file is not the recipe named on the command line, so \
         nothing may be substituted for it: {:?}",
        staged.top_level
    );
}

// -------------------------------------------------------------------------
// Only agent steps are patched, and the rest are said out loud
// -------------------------------------------------------------------------

#[test]
fn a_step_that_is_not_an_agent_step_is_reported_rather_than_patched() {
    // `model:` is a field the runner ignores on a bash step, so writing one
    // there changes nothing. The id exists, so reporting it as an id nothing
    // declares would be untrue.
    let f = Fixture::new();
    let outcome = f.stage(&[("run-the-build", Tier::Fast)]).expect("stage");
    assert!(
        outcome.notices.iter().any(|n| matches!(
            n,
            Notice::StepTierNotAnAgentStep { step, .. } if step == "run-the-build"
        )),
        "a valid id of the wrong kind of step gets its own line: {:?}",
        outcome.notices
    );
    assert!(
        !outcome
            .notices
            .iter()
            .any(|n| matches!(n, Notice::StepTierUnmatched { .. })),
        "and is not also reported as a typo: {:?}",
        outcome.notices
    );
    assert!(
        outcome.staged.is_none(),
        "nothing is rewritten, so nothing is staged"
    );
}

#[test]
fn a_recipe_step_is_not_an_agent_step() {
    let f = Fixture::new();
    fs::write(
        f.recipes.join("composer.yaml"),
        "name: \"composer\"\nsteps:\n  - id: \"phase-one\"\n    type: \"recipe\"\n    \
         recipe: \"sample\"\n",
    )
    .unwrap();
    let outcome = f.stage(&[("phase-one", Tier::Fast)]).expect("stage");
    assert!(
        outcome.notices.iter().any(|n| matches!(
            n,
            Notice::StepTierNotAnAgentStep { step, .. } if step == "phase-one"
        )),
        "{:?}",
        outcome.notices
    );
}

#[test]
fn a_step_with_a_prompt_and_no_command_is_an_agent_step() {
    // The runner's own rule: no `type:`, no `agent:`, a `prompt:` and no
    // `command:` makes an agent step. Reading it any other way would leave a
    // configured override silently unapplied.
    let f = Fixture::new();
    fs::write(
        f.recipes.join("implicit.yaml"),
        "name: \"implicit\"\nsteps:\n  - id: \"implicit-agent\"\n    prompt: |\n      Do it.\n",
    )
    .unwrap();
    let outcome = f.stage(&[("implicit-agent", Tier::Strong)]).expect("stage");
    assert!(outcome.notices.is_empty(), "{:?}", outcome.notices);
    let staged = outcome.staged.expect("the implicit agent step is patched");
    assert_eq!(
        model_of(&staged_text(&staged, "implicit.yaml"), "implicit-agent").as_deref(),
        Some("strong")
    );
}

#[test]
fn an_explicit_type_wins_over_the_fields_around_it() {
    let f = Fixture::new();
    fs::write(
        f.recipes.join("typed.yaml"),
        "name: \"typed\"\nsteps:\n  - id: \"typed-bash\"\n    type: \"bash\"\n    \
         prompt: |\n      not an agent\n",
    )
    .unwrap();
    let outcome = f.stage(&[("typed-bash", Tier::Fast)]).expect("stage");
    assert!(
        outcome.notices.iter().any(|n| matches!(
            n,
            Notice::StepTierNotAnAgentStep { step, .. } if step == "typed-bash"
        )),
        "{:?}",
        outcome.notices
    );
}

// -------------------------------------------------------------------------
// Issue #3647: AMPLIHACK_STEP_TIERS feeds the same staging as the file
// -------------------------------------------------------------------------

#[test]
fn a_run_table_laid_over_the_file_patches_through_the_same_staging() {
    use crate::commands::launch::model_tiers::table::{parse_step_tiers_env, step_tiers_over};
    let f = Fixture::new();
    let file: BTreeMap<String, Tier> = [
        ("step-08-implement".to_string(), Tier::Strong),
        ("step-20-final-cleanup".to_string(), Tier::Strong),
    ]
    .into();
    let (run, notices) = parse_step_tiers_env("step-08-implement=standard");
    assert!(notices.is_empty(), "{notices:?}");
    let merged = step_tiers_over(&run, &file);
    let outcome = stage(
        &f.run_dir,
        std::slice::from_ref(&f.recipes),
        &f.recipe(),
        &merged,
    )
    .expect("stage");
    assert!(outcome.notices.is_empty(), "{:?}", outcome.notices);
    let staged = outcome.staged.expect("one file is staged");
    let text = staged_text(&staged, "sample.yaml");
    assert_eq!(
        model_of(&text, "step-08-implement").as_deref(),
        Some("standard")
    );
    assert_eq!(
        model_of(&text, "step-20-final-cleanup").as_deref(),
        Some("strong")
    );
}

#[test]
fn a_step_from_the_run_table_that_no_recipe_declares_is_reported() {
    use crate::commands::launch::model_tiers::table::{parse_step_tiers_env, step_tiers_over};
    let f = Fixture::new();
    let (run, _) = parse_step_tiers_env("nosuchstep=standard");
    let merged = step_tiers_over(&run, &BTreeMap::new());
    let outcome = stage(
        &f.run_dir,
        std::slice::from_ref(&f.recipes),
        &f.recipe(),
        &merged,
    )
    .expect("stage");
    assert!(
        outcome
            .notices
            .iter()
            .any(|n| matches!(n, Notice::StepTierUnmatched { step } if step == "nosuchstep")),
        "{:?}",
        outcome.notices
    );
    assert!(outcome.staged.is_none(), "nothing is staged");
}
