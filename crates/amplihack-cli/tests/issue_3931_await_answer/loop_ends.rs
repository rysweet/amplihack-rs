//! Goal-loop ends that write no pause record (a signal stop, an orphaned
//! loop) and a `wait-owner` pause that keeps its turn record. The drive tests
//! run the real drive recipe with the goal-loop harness; the helper tests
//! source `autodrive_goal_pause.sh` with a stand-in `amplihack`.

#![cfg(target_os = "linux")]

use crate::issue_3129_goal_loop::support::{Harness, describe};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

/// Every run folder whose run.json names `recipe`.
fn run_dirs(h: &Harness, recipe: &str) -> Vec<PathBuf> {
    fs::read_dir(h.work.join("runs"))
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join("run.json").is_file() && read_json(&p.join("run.json"))["recipe"] == recipe
        })
        .collect()
}

#[test]
fn a_wait_owner_pause_keeps_the_turn_record() {
    let h = Harness::new();
    h.policy(
        r#"
echo '{"action":"wait-owner","args":{"owner":"the operator","question":"May the run merge?"},"why":"The owner decides."}'
"#,
    );
    let out = h.drive("auto-drive-to-merge", &["no_merge=true"]);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    assert_eq!(h.result("001")["outcome"], "paused");
    let path = h.state.join("turns/001/record.md");
    let record = fs::metadata(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    assert!(record.len() > 0, "the paused turn's record is empty");
    let run = run_dirs(&h, "auto-drive-to-merge");
    assert_eq!(run.len(), 1, "{run:?}");
    assert!(run[0].join("await.json").is_file(), "the run paused");
}

/// The stub agent sends SIGTERM to the goal loop above it (found through
/// its parent processes) and then ends its turn, so the loop takes its
/// signal trap when the turn returns.
const STOP_THE_LOOP: &str = r#"
pid=$$
while [ "$pid" -gt 1 ]; do
  case "$(tr '\0' ' ' < "/proc/$pid/cmdline")" in
    *autodrive_goal_loop.sh*) kill -TERM "$pid"; break ;;
  esac
  pid="$(sed 's/.*) //' "/proc/$pid/stat" | cut -d' ' -f2)"
done
echo '{"action":"continue","args":{},"why":"Keep going."}'
"#;

#[test]
fn a_drive_stopped_by_a_signal_leaves_no_pause_record_and_is_not_listed_as_waiting() {
    let h = Harness::new();
    h.policy(STOP_THE_LOOP);
    let out = h.drive("auto-drive-to-merge", &["no_merge=true"]);
    assert!(!out.status.success(), "{}", describe(&out));
    assert_ne!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    let end = h.loop_end();
    assert_eq!(end["end"], "stopped", "{end}");
    assert!(end.get("paused").is_none(), "{end}");

    let runs = run_dirs(&h, "auto-drive-to-merge");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let run = &runs[0];
    assert!(
        !run.join("await.json").exists(),
        "a stopped run has no pause record"
    );
    let id = run.file_name().unwrap().to_str().unwrap().to_string();
    let o = h
        .command(&["recipe", "waiting", "--json"])
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", describe(&o));
    let items: Vec<Value> = serde_json::from_slice(&o.stdout).unwrap();
    assert!(
        items
            .iter()
            .all(|i| i["run_id"].as_str() != Some(id.as_str())),
        "{items:?}"
    );
}

/// `goal_pause_end <rc>` for a loop end `<end>`, with a stand-in `recipe
/// await` that would pause. Returns the printed exit and whether the
/// stand-in ran.
fn helper_end(end: &str, rc: &str) -> (String, bool) {
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("runs").join("run-1");
    let state = root.path().join("state");
    for d in [&run, &state] {
        fs::create_dir_all(d).unwrap();
        fs::set_permissions(d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(run.join("run.json"), r#"{"recipe":"auto-drive-to-merge"}"#).unwrap();
    fs::write(run.join("resume-context.json"), "{}").unwrap();
    fs::write(
        state.join("loop-end.json"),
        format!(r#"{{"end":"{end}","detail":"the loop ended"}}"#),
    )
    .unwrap();
    let marker = root.path().join("await-ran");
    let bin = root.path().join("amplihack");
    fs::write(
        &bin,
        format!(
            "#!/usr/bin/env bash\ntouch '{}'\necho '{{\"event\":\"paused\"}}'\nexit 86\n",
            marker.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/autodrive_goal_pause.sh");
    let out = Command::new("bash")
        .arg("-c")
        .arg(r#". "$1"; goal_pause_end "$3" "$2" "" "" false"#)
        .arg("bash")
        .arg(helper)
        .arg(&state)
        .arg(rc)
        .env("GOAL_TOOL", "/bundle/tools/autodrive_pr_goal.sh")
        .env("AMPLIHACK_RUN_DIR", &run)
        .env("AMPLIHACK_BIN", &bin)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", describe(&out));
    let after = read_json(&state.join("loop-end.json"));
    assert!(after.get("paused").is_none(), "{after}");
    (
        String::from_utf8_lossy(&out.stdout).trim().to_string(),
        marker.exists(),
    )
}

#[test]
fn an_orphaned_loop_writes_no_pause_record_and_keeps_its_exit() {
    assert_eq!(helper_end("orphaned", "75"), ("75".to_string(), false));
}

#[test]
fn a_signal_stop_writes_no_pause_record_and_keeps_its_exit() {
    assert_eq!(helper_end("stopped", "143"), ("143".to_string(), false));
}

/// The first final reading of a new loop process has no turn folder. A
/// merged end then closes the run with the pull request of the state
/// folder's last reading that names one, so close-run can verify it and
/// remove the merged head branch.
#[test]
fn a_merged_end_with_no_turn_closes_with_the_last_reading_pull_request() {
    let root = tempfile::tempdir().unwrap();
    let run = root.path().join("runs").join("run-1");
    let state = root.path().join("state");
    for d in [&run, &state] {
        fs::create_dir_all(d).unwrap();
        fs::set_permissions(d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(run.join("run.json"), r#"{"recipe":"auto-drive-to-merge"}"#).unwrap();
    fs::write(state.join("loop-end.json"), r#"{"end":"merged"}"#).unwrap();
    for (turn, reading) in [
        (
            "001",
            r#"{"goal":{"pr":{"url":"https://github.com/o/r/pull/6"}}}"#,
        ),
        (
            "002",
            r#"{"goal":{"pr":{"url":"https://github.com/o/r/pull/7"}}}"#,
        ),
        ("003", r#"{"goal":{"pr":{"error":"unread"}}}"#),
    ] {
        let td = state.join("turns").join(turn);
        fs::create_dir_all(&td).unwrap();
        fs::write(td.join("reading.json"), reading).unwrap();
    }
    let args = root.path().join("close-args");
    let bin = root.path().join("amplihack");
    fs::write(
        &bin,
        format!(
            "#!/usr/bin/env bash\nprintf '%s\\n' \"$@\" > '{}'\necho '{{\"entry\":{{\"removed\":[],\"skipped\":[]}}}}'\n",
            args.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
    let helper = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/autodrive_goal_pause.sh");
    let out = Command::new("bash")
        .arg("-c")
        .arg(r#". "$1"; goal_pause_end 0 "$2" "" "" true"#)
        .arg("bash")
        .arg(helper)
        .arg(&state)
        .env("GOAL_TOOL", "/bundle/tools/autodrive_pr_goal.sh")
        .env("AMPLIHACK_RUN_DIR", &run)
        .env("AMPLIHACK_BIN", &bin)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0");
    let args: Vec<String> = fs::read_to_string(&args)
        .expect("close-run ran")
        .lines()
        .map(str::to_string)
        .collect();
    let pr = args.iter().position(|a| a == "--pr").expect("--pr given");
    assert_eq!(args[pr + 1], "https://github.com/o/r/pull/7", "{args:?}");
    assert_eq!(
        read_json(&state.join("loop-end.json"))["closed"]["outcome"],
        "merged"
    );
}

/// The agent's `stop` action is not a signal stop: the pull request is
/// still open, so the run pauses on a question for its owner.
#[test]
fn the_stop_action_pauses_the_run_on_a_question() {
    let h = Harness::new();
    h.policy(
        r#"
echo '{"action":"stop","args":{"owner":"the operator","text":"Stop here; the owner decides."},"why":"The owner asked the run to stop."}'
"#,
    );
    let out = h.drive("auto-drive-to-merge", &["no_merge=true"]);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    let end = h.loop_end();
    assert_eq!(end["end"], "stopped", "{end}");
    assert_eq!(end["paused"]["kind"], "question", "{end}");
    let runs = run_dirs(&h, "auto-drive-to-merge");
    assert_eq!(runs.len(), 1, "{runs:?}");
    let record = read_json(&runs[0].join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
}
