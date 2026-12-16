//! A static check over both drive recipes: no end
//! that leaves a pull request open goes anywhere but await-answer, the
//! merge-cleanup stage (close-run), a close or the merge-ready hand-off.

use serde_yaml::Value;

use crate::support::auto_drive_light::{read, recipe};

fn steps(r: &Value) -> Vec<Value> {
    r["steps"].as_sequence().cloned().unwrap_or_default()
}

fn ids(r: &Value) -> Vec<String> {
    steps(r)
        .iter()
        .map(|s| s["id"].as_str().unwrap_or_default().to_string())
        .collect()
}

fn step(r: &Value, id: &str) -> Value {
    steps(r)
        .into_iter()
        .find(|s| s["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("step {id} is missing"))
}

#[test]
fn light_eligibility_faults_pause_and_cross_repo_still_refuses() {
    let cmd = step(&recipe("auto-drive-light"), "light-eligibility")["command"]
        .as_str()
        .unwrap()
        .to_string();
    let (before, after) = cmd
        .split_once("fault() {")
        .expect("light-eligibility defines fault");
    assert!(after.contains("recipe await --kind question"));
    // The cross-repository refusal comes before fault exists, so it still
    // ends the step.
    assert!(before.contains("die \"light-cross-repo"));
    // Every exit after fault is defined is a fault, never a bare die.
    assert!(
        !after.contains(" die "),
        "a die after fault() ends the run with the PR open"
    );
}

#[test]
fn drive_recipes_reach_the_goal_loop_and_nothing_swallows_its_end() {
    for (name, loop_id) in [
        ("auto-drive-to-merge", "autodrive-loop"),
        ("auto-drive-light", "light-loop"),
    ] {
        let r = recipe(name);
        let s = step(&r, loop_id);
        assert_eq!(s["recipe"].as_str(), Some("autodrive-goal-loop"), "{name}");
        assert!(
            s.get("continue_on_error").is_none(),
            "{name}: the loop's end is final"
        );
        // No step after the loop may fail over its end: the report steps
        // read loop-end.json and nothing else.
        let all = ids(&r);
        let at = all.iter().position(|i| i == loop_id).unwrap();
        for later in &all[at + 1..] {
            let l = step(&r, later);
            assert_eq!(l["type"].as_str(), Some("bash"), "{name}/{later}");
            assert!(l.get("continue_on_error").is_none(), "{name}/{later}");
        }
    }
    let goal_loop = recipe("autodrive-goal-loop");
    let text = serde_yaml::to_string(&goal_loop).unwrap();
    assert!(text.contains("autodrive_goal_loop.sh"));
}
