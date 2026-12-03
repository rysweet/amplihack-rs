//! Issue #3551. Readings of one pull request in one run share the run's CI
//! cache, so what does not change during a run is read in full once per
//! cache key: the repository record, the pull request, and classic protection's
//! "not protected" answer for the base, which is kept for the rest of the run.
//!
//! Each test runs the real reading against the stand-in gh of `support`. The
//! stand-in records every request with its headers (`calls.log`) and every
//! answer's code (`responses.log`). Results are read from those two logs and
//! from the fields of the reading's `goal.json`. One passing check makes each
//! reading read the policy, check it again before the pass, and read the pull
//! request over REST.

#![cfg(target_os = "linux")]

use super::ci_wait::goal_tool_at;
use super::support::{Harness, PR_BRANCH, describe, git};
use serde_json::{Value, json};
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

const REPOSITORY: &str = "repos/o/r";
const CLASSIC: &str = "repos/o/r/branches/main/protection/required_status_checks";
const BRANCH: &str = "repos/o/r/branches/main";
const PULL: &str = "repos/o/r/pulls/7";
const REVIEWS: &str = "repos/o/r/pulls/7/reviews?per_page=100&page=1";
const REVIEW_PAGE_2: &str = "repos/o/r/pulls/7/reviews?per_page=100&page=2";
const UNCHANGING: [&str; 3] = [REPOSITORY, CLASSIC, REVIEWS];
const TURNS: [&str; 3] = ["001", "002", "003"];

/// The two answers classic protection gives for a base it does not protect:
/// the stand-in's default, and the one its `checks-not-enabled` file selects.
const NOT_PROTECTED: [Option<&str>; 2] = [None, Some("checks-not-enabled")];

/// One REST request the stand-in received.
#[derive(Debug)]
struct Request {
    endpoint: String,
    conditional: bool,
}

fn requests(h: &Harness) -> Vec<Request> {
    h.calls()
        .iter()
        .filter(|c| c.starts_with("api "))
        .map(|c| Request {
            endpoint: c.rsplit(' ').next().unwrap_or_default().to_owned(),
            conditional: c.contains("If-None-Match:"),
        })
        .collect()
}

/// The codes the stand-in answered for `endpoint`, in order.
fn codes(h: &Harness, endpoint: &str) -> Vec<String> {
    fs::read_to_string(h.gh.join("responses.log"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once(' '))
        .filter(|(_, e)| *e == endpoint)
        .map(|(c, _)| c.to_owned())
        .collect()
}

fn count(requests: &[Request], endpoint: &str, conditional: Option<bool>) -> usize {
    requests
        .iter()
        .filter(|r| r.endpoint == endpoint && conditional.is_none_or(|c| r.conditional == c))
        .count()
}

/// A new run's private state folder.
fn new_state(h: &Harness, name: &str) -> PathBuf {
    let state = h.base.join(name);
    DirBuilder::new().mode(0o700).create(&state).unwrap();
    state
}

/// Runs the real reading as turn `turn` of the run in `state` and returns
/// its `goal.json` and the REST requests it made.
fn read(h: &Harness, state: &Path, turn: &str) -> (Value, Vec<Request>) {
    let before = requests(h).len();
    let dir = state.join("turns").join(turn);
    DirBuilder::new()
        .mode(0o700)
        .recursive(true)
        .create(&dir)
        .unwrap();
    let out = goal_tool_at(h, state, turn, "autodrive_pr_goal.sh", &["read"])
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", describe(&out));
    let goal = serde_json::from_slice(&fs::read(dir.join("goal.json")).unwrap()).unwrap();
    let made = requests(h).split_off(before);
    (goal, made)
}

fn harness(switch: Option<&str>) -> Harness {
    let h = Harness::new();
    if let Some(file) = switch {
        fs::write(h.gh.join(file), "").unwrap();
    }
    h
}

#[test]
fn unchanging_records_only_need_a_full_response_on_a_cold_cache() {
    for switch in NOT_PROTECTED {
        let h = harness(switch);
        for (n, turn) in TURNS.into_iter().enumerate() {
            let (_, made) = read(&h, &h.state, turn);
            for endpoint in UNCHANGING {
                assert_eq!(
                    count(&made, endpoint, Some(false)),
                    usize::from(n == 0),
                    "{switch:?}, reading {turn}, {endpoint}: {made:?}"
                );
            }
            if n > 0 {
                assert_eq!(
                    count(&made, CLASSIC, None),
                    0,
                    "{switch:?} {turn}: {made:?}"
                );
                assert_eq!(count(&made, PULL, Some(false)), 0, "{made:?}");
                assert!(count(&made, PULL, Some(true)) > 0, "{made:?}");
            }
        }
        assert_eq!(codes(&h, CLASSIC), ["404"], "{switch:?}");
        for (endpoint, cold) in [(REPOSITORY, 1), (PULL, 2), (REVIEWS, 1)] {
            let codes = codes(&h, endpoint);
            // The opening snapshot and exact-head revalidation use separate keys.
            assert!(codes[..cold].iter().all(|c| c == "200"), "{codes:?}");
            assert!(
                codes.len() > cold && codes[cold..].iter().all(|c| c == "304"),
                "{switch:?} {endpoint}: {codes:?}"
            );
        }
    }
}

#[test]
fn a_second_turn_reuses_the_pr_check_branch_and_review_responses() {
    let h = harness(Some("classic403"));
    fs::write(h.gh.join("branch.json"), r#"{"protected":false}"#).unwrap();
    let checks = format!(
        "{REPOSITORY}/commits/{}/check-runs?per_page=100&page=1",
        h.initial_head
    );
    let first = json!([{"user":{"login":"reviewer"}, "state":"COMMENTED",
        "submitted_at":null, "commit_id":h.base_head()}]);
    let second = json!([{"user":{"login":"reviewer"}, "state":"APPROVED",
        "submitted_at":"2026-01-01T00:00:00Z", "commit_id":h.initial_head}]);
    fs::write(h.gh.join("reviews.json"), first.to_string()).unwrap();
    fs::write(h.gh.join("reviews-page-2.json"), second.to_string()).unwrap();

    let (cold, _) = read(&h, &h.state, "001");
    let endpoints = [PULL, &checks, BRANCH, REVIEWS, REVIEW_PAGE_2];
    let before = endpoints.map(|endpoint| codes(&h, endpoint).len());
    let (warm, made) = read(&h, &h.state, "002");

    for (endpoint, before) in endpoints.into_iter().zip(before) {
        assert!(count(&made, endpoint, Some(true)) > 0, "{made:?}");
        assert_eq!(count(&made, endpoint, Some(false)), 0, "{made:?}");
        assert!(
            codes(&h, endpoint)[before..]
                .iter()
                .all(|code| code == "304"),
            "{endpoint}"
        );
    }
    for section in ["pr", "checks", "base", "repository", "reviews"] {
        assert_eq!(warm[section], cold[section], "{section}");
    }
    assert_eq!(warm["checks"]["state"], "passed");
    assert_eq!(
        warm["reviews"]["github"],
        json!([
            {"author":"reviewer", "state":"COMMENTED", "submitted_at":null, "head":h.base_head()},
            {"author":"reviewer", "state":"APPROVED", "submitted_at":"2026-01-01T00:00:00Z", "head":h.initial_head}
        ])
    );

    fs::write(h.gh.join("reviews-page-2-error"), "").unwrap();
    h.plant_minor_round(1, &h.initial_head, &[]);
    let after = codes(&h, REVIEW_PAGE_2).len();
    let (failed_review, _) = read(&h, &h.state, "003");
    assert_eq!(codes(&h, REVIEW_PAGE_2)[after..], ["403"]);
    assert_eq!(failed_review["pr"], warm["pr"]);
    assert!(failed_review["reviews"]["error"].is_string());
    assert_eq!(failed_review["reviews"]["github"], json!([]));
    assert_eq!(
        failed_review["reviews"]["crusty"][0]["head"],
        h.initial_head
    );
}

#[test]
fn a_moved_head_replaces_the_opening_snapshot_and_scopes_the_checks_to_the_new_head() {
    let h = Harness::new();
    let (cold, _) = read(&h, &h.state, "001");
    assert_eq!(cold["pr"]["head"], h.initial_head);

    git(&h.repo, &["commit", "--allow-empty", "-qm", "new head"]);
    git(&h.repo, &["push", "-q", "origin", PR_BRANCH]);
    let head = h.origin_head(PR_BRANCH);
    let checks = format!("{REPOSITORY}/commits/{head}/check-runs?per_page=100&page=1");
    let before = codes(&h, PULL).len();
    let (moved, made) = read(&h, &h.state, "002");

    let first_pull = made.iter().find(|r| r.endpoint == PULL).unwrap();
    assert!(first_pull.conditional);
    assert_eq!(codes(&h, PULL)[before], "200");
    assert_eq!(moved["pr"]["head"], head);
    assert_eq!(moved["checks"]["state"], "passed");
    assert_eq!(count(&made, &checks, Some(false)), 1, "{made:?}");
    assert_eq!(codes(&h, &checks), ["200"]);
}

#[test]
fn final_status_revalidates_the_opening_pr_snapshot() {
    let h = Harness::new();
    read(&h, &h.state, "001");
    for (state_file, status, code) in [
        (None, "", "304"),
        (Some("cross"), "refused\n", "200"),
        (Some("closed"), "closed\n", "200"),
        (Some("merged"), "merged\n", "200"),
    ] {
        if let Some(file) = state_file {
            fs::write(h.gh.join(file), "").unwrap();
        }
        let calls_before = requests(&h).len();
        let codes_before = codes(&h, PULL).len();
        let out = goal_tool_at(&h, &h.state, "001", "autodrive_pr_goal.sh", &["final"])
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", describe(&out));
        assert_eq!(out.stdout, status.as_bytes());
        let made = requests(&h).split_off(calls_before);
        assert_eq!(count(&made, PULL, Some(true)), 1, "{made:?}");
        assert_eq!(codes(&h, PULL)[codes_before..], [code]);
    }
}

#[test]
fn the_merge_action_requests_the_head_immediately_before_the_write() {
    for moved in [false, true] {
        let h = Harness::new();
        if moved {
            fs::write(h.gh.join("next-head"), h.base_head()).unwrap();
        }
        h.policy(
            r#"
if [ "${TURN##*/}" = 001 ]; then
  if [ -f "$GH_STATE/next-head" ]; then
    mv "$GH_STATE/next-head" "$GH_STATE/moved-head-during-settings"
  fi
  head=$(jq -r '.goal.pr.head' "$TURN/reading.json")
  jq -cn --arg head "$head" '{action:"merge", args:{head:$head}, outcomes:[], why:"The head was reviewed."}'
else
  echo '{"action":"handoff","args":{"owner":"operator","decision":"Review the current head","text":"The head changed."},"why":"The merge was refused."}'
fi
"#,
        );
        let out = h.drive("auto-drive-to-merge", &["no_merge=false"]);
        let calls = h.calls();
        let record = h.merge_result();
        let settings = calls
            .windows(3)
            .position(|calls| {
                calls[0].starts_with("pr checks 7 --required")
                    && calls[1].ends_with(&format!(" {REPOSITORY}"))
                    && calls[2].ends_with(&format!(" {PULL}"))
            })
            .unwrap_or_else(|| panic!("{}\n{calls:?}", describe(&out)))
            + 1;
        let final_read = &calls[settings + 1];
        assert!(final_read.starts_with("api "), "{calls:?}");
        assert!(final_read.ends_with(&format!(" {PULL}")), "{calls:?}");
        assert!(final_read.contains("If-None-Match:"), "{calls:?}");
        let pulls_before = calls[..settings + 1]
            .iter()
            .filter(|call| call.starts_with("api ") && call.ends_with(&format!(" {PULL}")))
            .count();
        assert_eq!(
            codes(&h, PULL)[pulls_before],
            if moved { "200" } else { "304" }
        );
        assert_eq!(record["expected_head"], h.initial_head);
        if moved {
            assert_eq!(record["result"], "refused");
            assert!(h.merge_calls().is_empty(), "{calls:?}");
        } else {
            assert!(out.status.success(), "{}", describe(&out));
            assert_eq!(record["result"], "merged");
            let write = &calls[settings + 2];
            assert_eq!(h.merge_calls(), [write.as_str()]);
            assert!(write.contains(&format!("--match-head-commit {}", h.initial_head)));
        }
    }
}

/// The merge action reads `mergeable_state` from the REST pull request in
/// lower case. A `dirty` answer is refused as a conflict, as GraphQL's
/// `DIRTY` was, and a `clean` answer at the same head merges.
#[test]
fn a_rest_dirty_pull_request_is_refused_by_the_merge_action() {
    for state in ["clean", "dirty"] {
        let h = Harness::new();
        h.rest_mergeable(json!(state == "clean"), state);
        h.policy(
            r#"
if [ "${TURN##*/}" = 001 ]; then
  head=$(jq -r '.goal.pr.head' "$TURN/reading.json")
  jq -cn --arg head "$head" '{action:"merge", args:{head:$head}, outcomes:[], why:"The head was reviewed."}'
else
  echo '{"action":"handoff","args":{"owner":"operator","decision":"Resolve the conflict","text":"The merge was refused."},"why":"The merge was refused."}'
fi
"#,
        );
        let out = h.drive("auto-drive-to-merge", &["no_merge=false"]);
        let calls = h.calls();
        let record = h.merge_result();
        assert_eq!(record["expected_head"], h.initial_head, "{record}");
        assert!(
            calls
                .iter()
                .any(|call| call.starts_with("api ") && call.ends_with(&format!(" {PULL}"))),
            "{calls:?}"
        );
        if state == "dirty" {
            assert_eq!(record["result"], "refused", "{}\n{record}", describe(&out));
            assert!(h.merge_calls().is_empty(), "{calls:?}");
        } else {
            assert_eq!(record["result"], "merged", "{}\n{record}", describe(&out));
            assert_eq!(h.merge_calls().len(), 1, "{calls:?}");
        }
    }
}

#[test]
fn readings_from_the_cache_give_the_same_fields_as_the_reading_that_filled_it() {
    for switch in NOT_PROTECTED {
        let h = harness(switch);
        let readings: Vec<Value> = TURNS
            .into_iter()
            .map(|turn| read(&h, &h.state, turn).0)
            .collect();
        let cold = &readings[0];
        assert_eq!(cold["checks"]["state"], "passed", "{switch:?}: {cold}");
        assert_eq!(cold["checks"]["required_known"], true, "{switch:?}: {cold}");
        assert_eq!(
            cold["repository"]["strict_status_checks"], false,
            "{switch:?}: {cold}"
        );
        assert!(
            cold["repository"]["merge_methods"].is_object(),
            "{switch:?}: {cold}"
        );
        for warm in &readings[1..] {
            for section in ["repository", "checks", "pr", "base"] {
                assert_eq!(warm[section], cold[section], "{switch:?}, {section}");
            }
        }
    }
}

#[test]
fn any_other_classic_answer_is_not_kept_and_is_asked_for_again_at_the_next_reading() {
    for switch in ["classic404", "classic403"] {
        let h = harness(Some(switch));
        fs::write(
            h.gh.join("branch.json"),
            r#"{"protected":true,"protection":{"enabled":true,"required_status_checks":{"enforcement_level":"everyone","contexts":["build"],"checks":[{"context":"build","app_id":null}]}}}"#,
        )
        .unwrap();
        let mut policies = Vec::new();
        for (n, turn) in TURNS.into_iter().enumerate() {
            let (goal, made) = read(&h, &h.state, turn);
            assert!(
                count(&made, CLASSIC, Some(false)) > 0,
                "{switch}, reading {turn}: {made:?}"
            );
            assert!(count(&made, BRANCH, None) > 0, "{switch} {turn}: {made:?}");
            if n > 0 {
                assert_eq!(
                    count(&made, BRANCH, Some(false)),
                    0,
                    "{switch} {turn}: {made:?}"
                );
            }
            assert_eq!(
                goal["checks"]["required_known"], true,
                "{switch} {turn}: {goal}"
            );
            policies.push((
                goal["repository"].clone(),
                goal["checks"]["required_checks"].clone(),
            ));
        }
        assert!(
            policies.iter().all(|p| *p == policies[0]),
            "{switch}: {policies:?}"
        );
        assert!(
            codes(&h, CLASSIC).iter().all(|c| c != "304" && c != "200"),
            "{switch}"
        );
    }
}

#[test]
fn a_new_run_reads_each_unchanging_record_once_again() {
    let h = Harness::new();
    for turn in TURNS {
        read(&h, &h.state, turn);
    }
    let state = new_state(&h, "state-next-run");
    let (_, made) = read(&h, &state, "001");
    for endpoint in UNCHANGING {
        assert_eq!(
            count(&made, endpoint, Some(false)),
            1,
            "{endpoint}: {made:?}"
        );
    }
    assert_eq!(count(&made, CLASSIC, None), 1, "{made:?}");
}

#[test]
fn build_text_comparison_uses_the_current_rest_response() {
    let h = Harness::new();
    let origin = "https://github.com/o/r.git";
    let local_origin = format!("url.{}.insteadOf", h.origin.display());
    git(&h.repo, &["config", &local_origin, origin]);
    git(&h.repo, &["remote", "set-url", "origin", origin]);
    let intended = h.state.join("pr-text");
    fs::create_dir(&intended).unwrap();
    fs::write(intended.join("title"), "Fixture\n").unwrap();
    fs::write(intended.join("body"), "Fixture body\n").unwrap();

    for (turn, matching, status) in [
        ("001", true, "200"),
        ("002", true, "304"),
        ("003", false, "200"),
    ] {
        if !matching {
            fs::write(
                h.gh.join("pr-text.json"),
                r#"{"title":"Fixture","body":"Changed body"}"#,
            )
            .unwrap();
        }
        let dir = h.state.join("turns").join(turn);
        DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&dir)
            .unwrap();
        let before = requests(&h).len();
        let responses_before = codes(&h, PULL).len();
        let out = goal_tool_at(&h, &h.state, turn, "autodrive_build_goal.sh", &["read"])
            .env("RECIPE_VAR_repo_path", &h.repo)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", describe(&out));
        let goal: Value =
            serde_json::from_slice(&fs::read(dir.join("goal.json")).unwrap()).unwrap();
        assert_eq!(goal["pr_text"]["live_equals_intended"], matching, "{goal}");
        let made = requests(&h).split_off(before);
        assert!(count(&made, PULL, Some(turn != "001")) > 0, "{made:?}");
        assert!(
            codes(&h, PULL)[responses_before..]
                .iter()
                .any(|code| code == status)
        );
    }
}
