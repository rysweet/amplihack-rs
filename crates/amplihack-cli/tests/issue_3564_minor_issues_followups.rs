//! Issue #3564: `autodrive_minor_issues` (`each` by default, or `one_per_pr`)
//! in `autodrive_followups.sh`.
//!
//! ```text
//! autodrive_followups.sh group --repo O/R --pr N --findings FILE [--task-id ID]
//!     -> the PR's one follow-up issue, found by its marker or created, with
//!        one checklist item per finding id it does not list yet
//! autodrive_followups.sh file --state-dir DIR --pr N [--minor-issues V] ...
//!     -> under one_per_pr, the unfiled follow-up set as items of that issue
//! ```
//!
//! The tool runs directly against a stand-in `gh` that keeps issues as JSON
//! files and records every call. Assertions read the recorded calls, the
//! stand-in's issues, the item and issue markers in their bodies and
//! `followups.tsv`; none reads wording. Private `HOME` and `TMPDIR`; the
//! command starts from an empty environment, so `AMPLIHACK_HOME` and
//! `CODEX_HOME` are unset. Every test skips, with a note, without `jq`.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use crate::support::auto_drive_light::{
    jq_available, private_dir, private_file, show, stdout, tools_dir,
};

const PR: &str = "7";
const MARKER: &str = "<!-- autodrive-minor-issue repo=o/r pr=7 -->";

/// The stand-in `gh`. Each call appends its argv (joined by U+001F) to
/// `$FAKE_LOG/gh.log`. Issues live in `$FAKE_LOG/issues/<n>.json` as
/// `{number, title, body, labels, state, pull_request?}`.
///
/// - `pr view`       `{number, url, body, title}`, `--jq` applied by `jq`.
/// - `label create`  exit 0.
/// - `issue create`  stores the issue (numbers from 101) and prints its URL.
/// - `issue comment` prints a comment URL.
/// - `api --paginate repos/o/r/issues?labels=follow-up&state=open&per_page=100`
///   prints one page per open `follow-up` issue (a pull request included),
///   as `--paginate` prints pages one after another.
/// - `api -X PATCH repos/o/r/issues/<n> --input F` replaces the body and
///   copies F to `$FAKE_LOG/patch-<k>.json`.
/// - anything else   exit 1, so an unexpected endpoint fails loudly.
const FAKE_GH: &str = r#"#!/usr/bin/env bash
set -u
log="${FAKE_LOG:?}"; store="$log/issues"; mkdir -p "$store"; R="${FAKE_REPO:-o/r}"
( IFS=$'\x1f'; printf '%s\n' "$*" ) >> "$log/gh.log"
args=("$@"); jqf=""
for ((i=0; i<${#args[@]}; i++)); do
  case "${args[$i]}" in --jq|-q) jqf="${args[$((i+1))]:-}" ;; esac
done
emit() { if [ -n "$jqf" ]; then printf '%s' "$1" | jq -r "$jqf"; else printf '%s\n' "$1"; fi; }
shopt -s nullglob
case "${1:-} ${2:-}" in
  "pr view")
    emit "$(jq -cn --arg r "$R" '{number:7,url:"https://github.com/\($r)/pull/7",body:"Fixes #3564",title:"Widget"}')" ;;
  "label create") exit 0 ;;
  "issue comment") printf 'https://github.com/%s/issues/%s#issuecomment-1\n' "$R" "${3:-0}" ;;
  "issue create")
    t=""; bf=""; labels=""; prev=""
    for a in "$@"; do
      case "$prev" in --title) t="$a" ;; --body-file) bf="$a" ;; --label) labels="$labels$a"$'\n' ;; esac
      prev="$a"
    done
    files=("$store"/*.json); n=$((101 + ${#files[@]}))
    jq -n --argjson n "$n" --arg t "$t" --rawfile b "$bf" --arg l "$labels" \
      '{number:$n,title:$t,body:$b,state:"open",labels:($l | split("\n") | map(select(. != "")) | map({name:.}))}' > "$store/$n.json"
    printf 'https://github.com/%s/issues/%s\n' "$R" "$n" ;;
  "api "*)
    shift; method=GET; input=""; endpoint=""
    while [ $# -gt 0 ]; do
      case "$1" in
        -X|--method) method="$2"; shift 2 ;;
        --input) input="$2"; shift 2 ;;
        --jq|-q|-f|-F|--field|--raw-field|-H) shift 2 ;;
        -*) shift ;;
        *) endpoint="$1"; shift ;;
      esac
    done
    case "$method $endpoint" in
      "GET repos/$R/issues?labels=follow-up&state=open&per_page=100")
        for f in "$store"/*.json; do
          jq -c 'select(.state == "open" and any(.labels[]; .name == "follow-up")) | [.]' "$f"
        done ;;
      "PATCH repos/$R/issues/"*)
        n="${endpoint##*/}"; [ -f "$store/$n.json" ] && [ -f "$input" ] || exit 1
        k=$(( $(ls "$log" | grep -c '^patch-') + 1 )); cp -- "$input" "$log/patch-$k.json"
        jq --slurpfile p "$input" '.body = $p[0].body' "$store/$n.json" > "$store/.tmp" && mv "$store/.tmp" "$store/$n.json"
        cat "$store/$n.json" ;;
      *) echo "stand-in gh: unexpected api call: $method $endpoint" >&2; exit 1 ;;
    esac ;;
  *) echo "stand-in gh: unexpected call: $*" >&2; exit 1 ;;
esac
"#;

struct Drive {
    tmp: tempfile::TempDir,
    state: PathBuf,
    tmpdir: PathBuf,
    home: PathBuf,
    bin: PathBuf,
    log: PathBuf,
}

impl Drive {
    fn new() -> Self {
        let tmp = tempfile::Builder::new()
            .prefix("issue-3564-")
            .tempdir()
            .unwrap();
        let state = tmp.path().join("state");
        let tmpdir = tmp.path().join("private-tmp");
        private_dir(&state);
        private_dir(&tmpdir);
        let home = tmp.path().join("home");
        let bin = tmp.path().join("fake-bin");
        let log = tmp.path().join("fake-log");
        for d in [&home, &bin, &log] {
            std::fs::create_dir_all(d).unwrap();
        }
        crate::support::exec_stub::write_executable(&bin.join("gh"), FAKE_GH, 0o755);
        Drive {
            tmp,
            state,
            tmpdir,
            home,
            bin,
            log,
        }
    }

    /// Runs the tool from an empty environment, the stand-in first on PATH.
    fn tool(&self, args: &[&str], env: &[(&str, &str)]) -> Output {
        let path = std::env::join_paths(std::iter::once(self.bin.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
        .unwrap();
        let mut c = crate::isolated_amplihack::isolated("bash");
        c.arg(tools_dir().join("autodrive_followups.sh"))
            .args(args.iter().map(OsStr::new))
            .current_dir(self.tmp.path())
            .env("HOME", &self.home)
            .env("PATH", path)
            .env("FAKE_LOG", &self.log)
            .env("TMPDIR", &self.tmpdir)
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            c.env(k, v);
        }
        c.output().expect("run autodrive_followups.sh")
    }

    /// A findings file of JSON lines, one per `(id, summary)`.
    fn findings(&self, name: &str, items: &[(&str, &str)]) -> PathBuf {
        let p = self.tmp.path().join(name);
        let body: String = items
            .iter()
            .map(|(id, s)| {
                format!(
                    "{}\n",
                    json!({"id": id, "summary": s, "evidence": format!("{id}.rs line 1"),
                           "reason": "The fix is more than a few lines."})
                )
            })
            .collect();
        std::fs::write(&p, body).unwrap();
        p
    }

    fn group(&self, findings: &Path) -> Output {
        self.tool(
            &[
                "group",
                "--repo",
                "o/r",
                "--pr",
                PR,
                "--findings",
                findings.to_str().unwrap(),
            ],
            &[],
        )
    }

    /// The follow-up set `collect` would have written: one line per id.
    fn set(&self, ids: &[&str]) {
        let body: String = ids
            .iter()
            .map(|id| {
                format!(
                    "{}\n",
                    json!({"id": id, "summary": format!("Tidy {id}"), "evidence": "a.rs line 2"})
                )
            })
            .collect();
        private_file(&self.state.join("followups.jsonl"), &body);
    }

    fn file(&self, extra: &[&str], env: &[(&str, &str)]) -> Output {
        let st = self.state.to_str().unwrap().to_owned();
        let mut a = vec!["file", "--state-dir", &st, "--pr", PR, "--task-id", "3564"];
        a.extend_from_slice(extra);
        self.tool(&a, env)
    }

    fn check(&self) -> Output {
        let st = self.state.to_str().unwrap().to_owned();
        self.tool(&["check", "--state-dir", &st, "--pr", PR], &[])
    }

    fn calls(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.log.join("gh.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('\u{1f}').map(String::from).collect())
            .collect()
    }

    fn count(&self, first: &str, second: &str) -> usize {
        self.calls()
            .iter()
            .filter(|c| {
                c.first().map(String::as_str) == Some(first)
                    && c.get(1).map(String::as_str) == Some(second)
            })
            .count()
    }

    fn creates(&self) -> usize {
        self.count("issue", "create")
    }

    fn patches(&self) -> Vec<Value> {
        let mut v: Vec<(usize, Value)> = std::fs::read_dir(&self.log)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().into_string().unwrap();
                let k = name
                    .strip_prefix("patch-")?
                    .strip_suffix(".json")?
                    .parse()
                    .ok()?;
                let raw = std::fs::read_to_string(self.log.join(&name)).ok()?;
                Some((k, serde_json::from_str(&raw).unwrap()))
            })
            .collect();
        v.sort_by_key(|(k, _)| *k);
        v.into_iter().map(|(_, p)| p).collect()
    }

    fn issue(&self, n: u64) -> Value {
        let raw = std::fs::read_to_string(self.log.join(format!("issues/{n}.json"))).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    /// Plants an issue in the stand-in's store, as if filed earlier.
    fn plant(&self, n: u64, body: &str, state: &str, pull_request: bool) {
        let dir = self.log.join("issues");
        std::fs::create_dir_all(&dir).unwrap();
        let mut v = json!({"number": n, "title": "Earlier", "body": body, "state": state,
            "labels": [{"name": "follow-up"}]});
        if pull_request {
            v["pull_request"] = json!({});
        }
        std::fs::write(dir.join(format!("{n}.json")), v.to_string()).unwrap();
    }

    fn tsv_rows(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.state.join("followups.tsv"))
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.split('\t').map(String::from).collect())
            .collect()
    }

    /// No search endpoint and no GraphQL in any call.
    fn assert_rest_only(&self) {
        for c in self.calls() {
            let joined = c.join(" ");
            assert!(!joined.contains("search/"), "search call: {joined}");
            assert!(!joined.contains("graphql"), "GraphQL call: {joined}");
        }
    }
}

/// The distinct `finding=<id>` markers in a body, in order.
fn item_ids(body: &str) -> Vec<String> {
    let mut ids = Vec::new();
    for part in body.split("<!-- finding=").skip(1) {
        let id = part.split(" -->").next().unwrap().to_owned();
        ids.push(id);
    }
    ids
}

fn skip() -> bool {
    if !jq_available() {
        eprintln!("skip: `jq` not available on PATH");
        return true;
    }
    false
}

const THREE: [(&str, &str); 3] = [
    ("naming-1", "Rename tmp_rec to record_copy"),
    ("docs-2", "Fix a typo in the header"),
    ("style-3", "Join two short comment lines"),
];

#[test]
fn group_puts_three_findings_into_one_new_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let f = d.findings("round-1.jsonl", &THREE);
    let o = d.group(&f);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.creates(), 1, "{:?}", d.calls());
    assert!(d.patches().is_empty());
    assert_eq!(stdout(&o).trim(), "https://github.com/o/r/issues/101");
    let issue = d.issue(101);
    assert_eq!(issue["labels"], json!([{"name": "follow-up"}]));
    let body = issue["body"].as_str().unwrap();
    assert_eq!(item_ids(body), vec!["naming-1", "docs-2", "style-3"]);
    assert_eq!(body.matches(MARKER).count(), 1, "{body}");
    assert!(body.contains("#7"), "the body links the PR: {body}");
    let title = issue["title"].as_str().unwrap();
    assert!(!title.trim().is_empty() && title.chars().count() <= 256);
    d.assert_rest_only();
}

#[test]
fn a_second_round_adds_only_the_new_id_to_the_same_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    assert_eq!(
        d.group(&d.findings("round-1.jsonl", &THREE)).status.code(),
        Some(0)
    );
    // Round two: one new id, one repeated id, and the new id twice in the file.
    let f = d.findings(
        "round-2.jsonl",
        &[
            ("docs-2", "Fix a typo in the header"),
            ("perf-4", "Hoist a loop invariant"),
            ("perf-4", "Hoist a loop invariant"),
        ],
    );
    let o = d.group(&f);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(stdout(&o).trim(), "https://github.com/o/r/issues/101");
    assert_eq!(d.creates(), 1, "no second issue: {:?}", d.calls());
    let patches = d.patches();
    assert_eq!(patches.len(), 1, "one PATCH of the whole body");
    let body = d.issue(101)["body"].as_str().unwrap().to_owned();
    assert_eq!(
        item_ids(&body),
        vec!["naming-1", "docs-2", "style-3", "perf-4"]
    );
    assert_eq!(body.matches(MARKER).count(), 1);
    // The same findings again: every id is listed, so nothing is written.
    let o = d.group(&f);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.patches().len(), 1);
    assert_eq!(d.creates(), 1);
    d.assert_rest_only();
}

/// #4050: the goal loop gives `<round>.<id>`, so a reused id is a new item.
#[test]
fn the_same_id_from_a_later_round_is_a_second_item() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.plant(
        101,
        &format!("{MARKER}\n\n- [ ] Earlier <!-- finding=001.m1 -->\n"),
        "open",
        false,
    );
    let f = d.findings("round-2.jsonl", &[("002.m1", "A different finding")]);
    for _ in 0..2 {
        let o = d.group(&f);
        assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    }
    assert_eq!(d.patches().len(), 1);
    let body = d.issue(101)["body"].as_str().unwrap().to_owned();
    assert_eq!(item_ids(&body), vec!["001.m1", "002.m1"]);
}

/// #4049: the id the goal loop gives is the round name and a finding id of up
/// to 64 characters.
#[test]
fn a_long_id_with_its_round_name_is_grouped_once() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let id = format!("turn-002.{}", "n".repeat(64));
    let f = d.findings("round-2.jsonl", &[(id.as_str(), "A long finding")]);
    for _ in 0..2 {
        let o = d.group(&f);
        assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    }
    assert_eq!(d.creates(), 1);
    assert!(d.patches().is_empty());
    let body = d.issue(101)["body"].as_str().unwrap().to_owned();
    assert_eq!(item_ids(&body), vec![id]);
}

#[test]
fn the_issue_is_found_by_its_marker_not_by_a_closed_issue_or_a_pull_request() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let listed = format!("Earlier.\n{MARKER}\n\n- [ ] Old <!-- finding=old-1 -->\n");
    d.plant(101, &listed, "closed", false);
    d.plant(102, &listed, "open", true);
    d.plant(103, "Another follow-up with no marker.\n", "open", false);
    d.plant(104, &listed, "open", false);
    d.plant(105, &listed, "open", false);
    let o = d.group(&d.findings("round-1.jsonl", &THREE[..1]));
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(
        stdout(&o).trim(),
        "https://github.com/o/r/issues/104",
        "the lowest open issue with the marker"
    );
    assert_eq!(d.creates(), 0);
    assert_eq!(
        item_ids(d.issue(104)["body"].as_str().unwrap()),
        vec!["old-1", "naming-1"]
    );
    for n in [101, 102, 105] {
        assert_eq!(
            item_ids(d.issue(n)["body"].as_str().unwrap()),
            vec!["old-1"],
            "#{n} is unchanged"
        );
    }
}

#[test]
fn only_closed_issues_with_the_marker_mean_a_new_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.plant(
        101,
        &format!("{MARKER}\n- [ ] Old <!-- finding=old-1 -->\n"),
        "closed",
        false,
    );
    let o = d.group(&d.findings("round-1.jsonl", &THREE[..1]));
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.creates(), 1);
    assert_eq!(stdout(&o).trim(), "https://github.com/o/r/issues/102");
}

#[test]
fn a_bad_findings_line_fails_and_files_nothing() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let p = d.tmp.path().join("bad.jsonl");
    std::fs::write(
        &p,
        "{\"id\": \"ok-1\", \"summary\": \"fine\"}\n{\"id\": \"bad id\"}\n",
    )
    .unwrap();
    let o = d.group(&p);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(d.calls().is_empty(), "{:?}", d.calls());
}

#[test]
fn file_under_one_per_pr_puts_the_set_into_one_issue_and_check_passes() {
    if skip() {
        return;
    }
    // Surrounding whitespace is trimmed, as the reading trims it.
    for how in ["one_per_pr", " one_per_pr\n"] {
        let d = Drive::new();
        d.set(&["naming-1", "docs-2", "style-3"]);
        let o = d.file(&["--minor-issues", how], &[]);
        assert_eq!(o.status.code(), Some(0), "{how:?}: {}", show(&o));
        assert_eq!(d.creates(), 1, "{how:?}: {:?}", d.calls());
        let body = d.issue(101)["body"].as_str().unwrap().to_owned();
        assert_eq!(
            item_ids(&body),
            vec!["naming-1", "docs-2", "style-3"],
            "{how:?}"
        );
        assert_eq!(body.matches(MARKER).count(), 1);
        assert_eq!(
            d.tsv_rows(),
            vec![
                vec!["naming-1", "101", "#3564", "7"],
                vec!["docs-2", "101", "#3564", "7"],
                vec!["style-3", "101", "#3564", "7"],
            ],
            "{how:?}"
        );
        let c = d.check();
        assert_eq!(c.status.code(), Some(0), "{how:?}: {}", show(&c));
        assert_eq!(stdout(&c).trim(), "followups-ok 3");
        // A finding collected later joins the same issue.
        d.set(&["naming-1", "docs-2", "style-3", "perf-4"]);
        let o = d.file(&["--minor-issues", "one_per_pr"], &[]);
        assert_eq!(o.status.code(), Some(0), "{how:?}: {}", show(&o));
        assert_eq!(d.creates(), 1, "{how:?}");
        assert_eq!(d.patches().len(), 1, "{how:?}");
        assert_eq!(item_ids(d.issue(101)["body"].as_str().unwrap()).len(), 4);
        assert_eq!(d.tsv_rows()[3], vec!["perf-4", "101", "#3564", "7"]);
        assert_eq!(d.check().status.code(), Some(0));
        d.assert_rest_only();
    }
}

#[test]
fn file_under_each_an_empty_or_an_absent_value_files_one_issue_per_finding() {
    if skip() {
        return;
    }
    for value in [Some("each"), Some(""), Some("  "), None] {
        let d = Drive::new();
        d.set(&["naming-1", "docs-2", "style-3"]);
        let o = match value {
            Some(v) => d.file(&["--minor-issues", v], &[]),
            None => d.file(&[], &[]),
        };
        assert_eq!(o.status.code(), Some(0), "{value:?}: {}", show(&o));
        assert_eq!(d.creates(), 3, "{value:?}");
        assert!(d.patches().is_empty());
        let issues: Vec<String> = d.tsv_rows().into_iter().map(|r| r[1].clone()).collect();
        assert_eq!(issues, vec!["101", "102", "103"], "{value:?}");
        assert!(
            !d.calls()
                .iter()
                .any(|c| c.first().map(String::as_str) == Some("api"))
        );
    }
}

#[test]
fn file_with_an_unknown_value_runs_as_each_and_reports_it() {
    if skip() {
        return;
    }
    for value in ["ONE_PER_PR", "grouped"] {
        let d = Drive::new();
        d.set(&["naming-1", "docs-2", "style-3"]);
        let o = d.file(&["--minor-issues", value], &[]);
        assert_eq!(o.status.code(), Some(0), "{value}: {}", show(&o));
        assert_eq!(d.creates(), 3, "{value}");
        let err = String::from_utf8_lossy(&o.stderr);
        assert!(
            err.lines()
                .any(|l| l.starts_with("ERROR: autodrive_minor_issues") && l.contains(value)),
            "{value}: {err}"
        );
    }
}

#[test]
fn group_needs_a_repository_a_pull_request_and_a_findings_file() {
    let d = Drive::new();
    let f = d.findings("round-1.jsonl", &THREE);
    let f = f.to_str().unwrap();
    for args in [
        vec!["group", "--pr", PR, "--findings", f],
        vec!["group", "--repo", "o/r", "--findings", f],
        vec!["group", "--repo", "o/r", "--pr", PR],
        vec!["group", "--repo", "not a repo", "--pr", PR, "--findings", f],
        vec![
            "group",
            "--repo",
            "o/r",
            "--pr",
            PR,
            "--findings",
            f,
            "--state-dir",
            "/x",
        ],
    ] {
        let o = d.tool(&args, &[]);
        assert_eq!(o.status.code(), Some(2), "{args:?}\n{}", show(&o));
    }
    assert!(d.calls().is_empty());
}

/// `autodrive_crusty_finalize.sh` files the Crusty round's minor findings
/// through `file`, and passes the recipe's `autodrive_minor_issues` on: under
/// `one_per_pr` one issue is created for the three findings; with the value
/// unset each finding is its own issue.
#[test]
fn the_crusty_finaliser_passes_the_minor_issues_setting_on() {
    if skip() {
        return;
    }
    for (value, creates) in [(Some("one_per_pr"), 1), (None, 3)] {
        let d = Drive::new();
        let sha = "a".repeat(40);
        let rec = format!(
            "{{\"crusty_verdict\":\"MINOR_ONLY\",\"concern_count\":3,\"commits_this_round\":0,\"head_sha\":\"{sha}\",\"reviewed_head_sha\":\"{sha}\",\"round_label\":\"round-1\",\"test_signal\":\"\",\"ci_signal\":\"\"}}\n"
        );
        let record = d.state.join("crusty-round-1.json");
        private_file(&record, &rec);
        private_file(&d.state.join("crusty-latest.json"), &rec);
        let hash = amplihack_git::command_in(&d.state)
            .args(["hash-object", "--no-filters"])
            .arg(&record)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(hash.status.success(), "{}", show(&hash));
        let hash = String::from_utf8(hash.stdout).unwrap();
        private_file(
            &d.state.join("crusty-records.tsv"),
            &format!("round-1\tcrusty-round-1.json\t{}\n", hash.trim()),
        );
        let minor: String = ["naming-1", "docs-2", "style-3"]
            .iter()
            .map(|id| {
                format!(
                    "{}\n",
                    json!({"id": id, "summary": format!("Tidy {id}"), "evidence": "a.rs line 2"})
                )
            })
            .collect();
        private_file(&d.state.join("crusty-round-1.json.minor"), &minor);
        let task = d.tmp.path().join("task.txt");
        private_file(&task, "Implement the thing");

        let path = std::env::join_paths(std::iter::once(d.bin.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))
        .unwrap();
        let mut c = crate::isolated_amplihack::isolated("bash");
        c.arg(tools_dir().join("autodrive_crusty_finalize.sh"))
            .arg(&d.state)
            .arg(PR)
            .arg("3564")
            .arg(&task)
            .current_dir(d.tmp.path())
            .env("HOME", &d.home)
            .env("PATH", path)
            .env("FAKE_LOG", &d.log)
            .env("TMPDIR", &d.tmpdir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env_remove("RECIPE_VAR_autodrive_minor_issues")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(v) = value {
            c.env("RECIPE_VAR_autodrive_minor_issues", v);
        }
        let o = c.output().expect("run autodrive_crusty_finalize.sh");
        assert_eq!(o.status.code(), Some(0), "{value:?}: {}", show(&o));
        assert_eq!(d.creates(), creates, "{value:?}: {:?}", d.calls());
        assert_eq!(d.tsv_rows().len(), 3, "{value:?}");
        d.assert_rest_only();
    }
}

/// Issue #2481: an Enterprise Managed User owner holds `_`.
#[test]
fn an_owner_with_an_underscore_is_accepted() {
    if skip() {
        return;
    }
    for how in ["each", "one_per_pr"] {
        let d = Drive::new();
        d.set(&["naming-1"]);
        let o = d.file(&["--minor-issues", how], &[("FAKE_REPO", "mona_acme/r")]);
        assert_eq!(o.status.code(), Some(0), "{how}: {}", show(&o));
        assert_eq!(d.creates(), 1, "{how}: {:?}", d.calls());
    }
}

/// Issue #2481: an Enterprise Managed User login holds `_`, as the owner does.
#[test]
fn the_crusty_verdict_is_posted_by_a_login_with_an_underscore() {
    if skip() {
        return;
    }
    let d = Drive::new();
    crate::support::exec_stub::write_executable(
        &d.bin.join("gh"),
        r#"#!/usr/bin/env bash
case "$*" in
  "api user") echo '{"login":"mona_acme"}' ;;
  "api "*) echo '[]' ;;
  "pr comment "*) cat >/dev/null; echo "https://github.com/o/r/pull/7#issuecomment-1" ;;
  *) exit 1 ;;
esac
"#,
        0o755,
    );
    for args in [
        &["init", "-q"][..],
        &["remote", "add", "origin", "https://github.com/o/r.git"],
    ] {
        let o = amplihack_git::command_in(d.tmp.path())
            .args(args)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", show(&o));
    }
    let path = std::env::join_paths(std::iter::once(d.bin.clone()).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))
    .unwrap();
    let sha = "a".repeat(40);
    let review = json!({"crusty_verdict": "CLEAN", "reviewed_head_sha": sha, "concerns": []});
    let o = crate::isolated_amplihack::isolated("bash")
        .arg(tools_dir().join("autodrive_crusty_post_verdict.sh"))
        .current_dir(d.tmp.path())
        .env("HOME", &d.home)
        .env("PATH", path)
        .env("TMPDIR", &d.tmpdir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "AMPLIHACK_BIN",
            crate::support::amplihack_bin::amplihack_bin(),
        )
        .env("RECIPE_VAR_crusty_review", review.to_string())
        .env("RECIPE_VAR_crusty_verdict", "\"CLEAN\"")
        .env("RECIPE_VAR_crusty_round_context", r#"{"pr":7}"#)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(out.contains(r#""verdict_posted":"true""#), "{}", show(&o));
}
