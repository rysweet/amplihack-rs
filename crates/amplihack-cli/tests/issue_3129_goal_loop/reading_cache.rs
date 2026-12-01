//! Issue #3551. Readings of one pull request in one run share the run's CI
//! cache, so what does not change during a run is asked for without an ETag
//! once: the repository record, the pull request, and classic protection's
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
use super::support::{Harness, describe};
use serde_json::Value;
use std::fs::{self, DirBuilder};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};

const REPOSITORY: &str = "repos/o/r";
const CLASSIC: &str = "repos/o/r/branches/main/protection/required_status_checks";
const BRANCH: &str = "repos/o/r/branches/main";
const PULL: &str = "repos/o/r/pulls/7";
const UNCHANGING: [&str; 3] = [REPOSITORY, CLASSIC, PULL];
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
fn three_readings_in_one_run_ask_for_each_unchanging_record_without_an_etag_at_most_once() {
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
                for endpoint in [REPOSITORY, PULL] {
                    assert!(
                        count(&made, endpoint, Some(true)) > 0,
                        "{switch:?} {turn}, {endpoint}: {made:?}"
                    );
                }
            }
        }
        assert_eq!(codes(&h, CLASSIC), ["404"], "{switch:?}");
        for endpoint in [REPOSITORY, PULL] {
            let codes = codes(&h, endpoint);
            assert_eq!(codes[0], "200", "{switch:?} {endpoint}: {codes:?}");
            assert!(
                codes.len() >= TURNS.len() && codes[1..].iter().all(|c| c == "304"),
                "{switch:?} {endpoint}: {codes:?}"
            );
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
