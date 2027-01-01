//! Issue #4218: the step fields of the pinned recipe runner, through
//! `amplihack recipe run`: `agent_binary`, `stand_ins`, `return_to` and
//! `after`.
//!
//! Each test runs the real `amplihack` on the runner built at the revision in
//! `claude-plugin/recipe-runner.rev`. The agent CLIs are small `sh` scripts on
//! the run's `PATH`; no real Claude Code or Codex is started.

#![cfg(unix)]

use crate::issue_1741_fixture::{Fixture, describe, quote};
use crate::support::amplihack_bin::amplihack_bin;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::Command;

const LIMIT: &str = "You've hit your session limit · resets 8:30am (America/Los_Angeles)";

/// A run of one recipe with a fake Claude Code and a fake Codex beside the
/// fixture's own tools. Each records its launch in `launches`, and the usage
/// wait and overflow settings it was given in `handed`.
struct Run {
    f: Fixture,
    recipe: PathBuf,
}

impl Run {
    fn new() -> Self {
        let f = Fixture::new();
        let recipe = f.root.join("step-fields.yaml");
        let tools = f.root.join("fixture-tools");
        let launches = quote(&f.root.join("launches"));
        let handed = quote(&f.root.join("handed"));
        let claude = format!(
            r#"#!/bin/sh
case "$1" in --version) echo '2.1.400 (Claude Code)'; exit 0 ;; esac
case " $* " in *" -p "*) ;; *) exit 0 ;; esac
cat > /dev/null
echo claude >> {launches}
echo "claude wait=$AMPLIHACK_USAGE_LIMIT_WAIT overflow=$AMPLIHACK_OVERFLOW_HARNESSES" >> {handed}
if [ -f {limit} ]; then echo "{LIMIT}"; exit 1; fi
echo 'claude answer'
"#,
            limit = quote(&f.root.join("claude-at-limit")),
        );
        let codex = format!(
            r#"#!/bin/sh
case "$1" in
  --version) echo 'codex-cli 0.166.0'; exit 0 ;;
  plugin) case "$2" in list) echo '{{"installed":[]}}' ;; *) echo '{{"ok":true}}' ;; esac; exit 0 ;;
esac
case " $* " in *" exec "*) ;; *) exit 0 ;; esac
cat > /dev/null
echo codex >> {launches}
echo "codex wait=$AMPLIHACK_USAGE_LIMIT_WAIT overflow=$AMPLIHACK_OVERFLOW_HARNESSES" >> {handed}
prev=
for arg in "$@"; do
  [ "$prev" = --output-last-message ] && echo 'codex answer' > "$arg"
  prev=$arg
done
"#
        );
        crate::support::exec_stub::write_executable(&tools.join("claude"), claude, 0o700);
        crate::support::exec_stub::write_executable(&tools.join("codex"), codex, 0o700);
        // A Codex install is complete only with this helper beside it.
        let helper = tools.join("codex-code-mode-host");
        crate::support::exec_stub::write_executable(&helper, "#!/bin/sh\n", 0o700);
        Self { f, recipe }
    }

    /// `amplihack recipe run` on a recipe of `steps`, in a run on Claude Code.
    fn command(&self, steps: Value) -> Command {
        self.f.write_recipe(
            &self.recipe,
            &json!({"name": "step-fields", "version": "1.0.0", "context": {}, "steps": steps}),
        );
        let mut c = self.f.command(&self.recipe, &self.f.repo, "4218", &[]);
        let tools = self.f.root.join("fixture-tools");
        c.env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
            .env("CLAUDE_BINARY_PATH", tools.join("claude"))
            .env("CODEX_BINARY_PATH", tools.join("codex"));
        c
    }

    /// The record of the step `id`, from the runner's own JSON result.
    fn record(&self, c: &mut Command, id: &str) -> Value {
        let out = crate::support::wait::output_within("amplihack recipe run to exit", c);
        assert!(out.status.success(), "{}", describe(&out));
        let captured = fs::read_dir(self.f.root.join("runner-results"))
            .unwrap()
            .next()
            .expect("the runner's captured result")
            .unwrap();
        let result: Value = serde_json::from_slice(&fs::read(captured.path()).unwrap()).unwrap();
        result["step_results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|step| step["step_id"] == id)
            .unwrap_or_else(|| panic!("no record of step {id}: {result:#}"))
            .clone()
    }

    fn launches(&self) -> Vec<String> {
        self.lines("launches")
    }

    fn lines(&self, file: &str) -> Vec<String> {
        fs::read_to_string(self.f.root.join(file))
            .unwrap_or_default()
            .lines()
            .map(String::from)
            .collect()
    }
}

#[test]
fn a_step_that_names_another_program_runs_on_it() {
    let run = Run::new();
    let mut c = run.command(json!([
        {"id": "work", "type": "agent", "prompt": "do it", "agent_binary": "codex"}
    ]));
    let record = run.record(&mut c, "work");
    assert_eq!(record["agent_binary"], "codex", "{record:#}");
    assert_eq!(run.launches(), ["codex"]);
}

#[test]
fn a_stand_in_answers_for_a_program_at_its_usage_limit() {
    let run = Run::new();
    fs::write(run.f.root.join("claude-at-limit"), "").unwrap();
    let mut c = run.command(json!([
        {"id": "work", "type": "agent", "prompt": "do it",
         "stand_ins": [{"agent_binary": "codex"}]}
    ]));
    // The run itself has the wait on and an overflow list, so what each turn
    // is handed is the runner's doing.
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT", "1")
        .env("AMPLIHACK_OVERFLOW_HARNESSES", "codex");
    let record = run.record(&mut c, "work");
    assert_eq!(record["agent_binary"], "codex", "{record:#}");
    let turns: Vec<(Option<&str>, Option<&str>)> = record["turns"]
        .as_array()
        .expect("the turns of a step with stand-ins")
        .iter()
        .map(|turn| (turn["agent_binary"].as_str(), turn["reason"].as_str()))
        .collect();
    assert_eq!(
        turns,
        [(Some("claude"), None), (Some("codex"), Some("usage_limit"))],
        "{record:#}"
    );
    assert_eq!(run.launches(), ["claude", "codex"]);
    // The first turn does not wait; the last keeps the run's wait. Neither
    // may be moved by the launcher.
    assert_eq!(
        run.lines("handed"),
        ["claude wait=0 overflow=off", "codex wait=1 overflow=off"]
    );
}

/// amplihack keeps the recovery store for the runner it starts, so both must
/// know what a return writes there.
#[test]
fn a_return_to_runs_the_steps_between_again_under_recovery() {
    let f = Fixture::new();
    let mut check = f.step("implement");
    check["return_to"] = json!({"step": "design", "when": "recipe_pass < 2"});
    let mut recipe = f.document(
        "smart-orchestrator",
        vec![f.step("classify"), f.step("design"), check],
    );
    recipe["recursion"] = json!({"max_total_steps": 20});
    f.write_recipe(&f.recipe, &recipe);
    let attempt = f.run(&[]);
    assert!(
        attempt.output.status.success(),
        "{}",
        describe(&attempt.output)
    );
    assert!(attempt.result()["recovery"].is_object());
    assert_eq!(
        f.events(),
        ["classify", "design", "implement", "design", "implement"],
        "{}",
        describe(&attempt.output)
    );
}

#[test]
fn an_after_command_is_told_the_outcome_and_the_program() {
    let run = Run::new();
    let told = run.f.root.join("told");
    let after = format!(
        "printf '%s %s\\n' \"$AMPLIHACK_STEP_OUTCOME\" \"$AMPLIHACK_STEP_AGENT_BINARY\" > {}",
        quote(&told)
    );
    let mut c = run.command(json!([
        {"id": "work", "type": "agent", "prompt": "do it", "after": after}
    ]));
    run.record(&mut c, "work");
    assert_eq!(
        fs::read_to_string(&told).expect("what the after command wrote"),
        "succeeded claude\n"
    );
}
