//! A drive ends only at merge-and-cleanup, close or the merge-ready
//! hand-off. These run the real drive recipe with the goal-loop harness: a
//! stand-in `gh`, a stub agent and a local origin. The reading creates the
//! pull request's worktree and records it in the drive's run folder, as it
//! does for a real drive. Results are read from the run's own records.

#![cfg(target_os = "linux")]

use crate::issue_3129_goal_loop::support::{
    Harness, MERGE_WHEN_GREEN, PR_BRANCH, PR_URL, describe, git,
};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

/// A harness whose main checkout is on `main`, so the drive's reading makes
/// (and owns) the pull request's worktree. The origin accepts the deletion
/// of a merged head branch, as GitHub does.
fn harness() -> Harness {
    let h = Harness::new();
    git(&h.repo, &["checkout", "-q", "main"]);
    git(&h.origin, &["config", "receive.denyDeletes", "false"]);
    h
}

fn read_json(path: &Path) -> Value {
    let raw = fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap()
}

/// The drive's own run folder: the one whose run.json names the drive.
fn drive_run_dir(h: &Harness, recipe: &str) -> PathBuf {
    let runs = h.work.join("runs");
    let found: Vec<PathBuf> = fs::read_dir(&runs)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.join("run.json").is_file() && read_json(&p.join("run.json"))["recipe"] == recipe
        })
        .collect();
    assert_eq!(found.len(), 1, "one {recipe} run folder: {found:?}");
    found.into_iter().next().unwrap()
}

/// The worktree the drive recorded in its owned-paths.
fn owned_worktree(run_dir: &Path) -> PathBuf {
    let owned = fs::read_to_string(run_dir.join("owned-paths")).expect("owned-paths");
    let line = owned
        .lines()
        .find(|l| l.starts_with("worktree\t"))
        .expect("an owned worktree");
    let fields: Vec<&str> = line.split('\t').collect();
    assert_eq!(fields.get(2).copied(), Some(PR_BRANCH), "{line}");
    PathBuf::from(fields[1])
}

fn local_branch(h: &Harness, branch: &str) -> bool {
    amplihack_git::command_in(&h.repo)
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("refs/heads/{branch}"))
        .output()
        .unwrap()
        .status
        .success()
}

fn remote_branch(h: &Harness, branch: &str) -> bool {
    amplihack_git::command_in(&h.origin)
        .args(["rev-parse", "--verify", "--quiet"])
        .arg(format!("refs/heads/{branch}"))
        .output()
        .unwrap()
        .status
        .success()
}

/// The newest closed entry of the run's cleanup record.
fn closed(run_dir: &Path) -> Value {
    let record = read_json(&run_dir.join("cleanup-record.json"));
    record["sweeps"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|s| s["closed"].is_object())
        .cloned()
        .expect("a closed entry")
}

#[test]
fn a_merged_drive_removes_its_worktree_and_branches_and_closes_its_run() {
    let h = harness();
    h.policy(MERGE_WHEN_GREEN);
    let out = h.drive("auto-drive-to-merge", &["no_merge=false"]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(h.loop_end()["end"], "merged");
    assert_eq!(h.merge_calls().len(), 1, "{:?}", h.calls());

    let run = drive_run_dir(&h, "auto-drive-to-merge");
    let wt = owned_worktree(&run);
    assert!(!wt.exists(), "the run's worktree is removed");
    assert!(!local_branch(&h, PR_BRANCH), "the local branch is removed");
    assert!(
        !remote_branch(&h, PR_BRANCH),
        "the merged head branch is removed"
    );
    let entry = closed(&run);
    assert_eq!(entry["closed"]["outcome"], "merged");
    assert_eq!(entry["skipped"].as_array().unwrap().len(), 0, "{entry}");
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "merged");
    assert!(!run.join("await.json").exists());
}

#[test]
fn a_drive_whose_pull_request_is_closed_cleans_up_and_closes_its_run() {
    let h = harness();
    // The pull request is closed on GitHub while the run drives it.
    h.policy(
        r#"
touch "$GH_STATE/closed"
echo '{"action":"continue","args":{},"why":"The pull request was closed by its owner."}'
"#,
    );
    let out = h.drive("auto-drive-to-merge", &["no_merge=false"]);
    // A closed pull request is not a completed drive (#2663), so the run
    // exits 1. It is still closed and cleaned up, not left open.
    assert_eq!(out.status.code(), Some(1), "{}", describe(&out));
    assert_eq!(h.loop_end()["end"], "closed", "{}", h.loop_end());
    assert!(h.merge_calls().is_empty());

    let run = drive_run_dir(&h, "auto-drive-to-merge");
    assert!(!owned_worktree(&run).exists());
    assert!(!local_branch(&h, PR_BRANCH));
    assert!(!remote_branch(&h, PR_BRANCH));
    assert_eq!(closed(&run)["closed"]["outcome"], "closed");
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "closed");
}

#[test]
fn a_no_merge_drive_ends_at_the_merge_ready_hand_off_and_removes_nothing() {
    let h = harness();
    h.policy(
        r#"
echo '{"action":"ready","args":{"text":"The pull request is ready. Merging is off for this run."},"why":"Merging is off."}'
"#,
    );
    let out = h.drive("auto-drive-to-merge", &["no_merge=true"]);
    assert!(out.status.success(), "{}", describe(&out));
    let end = h.loop_end();
    assert_eq!(end["end"], "ready", "{end}");
    assert!(end.get("paused").is_none(), "no await-answer: {end}");
    assert!(h.merge_calls().is_empty(), "{:?}", h.calls());

    let run = drive_run_dir(&h, "auto-drive-to-merge");
    let wt = owned_worktree(&run);
    assert!(wt.is_dir(), "the hand-off keeps the worktree");
    assert!(local_branch(&h, PR_BRANCH));
    assert!(remote_branch(&h, PR_BRANCH));
    let entry = closed(&run);
    assert_eq!(entry["closed"]["outcome"], "handoff");
    assert_eq!(entry["removed"].as_array().unwrap().len(), 0);
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "handoff");
    assert!(!run.join("await.json").exists());
}

/// A merged drive whose merge-cleanup stage fails does not end as merged or
/// as a success. Here `recipe close-run` (the real one) fails because the
/// drive's cleanup record cannot be read: the agent overwrites it before it
/// merges. The run pauses on a `question` for the operator, loop-end.json
/// names the failure, and run.json stays open (paused), not merged.
#[test]
fn a_merged_drive_whose_close_run_fails_pauses_for_the_operator_and_names_the_failure() {
    let h = harness();
    h.policy(&format!(
        r#"
for d in "$STUB_LOG"/work/runs/*/; do
  [ "$(jq -r '.recipe // empty' "$d/run.json" 2>/dev/null)" = auto-drive-to-merge ] || continue
  printf 'not json\n' > "$d/cleanup-record.json"; chmod 600 "$d/cleanup-record.json"
done
{MERGE_WHEN_GREEN}"#
    ));
    let out = h.drive("auto-drive-to-merge", &["no_merge=false"]);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    assert_eq!(h.merge_calls().len(), 1, "{:?}", h.calls());
    let end = h.loop_end();
    assert_eq!(end["end"], "merged", "{end}");
    assert!(end.get("closed").is_none(), "{end}");
    let failed = &end["close_failed"];
    assert_eq!(failed["outcome"], "merged", "{end}");
    assert_ne!(failed["exit"], 0, "{end}");
    assert!(
        failed["stderr_tail"]
            .as_str()
            .is_some_and(|s| s.contains("cleanup-record.json")),
        "{end}"
    );
    assert_eq!(end["paused"]["kind"], "question", "{end}");

    let run = drive_run_dir(&h, "auto-drive-to-merge");
    let report = read_json(&run.join("run.json"));
    assert_eq!(report["outcome"], "paused", "{report}");
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    let question = record["event"]["params"]["question"]
        .as_str()
        .unwrap_or_default();
    assert!(question.contains("recipe close-run"), "{record}");
    assert!(question.contains("--outcome merged"), "{record}");
    assert_eq!(closed_outcome_of(&run), None, "no close was recorded");
}

fn closed_outcome_of(run_dir: &Path) -> Option<Value> {
    let raw = fs::read_to_string(run_dir.join("cleanup-record.json")).ok()?;
    let record: Value = serde_json::from_str(&raw).ok()?;
    record["sweeps"]
        .as_array()?
        .iter()
        .rev()
        .find_map(|s| s.get("closed").filter(|c| c.is_object()).cloned())
}

/// The build stage's reply for a pull request it reads merged at entry,
/// bound to the invocation named in its prompt, as the real one is.
pub(super) const MERGED_AT_ENTRY: &str = r#"
inv="$(printf '%s\n' "$input" "$@" | sed -n 's/^Runner-captured invocation: //p' | head -n 1)"
o() { git --git-dir="$GH_ORIGIN" "$@"; }
h="$(o rev-parse "refs/heads/$GH_PR_BRANCH")"; b="$(o rev-parse refs/heads/main)"; m="$(o merge-base "$h" "$b")"
printf '%s' "$inv" | jq -c --arg h "$h" --arg b "$b" --arg m "$m" --arg br "$GH_PR_BRANCH" '
  {pr:"7", pr_url:"https://github.com/o/r/pull/7", pr_state:"MERGED", merged_before_run:true, is_cross_repository:false,
   entry_evidence:"gh pr view 7 reads MERGED",
   binding:{run_id:.run_id, round_id:"entry", platform:"github", host:"github.com", repository:"o/r",
     source_repository:"o/r", pr_number:7, pr_url:"https://github.com/o/r/pull/7", head_branch:$br,
     base_branch:"main", head_sha:$h, base_sha:$b, merge_base_sha:$m,
     policy_provenance:(.policy_provenance // "unbound")}}'
"#;

/// `amplihack recipe resume <run_id> --json` with the real recipe runner.
fn resume(h: &Harness, run: &Path) -> std::process::Output {
    let id = run.file_name().unwrap().to_str().unwrap();
    h.command(&["recipe", "resume", id, "--json"])
        .env(
            "RECIPE_RUNNER_RS_PATH",
            crate::issue_2539_step_recovery_fixture::real_runner(),
        )
        .output()
        .expect("amplihack recipe resume")
}

/// The usual answer to "merge now?" is that the owner merges. A drive paused
/// on a question wakes when its pull request is merged by hand, and the
/// resumed run, whose build stage reads the pull request merged, closes the
/// run: worktree and branches removed, run record closed as merged.
#[test]
fn a_question_pause_wakes_and_closes_when_its_pull_request_is_merged_by_hand() {
    merged_by_hand("auto-drive-to-merge");
}

#[test]
fn a_light_question_pause_wakes_and_closes_when_its_pull_request_is_merged_by_hand() {
    merged_by_hand("auto-drive-light");
}

fn merged_by_hand(recipe: &str) {
    let h = harness();
    h.policy(
        r#"
echo '{"action":"handoff","args":{"owner":"the maintainer","decision":"Merge now?","text":"Merge now?"},"why":"The maintainer decides."}'
"#,
    );
    let out = h.drive(recipe, &["no_merge=true"]);
    assert_eq!(
        out.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&out)
    );
    let run = drive_run_dir(&h, recipe);
    let record = read_json(&run.join("await.json"));
    assert_eq!(record["event"]["kind"], "question", "{record}");
    assert_eq!(record["event"]["params"]["pr_end"], PR_URL, "{record}");
    let wt = owned_worktree(&run);
    assert!(wt.is_dir());

    // The pull request is open and no guidance came: the run stays paused.
    let o = resume(&h, &run);
    assert_eq!(
        o.status.code(),
        Some(super::fixture::PAUSED),
        "{}",
        describe(&o)
    );
    assert!(run.join("await.json").is_file());
    assert!(wt.is_dir());

    // The owner merges it by hand. The resumed run's build stage reads it
    // merged, as the real one does from GitHub.
    fs::write(h.gh.join("merged"), "").unwrap();
    fs::write(h.base.join("default-reply.sh"), MERGED_AT_ENTRY).unwrap();
    let o = resume(&h, &run);
    assert!(o.status.success(), "{}", describe(&o));
    let first: Value = serde_json::from_slice(o.stdout.split(|b| *b == b'\n').next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", describe(&o)));
    assert_eq!(first["event"], "occurred", "{first}");

    assert!(!wt.exists(), "the run's worktree is removed");
    assert!(!local_branch(&h, PR_BRANCH), "the local branch is removed");
    assert!(
        !remote_branch(&h, PR_BRANCH),
        "the merged head branch is removed"
    );
    assert_eq!(closed(&run)["closed"]["outcome"], "merged");
    assert_eq!(read_json(&run.join("run.json"))["outcome"], "merged");
    assert!(!run.join("await.json").exists());
}
