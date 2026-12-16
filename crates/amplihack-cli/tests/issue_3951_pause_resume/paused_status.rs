//! Finding 3: a run that exits 86 reads as paused, not failed. The final
//! log pointer says `paused` with exit code 86, and the printed `Run ID:` is
//! the run folder id that `recipe waiting`, `recipe guide` and
//! `recipe resume` take.

use std::path::Path;

use serde_json::{Value, json};

use crate::issue_3931_await_answer::fixture::{PAUSED, Paused};
use crate::support::recipe_guide::{show, stderr, stdout};

const LOG_POINTER_PREFIX: &str = "amplihack.recipe.log_pointer ";

fn run_id(dir: &Path) -> String {
    dir.file_name().unwrap().to_str().unwrap().to_string()
}

/// The last `final` log pointer record on stderr.
fn final_pointer(o: &std::process::Output) -> Value {
    stderr(o)
        .lines()
        .filter_map(|l| l.strip_prefix(LOG_POINTER_PREFIX))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .rfind(|v| v["event"] == "final")
        .unwrap_or_else(|| panic!("no final log pointer: {}", show(o)))
}

/// `run_id` in the JSON and YAML results is the attempt's correlation id, and
/// `run_folder_id` is the id `recipe resume` takes.
#[test]
fn the_json_and_yaml_results_hold_both_ids() {
    for format in ["json", "yaml"] {
        let p = Paused::new("answer", "{}");
        let answer = p.f.root.join("answer.txt");
        let p = Paused {
            params: json!({"path": answer}).to_string(),
            ..p
        };
        let o = p.run(&["--format", format]);
        assert_eq!(o.status.code(), Some(PAUSED), "{}", show(&o));
        let result: Value =
            serde_yaml::from_str(&stdout(&o)).unwrap_or_else(|e| panic!("{e}: {}", show(&o)));
        let dir = p.run_dir(1);
        assert_eq!(result["run_folder_id"], run_id(&dir), "{result}");
        assert_eq!(result["run_id"], final_pointer(&o)["run_id"], "{result}");
        assert_ne!(result["run_id"], result["run_folder_id"], "{result}");
    }
}

#[test]
fn a_paused_run_reads_as_paused_and_prints_its_run_folder_id() {
    let p = Paused::new("answer", "{}");
    let answer = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": answer}).to_string(),
        ..p
    };
    let o = p.run(&["--format", "table"]);
    assert_eq!(o.status.code(), Some(PAUSED), "{}", show(&o));
    let dir = p.run_dir(1);
    let id = run_id(&dir);

    let pointer = final_pointer(&o);
    assert_eq!(pointer["status"], "paused", "{pointer}");
    assert_eq!(pointer["exit_code"], 86, "{pointer}");

    let run: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["outcome"], "paused", "{run}");

    let out = stdout(&o);
    let status = out
        .lines()
        .find(|l| l.starts_with("Status: "))
        .unwrap_or_else(|| panic!("no Status line: {}", show(&o)));
    assert_ne!(status, "Status: ✗ Failed", "{}", show(&o));
    let printed = out
        .lines()
        .find_map(|l| l.strip_prefix("Run ID: "))
        .unwrap_or_else(|| panic!("no Run ID line: {}", show(&o)));
    assert_eq!(printed, id, "the printed Run ID is the run folder id");

    let w =
        p.f.run_with_stdin(p.f.amplihack(&["recipe", "waiting", "--json"]), None);
    assert!(w.status.success(), "{}", show(&w));
    let items: Vec<Value> = serde_json::from_str(stdout(&w).trim()).unwrap();
    assert!(
        items.iter().any(|i| i["run_id"].as_str() == Some(printed)),
        "recipe waiting lists the printed id: {items:?}"
    );

    let g = p.f.guide_text(&[printed], "Carry on.");
    assert!(
        g.status.success(),
        "recipe guide takes the printed id: {}",
        show(&g)
    );

    let r = p.resume(printed);
    assert_eq!(r.status.code(), Some(PAUSED), "{}", show(&r));
    let first: Value = serde_json::from_str(stdout(&r).trim()).unwrap();
    assert_eq!(
        first["event"], "not-yet",
        "recipe resume takes the printed id"
    );
    assert_eq!(p.attempts(), 1, "nothing started");
}
