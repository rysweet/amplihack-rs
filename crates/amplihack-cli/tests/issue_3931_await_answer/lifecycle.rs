//! What a pause costs, and what may resume it.
//!
//! The cost is shown by isolation and events, never by a clock: the run's
//! process has exited, its process record is gone, no process names its run
//! folder, and the fake agent's invocation log does not grow across a
//! resume that finds no event. A run whose process was killed mid-step,
//! with no pause record, resumes in a new process under the same run id.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::fixture::{PAUSED, Paused};
use crate::support::recipe_guide::{private_file, show, stdout};

fn answer_fixture() -> (Paused, PathBuf) {
    let p = Paused::new("answer", "{}");
    let path = p.f.root.join("answer.txt");
    let p = Paused {
        params: json!({"path": path}).to_string(),
        ..p
    };
    (p, path)
}

fn run_id(dir: &Path) -> String {
    dir.file_name().unwrap().to_str().unwrap().to_string()
}

/// Every process whose command line or working folder names `dir`.
fn processes_naming(dir: &Path) -> Vec<String> {
    let needle = dir.as_os_str().as_encoded_bytes().to_vec();
    let mut found = Vec::new();
    for entry in fs::read_dir("/proc").unwrap().flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .filter(|n| n.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let cmdline = fs::read(entry.path().join("cmdline")).unwrap_or_default();
        let environ = fs::read(entry.path().join("environ")).unwrap_or_default();
        let hit = |hay: &[u8]| hay.windows(needle.len()).any(|w| w == needle.as_slice());
        if hit(&cmdline) || hit(&environ) {
            found.push(format!("{pid}: {}", String::from_utf8_lossy(&cmdline)));
        }
    }
    found
}

fn edit_run_json(dir: &Path, edit: impl FnOnce(&mut Value)) {
    let path = dir.join("run.json");
    let mut run: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    edit(&mut run);
    private_file(&path, run.to_string());
}

/// Field 22 of `/proc/<pid>/stat`: the process start time in ticks.
fn start_ticks(pid: u32) -> u64 {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let rest = &stat[stat.rfind(')').unwrap() + 2..];
    rest.split_whitespace().nth(19).unwrap().parse().unwrap()
}

#[test]
fn a_paused_run_leaves_no_process_and_no_process_record() {
    let (p, _) = answer_fixture();
    let dir = p.run_to_pause(&[]);
    // `recipe run` returned, so its process and the runner have exited.
    let procs = dir.join("procs");
    let records: Vec<_> = fs::read_dir(&procs)
        .map(|d| d.flatten().map(|e| e.file_name()).collect())
        .unwrap_or_default();
    assert!(records.is_empty(), "process records left: {records:?}");
    assert_eq!(processes_naming(&dir), Vec::<String>::new());
    let run: Value = serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["outcome"], "paused");
    assert!(run["ended_at"].is_string());
    // Two resumes that find no event start nothing: the agent log stays
    // empty and the runner is not started again.
    p.resume_not_yet(&dir);
    p.resume_not_yet(&dir);
    assert_eq!(p.agent_calls(), 0);
    assert_eq!(p.attempts(), 1);
}

#[test]
fn a_run_killed_mid_step_with_no_pause_record_resumes_with_its_run_id() {
    let (p, _) = answer_fixture();
    let dir = p.run_and_die(&["-c", "task_description=survive"]);
    let run: Value = serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap();
    assert!(
        run["ended_at"].is_null(),
        "the killed run recorded no end: {run}"
    );
    assert!(dir.join("resume-context.json").is_file());
    let o = p.resume(&run_id(&dir));
    assert!(o.status.success(), "{}", show(&o));
    let first: Value = serde_json::from_str(stdout(&o).lines().next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", show(&o)));
    assert_eq!(first["event"], "process-died", "{}", show(&o));
    assert_eq!(first["run_id"].as_str(), Some(run_id(&dir).as_str()));
    assert_eq!(p.attempts(), 2, "{}", show(&o));
    assert_eq!(p.run_dir(2), dir, "the resumed attempt keeps its run id");
    let context = p.f.record("context.2");
    assert!(context.contains("survive"), "{context}");
    assert!(context.contains("process-died"), "{context}");
    let run: Value = serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["run_id"].as_str(), Some(run_id(&dir).as_str()));
    assert_eq!(run["outcome"], "success");
    // The run has ended now: a second resume finds nothing to resume.
    let again = p.resume(&run_id(&dir));
    assert_eq!(again.status.code(), Some(1), "{}", show(&again));
    assert_eq!(p.attempts(), 2);
}

#[test]
fn a_paused_run_whose_run_json_looks_unfinished_still_resumes_from_its_record() {
    let (p, path) = answer_fixture();
    let dir = p.run_to_pause(&["-c", "task_description=survive"]);
    // The process died before it could record its end: run.json is
    // unfinished and names a pid that no longer exists.
    let mut gone = std::process::Command::new("true").spawn().unwrap();
    let dead = gone.id();
    gone.wait().unwrap();
    edit_run_json(&dir, |run| {
        run["ended_at"] = Value::Null;
        run["outcome"] = json!("");
        run["pid"] = json!(dead);
        run["pid_start_ticks"] = json!(1);
    });
    private_file(&path, "carry on");
    p.resume_to_end(&dir);
    assert!(p.f.record("context.2").contains("survive"));
    let run: Value = serde_json::from_slice(&fs::read(dir.join("run.json")).unwrap()).unwrap();
    assert_eq!(run["run_id"].as_str(), Some(run_id(&dir).as_str()));
    assert_eq!(run["outcome"], "success");
}

#[test]
fn resume_is_refused_while_an_attempt_of_the_run_is_alive() {
    let (p, path) = answer_fixture();
    let dir = p.run_to_pause(&[]);
    // This test process stands in for a live attempt of the run.
    let me = std::process::id();
    edit_run_json(&dir, |run| {
        run["ended_at"] = Value::Null;
        run["pid"] = json!(me);
        run["pid_start_ticks"] = json!(start_ticks(me));
    });
    private_file(&path, "go");
    let before = p.record_bytes(&dir).unwrap();
    let o = p.resume(&run_id(&dir));
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(p.record_bytes(&dir).unwrap(), before);
    assert_eq!(p.attempts(), 1);
    assert_eq!(p.agent_calls(), 0);
}

#[test]
fn recipe_waiting_lists_a_paused_run_that_has_no_process() {
    let (p, _) = answer_fixture();
    let dir = p.run_to_pause(&[]);
    let o =
        p.f.run_with_stdin(p.f.amplihack(&["recipe", "waiting", "--json"]), None);
    assert!(o.status.success(), "{}", show(&o));
    let items: Vec<Value> = serde_json::from_str(stdout(&o).trim()).unwrap();
    let ours: Vec<&Value> = items
        .iter()
        .filter(|i| i["run_id"].as_str() == Some(run_id(&dir).as_str()))
        .collect();
    assert_eq!(ours.len(), 1, "{items:?}");
    assert_eq!(ours[0]["kind"], "paused");
    assert_eq!(ours[0]["class"], "answer");
    assert_eq!(ours[0]["step"], "after-pause");
    assert_eq!(ours[0]["owner"], "the operator");
}

/// Each bad record is refused with exit 1, and nothing starts.
fn refused(p: &Paused, target: &str) {
    let o = p.resume(target);
    assert_eq!(o.status.code(), Some(1), "{target}: {}", show(&o));
    assert_eq!(p.attempts(), 1);
    assert_eq!(p.agent_calls(), 0);
}

#[test]
fn resume_refuses_bad_records_and_run_ids() {
    let (p, path) = answer_fixture();
    let dir = p.run_to_pause(&[]);
    private_file(&path, "go");
    let record = dir.join("await.json");
    let good = fs::read(&record).unwrap();

    for bad in ["../etc", "a b", ""] {
        refused(&p, bad);
    }
    refused(&p, "relative/await.json");

    // Readable by others.
    fs::set_permissions(&record, fs::Permissions::from_mode(0o644)).unwrap();
    refused(&p, &run_id(&dir));
    fs::set_permissions(&record, fs::Permissions::from_mode(0o600)).unwrap();

    // Oversized.
    private_file(&record, vec![b' '; 1024 * 1024]);
    refused(&p, &run_id(&dir));

    // A symlink to a good copy.
    let copy = p.f.root.join("copy.json");
    private_file(&copy, &good);
    fs::remove_file(&record).unwrap();
    symlink(&copy, &record).unwrap();
    refused(&p, &run_id(&dir));
    refused(&p, record.to_str().unwrap());
    fs::remove_file(&record).unwrap();

    // A record that names another run.
    let mut other: Value = serde_json::from_slice(&good).unwrap();
    other["run_id"] = json!("someone-else");
    private_file(&record, other.to_string());
    refused(&p, &run_id(&dir));

    // The good record still resumes.
    private_file(&record, &good);
    p.resume_to_end(&dir);
}

#[test]
fn a_pause_needs_a_run_folder() {
    let (p, _) = answer_fixture();
    let mut c = p.f.amplihack(&["recipe", "await", "--kind", "question"]);
    c.env_remove("AMPLIHACK_RUN_DIR");
    let o = p.f.run_with_stdin(c, None);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_ne!(o.status.code(), Some(PAUSED));
}
