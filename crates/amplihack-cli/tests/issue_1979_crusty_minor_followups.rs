//! Issue #1979: a crusty verdict with only minor findings ends the crusty
//! loop, and each minor finding is filed as a follow-up issue before READY.
//!
//! The contract is `docs/reference/auto-drive-to-merge.md`, section "Minor
//! findings end the crusty loop (#1979)":
//!
//! ```text
//! autodrive_followups.sh classify --record FILE --state-dir DIR   (concerns on stdin)
//!     -> "MINOR_ONLY" or nothing; writes <record>.minor and empties <record>.findings
//! autodrive_followups.sh collect  --state-dir DIR
//!     -> appends the terminal round's <record>.minor to followups.jsonl
//! autodrive_followups.sh file     --state-dir DIR --pr N [--task-id ID] [--task-text-file F]
//!     -> one `gh issue create` per id without a row in followups.tsv
//! autodrive_followups.sh check    --state-dir DIR --pr N
//!     -> "followups-ok <count>" (exit 0), or the failing token on stdout (exit 1)
//! ```
//!
//! Layers:
//!
//! 1. The tool, run directly with a fake `gh` (no network) and scratch under
//!    `$TMPDIR` only.
//! 2. The real recipe step bodies (crusty-round step-03 and step-06,
//!    crusty-loop step-03, merge-loop step-02b), extracted from the YAML and
//!    run in bash with a fake `amplihack` and the fake `gh`.
//! 3. `autodrive_crusty_final` accepting a `MINOR_ONLY` terminal record.
//! 4. Static guards: shared rules file, budgets, wording, wiring.
//!
//! The loop helper (`--also-clean-token`) and the merge gate are exercised
//! by `amplifier-bundle/recipes/tests/test-auto-drive-to-merge.sh`, which
//! cargo runs through `run_auto_drive_contract_shell_test`.
//!
//! Every behavioural test skips, with a note, when `jq` is not installed.

use std::ffi::OsStr;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Output, Stdio};

use serde_json::{Value, json};

use crate::support::auto_drive_light::{
    FAKE_AMPLIHACK, jq_available, private_dir, private_file, read, show, stderr, stdout,
    step_command, tools_dir,
};

const TOOL: &str = "autodrive_followups.sh";
const RULES: &str = "autodrive_finding_rules.sh";
const FILE_TOOL: &str = "autodrive_followups_file.sh";
const PR: &str = "7";
const ZW: char = '\u{200b}';

fn skip() -> bool {
    if !jq_available() {
        eprintln!("skip: `jq` not available on PATH");
        return true;
    }
    false
}

/// A fake `gh`. Each call appends its argv (joined by U+001F) to
/// `$FAKE_LOG/gh.log`, and copies a `--body-file` to `$FAKE_LOG/body-<n>.md`.
///
/// - `pr view`      `{"number":7,"url":$FAKE_GH_PR_URL,"body":$FAKE_GH_PR_BODY}`,
///   with `--jq` applied by the real `jq`.
/// - `issue create` prints `https://github.com/o/r/issues/<101, 102, ...>`.
///   `$FAKE_GH_CREATE_EXIT` makes every create fail with that code;
///   `$FAKE_GH_CREATE_OK` lets only that many creates succeed first.
/// - `issue comment` prints a comment URL and copies its `--body-file` to
///   `$FAKE_LOG/comment-<n>.md`; `$FAKE_GH_COMMENT_EXIT` makes it fail.
/// - `label create` fails with gh's own message and `$FAKE_GH_LABEL_EXIT` as
///   the code when that is set (a label the token cannot make); else exit 0.
/// - anything else  nothing, exit 0.
const FAKE_GH: &str = r#"#!/usr/bin/env bash
set -u
log="${FAKE_LOG:?}"
n=$(( $(wc -l < "$log/gh.log" 2>/dev/null || echo 0) + 1 ))
( IFS=$'\x1f'; printf '%s\n' "$*" ) >> "$log/gh.log"
args=("$@"); jqf=""
for ((i=0; i<${#args[@]}; i++)); do
  case "${args[$i]}" in
    --jq|-q) jqf="${args[$((i+1))]:-}" ;;
    --body-file) [ "${1:-} ${2:-}" = "issue comment" ] && kind=comment || kind=body
      cp -- "${args[$((i+1))]}" "$log/$kind-$n.md" 2>/dev/null ;;
  esac
done
emit() { if [ -n "$jqf" ]; then printf '%s' "$1" | jq -r "$jqf"; else printf '%s\n' "$1"; fi; }
case "${1:-} ${2:-}" in
  "pr view")
    jq -cn --arg u "${FAKE_GH_PR_URL-https://github.com/o/r/pull/7}" --arg b "${FAKE_GH_PR_BODY:-}" \
      '{number:7,url:$u,body:$b}' > "$log/pr.json"
    emit "$(cat "$log/pr.json")" ;;
  "issue create")
    made=$(grep -c . "$log/created" 2>/dev/null || true); made=${made:-0}
    if [ -n "${FAKE_GH_CREATE_EXIT:-}" ] || { [ -n "${FAKE_GH_CREATE_OK:-}" ] && [ "$made" -ge "$FAKE_GH_CREATE_OK" ]; }; then
      echo "HTTP 403: You have exceeded a secondary rate limit" >&2
      exit "${FAKE_GH_CREATE_EXIT:-1}"
    fi
    echo x >> "$log/created"
    printf 'https://github.com/o/r/issues/%s\n' "$((101 + made))" ;;
  "label create")
    [ -z "${FAKE_GH_LABEL_EXIT:-}" ] || { echo "HTTP 403: Resource not accessible by integration" >&2; exit "$FAKE_GH_LABEL_EXIT"; } ;;
  "issue comment")
    [ -z "${FAKE_GH_COMMENT_EXIT:-}" ] || { echo "HTTP 410: Issue is locked" >&2; exit "$FAKE_GH_COMMENT_EXIT"; }
    printf 'https://github.com/o/r/issues/%s#issuecomment-1\n' "${3:-0}" ;;
esac
exit 0
"#;

/// A scratch drive: a private state dir, a private TMPDIR, the fakes.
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
        // tempfile honours $TMPDIR; no literal /tmp path (#1978).
        let tmp = tempfile::Builder::new()
            .prefix("issue-1979-")
            .tempdir()
            .unwrap();
        let state = tmp.path().join("state");
        private_dir(&state);
        let tmpdir = tmp.path().join("private-tmp");
        private_dir(&tmpdir);
        let home = tmp.path().join("home");
        std::fs::create_dir_all(&home).unwrap();
        let bin = tmp.path().join("fake-bin");
        let log = tmp.path().join("fake-log");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::create_dir_all(&log).unwrap();
        crate::support::exec_stub::write_executable(&bin.join("gh"), FAKE_GH, 0o755);
        crate::support::exec_stub::write_executable(&bin.join("amplihack"), FAKE_AMPLIHACK, 0o755);
        Drive {
            tmp,
            state,
            tmpdir,
            home,
            bin,
            log,
        }
    }

    fn p(&self, name: &str) -> PathBuf {
        self.state.join(name)
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.p(name)).unwrap_or_default()
    }

    fn path_env(&self) -> std::ffi::OsString {
        std::env::join_paths(
            std::iter::once(self.bin.clone()).chain(std::env::split_paths(
                &std::env::var_os("PATH").unwrap_or_default(),
            )),
        )
        .unwrap()
    }

    /// Runs `bash -c script` (or `bash args...`) isolated, fakes first on PATH.
    fn bash(
        &self,
        script: Option<&str>,
        args: &[&OsStr],
        env: &[(&str, &OsStr)],
        stdin: &str,
    ) -> Output {
        use std::io::Write;
        let mut c = crate::isolated_amplihack::isolated("bash");
        if let Some(s) = script {
            c.arg("-c").arg(s).arg("bash");
        }
        c.args(args)
            .current_dir(self.tmp.path())
            .env("HOME", &self.home)
            .env("PATH", self.path_env())
            .env("FAKE_LOG", &self.log)
            .env("TMPDIR", &self.tmpdir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("AMPLIHACK_CLAUDE_PROFILE_ROOT")
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
            .env_remove("BASH_ENV")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in env {
            c.env(k, v);
        }
        let mut child = c.spawn().expect("spawn bash");
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).ok();
        child.wait_with_output().expect("wait for bash")
    }

    fn tool(&self, args: &[&str], env: &[(&str, &str)], stdin: &str) -> Output {
        let t = tools_dir().join(TOOL);
        let mut argv: Vec<&OsStr> = vec![t.as_os_str()];
        argv.extend(args.iter().map(OsStr::new));
        let env: Vec<(&str, &OsStr)> = env.iter().map(|(k, v)| (*k, OsStr::new(*v))).collect();
        self.bash(None, &argv, &env, stdin)
    }

    fn record(&self, n: u32) -> PathBuf {
        self.p(&format!("crusty-round-{n}.json"))
    }

    fn classify(&self, n: u32, concerns: &str) -> Output {
        let rec = self.record(n);
        let st = self.state.clone();
        self.tool(
            &[
                "classify",
                "--record",
                rec.to_str().unwrap(),
                "--state-dir",
                st.to_str().unwrap(),
            ],
            &[],
            concerns,
        )
    }

    fn collect(&self) -> Output {
        let st = self.state.clone();
        self.tool(&["collect", "--state-dir", st.to_str().unwrap()], &[], "")
    }

    fn file(&self, extra: &[&str], env: &[(&str, &str)]) -> Output {
        let st = self.state.clone();
        let mut a = vec!["file", "--state-dir", st.to_str().unwrap(), "--pr", PR];
        a.extend_from_slice(extra);
        // Borrow-safe copy of the argument list.
        let a: Vec<String> = a.into_iter().map(String::from).collect();
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        self.tool(&a, env, "")
    }

    fn check(&self) -> Output {
        self.check_as("check")
    }

    /// `check` or `gate`: the same arguments, a different output.
    fn check_as(&self, cmd: &str) -> Output {
        let st = self.state.clone();
        self.tool(
            &[cmd, "--state-dir", st.to_str().unwrap(), "--pr", PR],
            &[],
            "",
        )
    }

    fn gh_calls(&self) -> Vec<Vec<String>> {
        std::fs::read_to_string(self.log.join("gh.log"))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('\u{1f}').map(String::from).collect())
            .collect()
    }

    fn creates(&self) -> Vec<Vec<String>> {
        self.gh_calls()
            .into_iter()
            .filter(|c| {
                c.first().map(String::as_str) == Some("issue")
                    && c.get(1).map(String::as_str) == Some("create")
            })
            .collect()
    }

    fn bodies(&self) -> Vec<String> {
        self.saved("body-")
    }

    /// The bodies of `gh issue comment` calls, in call order.
    fn comment_bodies(&self) -> Vec<String> {
        self.saved("comment-")
    }

    fn comments(&self) -> Vec<Vec<String>> {
        self.gh_calls()
            .into_iter()
            .filter(|c| {
                c.first().map(String::as_str) == Some("issue")
                    && c.get(1).map(String::as_str) == Some("comment")
            })
            .collect()
    }

    fn saved(&self, prefix: &str) -> Vec<String> {
        let mut v: Vec<(usize, String)> = std::fs::read_dir(&self.log)
            .unwrap()
            .filter_map(|e| {
                let e = e.ok()?;
                let name = e.file_name().into_string().ok()?;
                let n = name
                    .strip_prefix(prefix)?
                    .strip_suffix(".md")?
                    .parse()
                    .ok()?;
                Some((n, std::fs::read_to_string(e.path()).ok()?))
            })
            .collect();
        v.sort();
        v.into_iter().map(|(_, b)| b).collect()
    }

    fn tsv_rows(&self) -> Vec<Vec<String>> {
        self.read("followups.tsv")
            .lines()
            .filter(|l| !l.is_empty())
            .map(|l| l.split('\t').map(String::from).collect())
            .collect()
    }

    /// What autodrive_loop.sh does after a round: the record, a copy in
    /// crusty-latest.json, and a manifest row with the record's blob hash.
    fn loop_writes_round(&self, n: u32, verdict: &str, count: usize) {
        let label = format!("round-{n}");
        let name = format!("crusty-round-{n}.json");
        let sha = "a".repeat(40);
        let rec = format!(
            "{{\"crusty_verdict\":\"{verdict}\",\"concern_count\":{count},\"commits_this_round\":0,\"head_sha\":\"{sha}\",\"reviewed_head_sha\":\"{sha}\",\"round_label\":\"{label}\",\"test_signal\":\"\",\"ci_signal\":\"\"}}\n"
        );
        private_file(&self.p(&name), &rec);
        private_file(&self.p("crusty-latest.json"), &rec);
        let hash = blob_hash(&self.p(&name));
        let mut manifest = self.read("crusty-records.tsv");
        manifest.push_str(&format!("{label}\t{name}\t{hash}\n"));
        private_file(&self.p("crusty-records.tsv"), &manifest);
    }

    /// A `.minor` file beside round `n`'s record.
    fn minor(&self, n: u32, findings: &[(&str, &str, &str)]) {
        let body: String = findings
            .iter()
            .map(|(id, s, e)| format!("{}\n", json!({"id": id, "summary": s, "evidence": e})))
            .collect();
        private_file(&self.p(&format!("crusty-round-{n}.json.minor")), &body);
    }

    /// The follow-up set as `collect` leaves it.
    fn set(&self, findings: &[(&str, &str, &str)]) {
        let body: String = findings
            .iter()
            .map(|(id, s, e)| format!("{}\n", json!({"id": id, "summary": s, "evidence": e})))
            .collect();
        private_file(&self.p("followups.jsonl"), &body);
    }

    /// A drive whose crusty loop ended on a MINOR_ONLY round with `findings`,
    /// collected into the set.
    fn minor_drive(&self, findings: &[(&str, &str, &str)]) {
        self.loop_writes_round(1, "MINOR_ONLY", findings.len());
        self.minor(1, findings);
        self.set(findings);
    }
}

fn blob_hash(p: &Path) -> String {
    // From the state dir, with GIT_DIR and friends scrubbed, as the loop hashes it.
    let o = amplihack_git::command_in(p.parent().expect("record has a parent"))
        .args(["hash-object", "--no-filters"])
        .arg(p)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git hash-object");
    assert!(o.status.success());
    String::from_utf8_lossy(&o.stdout).trim().to_string()
}

fn concern(id: &str, severity: &str, summary: &str) -> Value {
    json!({"id": id, "severity": severity, "summary": summary, "evidence": format!("{id}.rs line 1")})
}

fn lines_of(s: &str) -> Vec<Value> {
    s.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("not JSON: {l}: {e}")))
        .collect()
}

fn two_minor() -> Value {
    json!([
        concern("naming-1", "minor", "Rename tmp_rec to record_copy"),
        concern("docs-typo-2", "minor", "Fix a typo in the header comment"),
    ])
}

/// Asserts classify did not decide MINOR_ONLY: empty stdout, no `.minor`.
fn assert_not_minor(d: &Drive, o: &Output, why: &str) {
    assert!(
        stdout(o).trim().is_empty(),
        "{why}: stdout must be empty\n{}",
        show(o)
    );
    assert!(
        !d.p("crusty-round-1.json.minor").exists(),
        "{why}: no .minor file may be written\n{}",
        show(o)
    );
}

// ===========================================================================
// 1. classify
// ===========================================================================

#[test]
fn classify_all_minor_prints_minor_only_and_writes_minor_file() {
    if skip() {
        return;
    }
    let d = Drive::new();
    // step-03 has already written the ids; classify must empty the file.
    private_file(
        &d.p("crusty-round-1.json.findings"),
        "naming-1\ndocs-typo-2\n",
    );
    let o = d.classify(1, &two_minor().to_string());
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
    let rows = lines_of(&d.read("crusty-round-1.json.minor"));
    assert_eq!(rows.len(), 2, "one line per finding");
    assert_eq!(rows[0]["id"], "naming-1");
    assert_eq!(rows[0]["summary"], "Rename tmp_rec to record_copy");
    assert_eq!(rows[1]["id"], "docs-typo-2");
    assert!(rows[0].get("evidence").is_some());
    assert_eq!(
        d.read("crusty-round-1.json.findings"),
        "",
        "the .findings file is emptied so minor ids never reach resolved-concerns.txt"
    );
    let mode = std::fs::metadata(d.p("crusty-round-1.json.minor"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, ".minor is private (umask 077): {mode:o}");
}

#[test]
fn classify_any_major_or_blocking_finding_is_not_minor_only() {
    if skip() {
        return;
    }
    for other in ["major", "blocking"] {
        let d = Drive::new();
        let c = json!([
            concern("naming-1", "minor", "Rename x"),
            concern("bug-2", other, "Wrong result")
        ]);
        let o = d.classify(1, &c.to_string());
        assert_not_minor(&d, &o, &format!("[minor, {other}]"));
    }
}

#[test]
fn classify_unknown_missing_or_miscased_severity_counts_as_major() {
    if skip() {
        return;
    }
    let cases = [
        json!([{"id": "a-1", "severity": "nit", "summary": "s", "evidence": "e"}]),
        json!([{"id": "a-1", "severity": "low", "summary": "s", "evidence": "e"}]),
        json!([{"id": "a-1", "severity": "Minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "a-1", "severity": "", "summary": "s", "evidence": "e"}]),
        json!([{"id": "a-1", "summary": "s", "evidence": "e"}]),
        json!([{"id": "a-1", "severity": null, "summary": "s", "evidence": "e"}]),
    ];
    for c in cases {
        let d = Drive::new();
        let o = d.classify(1, &c.to_string());
        assert_not_minor(&d, &o, &format!("severity case {c}"));
    }
}

#[test]
fn classify_fails_closed_on_bad_input() {
    if skip() {
        return;
    }
    for input in [
        "[]",
        "",
        "not json",
        "{\"id\":\"a\",\"severity\":\"minor\"}",
        "[\"minor\"]",
        "[1]",
        "[{\"id\":\"a\",\"severity\":\"minor\"}",
    ] {
        let d = Drive::new();
        let o = d.classify(1, input);
        assert_not_minor(&d, &o, &format!("input {input:?}"));
    }
}

#[test]
fn classify_multiple_json_values_on_stdin_is_not_minor_only() {
    if skip() {
        return;
    }
    let minor = json!([concern("naming-1", "minor", "Rename x")]);
    let blocking = json!([concern("bug-2", "blocking", "Crash on start")]);
    for input in [
        format!("{minor} {blocking}"),
        format!("{minor}\n{blocking}"),
        format!("{minor} {minor}"),
        format!("{minor} 1"),
    ] {
        let d = Drive::new();
        private_file(&d.p("crusty-round-1.json.findings"), "naming-1\nbug-2\n");
        let o = d.classify(1, &input);
        assert_not_minor(&d, &o, &format!("input {input:?}"));
        assert_eq!(
            d.read("crusty-round-1.json.findings"),
            "naming-1\nbug-2\n",
            ".findings is left as step-03 wrote it\n{}",
            show(&o)
        );
    }
}

#[test]
fn classify_invalid_json_logs_jq_error_and_stays_concerns() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let o = d.classify(1, "[{\"id\":\"a\",\"severity\":\"minor\"}");
    assert_not_minor(&d, &o, "invalid JSON");
    let err = stderr(&o);
    assert!(
        err.contains("ERROR: classify: the concerns could not be read (jq rc=")
            && err.contains("the verdict stays CONCERNS"),
        "the jq failure is logged, not hidden\n{}",
        show(&o)
    );
    assert!(
        !err.contains("not every concern is a new minor finding"),
        "a jq failure is not reported as a CONCERNS decision\n{}",
        show(&o)
    );
}

#[test]
fn classify_rejects_unsafe_ids() {
    if skip() {
        return;
    }
    let long = "a".repeat(65);
    for id in [
        "has space",
        "semi;colon",
        "",
        "../up",
        long.as_str(),
        "$(id)",
    ] {
        let d = Drive::new();
        let o = d.classify(1, &json!([concern(id, "minor", "Rename x")]).to_string());
        assert_not_minor(&d, &o, &format!("id {id:?}"));
    }
    // 64 characters is still a valid id.
    let d = Drive::new();
    let ok = "b".repeat(64);
    let o = d.classify(1, &json!([concern(&ok, "minor", "Rename x")]).to_string());
    assert_eq!(
        stdout(&o).trim(),
        "MINOR_ONLY",
        "a 64-character id is valid\n{}",
        show(&o)
    );
}

#[test]
fn classify_rejects_minor_findings_with_security_keywords() {
    if skip() {
        return;
    }
    let cases = [
        // id keywords
        json!([{"id": "token-leak", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "auth-1", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "sec-3", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "auth_bypass", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "perm.check", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "creds-in-log", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "CVE-2026-1234", "severity": "minor", "summary": "s", "evidence": "e"}]),
        json!([{"id": "stored-xss", "severity": "minor", "summary": "s", "evidence": "e"}]),
        // summary words
        json!([{"id": "n-1", "severity": "minor", "summary": "Logs the password on failure", "evidence": "e"}]),
        json!([{"id": "n-1", "severity": "minor", "summary": "Possible command injection", "evidence": "e"}]),
        // evidence words
        json!([{"id": "n-1", "severity": "minor", "summary": "Rename", "evidence": "credentials file is read twice"}]),
        json!([{"id": "n-1", "severity": "minor", "summary": "Rename", "evidence": "path traversal in join"}]),
    ];
    for c in cases {
        let d = Drive::new();
        let o = d.classify(1, &c.to_string());
        assert_not_minor(&d, &o, &format!("security case {c}"));
    }
    // Whole words only: "second" and "author" are not security words.
    let d = Drive::new();
    let c = json!([{"id": "n-1", "severity": "minor", "summary": "The second author line", "evidence": "e"}]);
    let o = d.classify(1, &c.to_string());
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
}

#[test]
fn classify_keeps_ids_that_only_contain_keyword_letters_minor() {
    if skip() {
        return;
    }
    // Ids are read as words, split on "-", "_" and ".", like summary and
    // evidence. Ids from past crusty rounds that only contain the letters of a
    // keyword ("section", "author", "second", "permitted") stay minor; with a
    // substring match they would each have sent the round back to a fix cycle.
    for id in [
        "pr-body-testing-section-stale",
        "head-commit-wrong-author-identity",
        "test-f-one-second-timing-margin",
        "drive_commit_writes_outside_permitted_scope",
        "interim.saves.permanently.unreplayable",
    ] {
        let d = Drive::new();
        let o = d.classify(1, &json!([concern(id, "minor", "Rename x")]).to_string());
        assert_eq!(
            stdout(&o).trim(),
            "MINOR_ONLY",
            "id {id:?} is not a security id\n{}",
            show(&o)
        );
    }
}

#[test]
fn light_mode_uses_the_whole_word_id_rule() {
    // Issue #1982: auto-drive-light has no id rule, and no round tool, of its
    // own. Its rounds are classified by `classify`, which reads ids as whole
    // words, so an id such as `section-1` is minor in light mode as it is in
    // the crusty loop.
    assert!(
        !std::path::Path::new(&format!(
            "{}/../../amplifier-bundle/tools/autodrive_light_round.sh",
            env!("CARGO_MANIFEST_DIR")
        ))
        .exists(),
        "the light round tool is gone; classify decides"
    );
    let rules = read(&format!("amplifier-bundle/tools/{RULES}"));
    assert!(
        !rules
            .lines()
            .any(|l| l.trim_start().starts_with("KEYWORDS=")),
        "{RULES} no longer defines the substring KEYWORDS list"
    );
    let followups = read(&format!("amplifier-bundle/tools/{TOOL}"));
    assert!(
        followups.contains(r#"--arg kw "$ID_KEYWORDS""#),
        "{TOOL} passes ID_KEYWORDS"
    );
    if skip() {
        return;
    }
    for id in ["section-1", "pr-body-testing-section"] {
        let d = Drive::new();
        let o = d.classify(1, &json!([concern(id, "minor", "Rename x")]).to_string());
        assert_eq!(
            stdout(&o).trim(),
            "MINOR_ONLY",
            "id {id:?} is minor under the one id rule\n{}",
            show(&o)
        );
    }
}

#[test]
fn classify_blocks_only_ids_previously_seen_as_major() {
    if skip() {
        return;
    }
    // Round 1: a minor finding next to a major one. Its severities are kept.
    let d = Drive::new();
    private_file(&d.p("crusty-round-1.json.findings"), "naming-1\nbug-2\n");
    let r1 = json!([
        concern("naming-1", "minor", "Rename x"),
        concern("bug-2", "major", "Wrong result")
    ]);
    let o = d.classify(1, &r1.to_string());
    assert!(stdout(&o).trim().is_empty(), "{}", show(&o));
    assert_eq!(
        d.read("crusty-round-1.json.severity"),
        "naming-1\tminor\nbug-2\tmajor\n",
        "{}",
        show(&o)
    );

    // Round 2: the minor finding recurs as minor and nothing else is raised.
    // Decision 17.104 makes no exception for a finding raised before.
    let o = d.classify(
        2,
        &json!([concern("naming-1", "minor", "Rename x")]).to_string(),
    );
    assert_eq!(
        stdout(&o).trim(),
        "MINOR_ONLY",
        "a minor finding recurring as minor still ends the loop\n{}",
        show(&o)
    );

    // Round 3: the major finding comes back downgraded to minor.
    let o = d.classify(
        3,
        &json!([concern("bug-2", "minor", "Wrong result")]).to_string(),
    );
    assert!(
        stdout(&o).trim().is_empty(),
        "a finding once major cannot leave the loop as minor\n{}",
        show(&o)
    );
    assert!(!d.p("crusty-round-3.json.minor").exists());
}

#[test]
fn classify_reads_unknown_severity_history_as_major() {
    if skip() {
        return;
    }
    // A .findings with no .severity beside it: classify never ran there.
    let d = Drive::new();
    private_file(&d.p("crusty-round-1.json.findings"), "naming-1\n");
    let o = d.classify(
        2,
        &json!([concern("naming-1", "minor", "Rename x")]).to_string(),
    );
    assert!(
        stdout(&o).trim().is_empty(),
        "an id with no recorded severity is read as major\n{}",
        show(&o)
    );

    // A resolved id that no .severity file names.
    let d = Drive::new();
    private_file(&d.p("resolved-concerns.txt"), "naming-1\n");
    let o = d.classify(
        2,
        &json!([concern("naming-1", "minor", "Rename x")]).to_string(),
    );
    assert!(stdout(&o).trim().is_empty(), "{}", show(&o));

    // A resolved id whose recorded severity was minor does not block.
    let d = Drive::new();
    private_file(&d.p("resolved-concerns.txt"), "naming-1\n");
    private_file(&d.p("crusty-round-1.json.findings"), "");
    private_file(&d.p("crusty-round-1.json.severity"), "naming-1\tminor\n");
    let o = d.classify(
        2,
        &json!([concern("naming-1", "minor", "Rename x")]).to_string(),
    );
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
}

#[test]
fn classify_writes_no_severity_file_for_unreadable_concerns() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let o = d.classify(1, "not json");
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert!(
        !d.p("crusty-round-1.json.severity").exists(),
        "no severity file, so a later round reads this round's ids as major"
    );
}

#[test]
fn classify_refuses_a_state_dir_that_is_not_private() {
    if skip() {
        return;
    }
    let d = Drive::new();
    std::fs::set_permissions(&d.state, std::fs::Permissions::from_mode(0o777)).unwrap();
    let o = d.classify(1, &two_minor().to_string());
    std::fs::set_permissions(&d.state, std::fs::Permissions::from_mode(0o700)).unwrap();
    assert_not_minor(&d, &o, "world-writable state dir");
}

/// #2915: the summary becomes the issue title, so it is kept to GitHub's 256
/// title characters; evidence at 1000.
#[test]
fn classify_clips_summary_to_256_and_evidence_to_1000_characters() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let long = "x".repeat(1500);
    let c = json!([{"id": "n-1", "severity": "minor", "summary": long, "evidence": long}]);
    let o = d.classify(1, &c.to_string());
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
    let row = &lines_of(&d.read("crusty-round-1.json.minor"))[0];
    assert_eq!(row["summary"].as_str().unwrap().chars().count(), 256);
    assert_eq!(row["evidence"].as_str().unwrap().chars().count(), 1000);

    // An early space and a long run after it: the cut falls inside the run.
    let run = format!("run.log:12 {}", "x".repeat(1600));
    let c = json!([{"id": "n-2", "severity": "minor", "summary": "s", "evidence": run}]);
    let o = d.classify(2, &c.to_string());
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
    let row = &lines_of(&d.read("crusty-round-2.json.minor"))[0];
    assert_eq!(row["evidence"].as_str().unwrap().chars().count(), 1000);
}

/// #2915: a summary over 256 characters is stored as its longest run of whole
/// words, so the title made from it ends on a whole word.
#[test]
fn classify_keeps_a_long_summary_to_whole_words() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let long = "plain words ".repeat(30);
    let long = long.trim_end();
    let c = json!([{"id": "n-1", "severity": "minor", "summary": long, "evidence": "e"}]);
    let o = d.classify(1, &c.to_string());
    assert_eq!(stdout(&o).trim(), "MINOR_ONLY", "{}", show(&o));
    let row = &lines_of(&d.read("crusty-round-1.json.minor"))[0];
    let kept = row["summary"].as_str().unwrap();
    assert!(
        kept.chars().count() <= 256 && kept.chars().count() > 200,
        "{kept:?}"
    );
    assert!(long.starts_with(kept), "{kept:?}");
    assert_eq!(
        &long[kept.len()..kept.len() + 1],
        " ",
        "cut at a space: {kept:?}"
    );
}

/// #2915: the summary is filed up to 256 characters, so the minor check reads
/// all of it; a security word past character 200 keeps the round CONCERNS.
#[test]
fn classify_scans_the_whole_summary_that_is_filed() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = format!("{} and the token is printed", "word ".repeat(44));
    assert!(summary.find("token").unwrap() > 200 && summary.chars().count() <= 256);
    let c = json!([{"id": "n-1", "severity": "minor", "summary": summary, "evidence": "e"}]);
    let o = d.classify(1, &c.to_string());
    assert_not_minor(&d, &o, "a security word after character 200 of the summary");
}

#[test]
fn bad_arguments_exit_2() {
    let d = Drive::new();
    for args in [
        vec![],
        vec!["nonsense"],
        vec!["check"],
        vec!["file", "--pr", "7"],
        vec!["check", "--state-dir"],
    ] {
        let o = d.tool(&args, &[], "");
        assert_eq!(o.status.code(), Some(2), "args {args:?}\n{}", show(&o));
    }
}

// ===========================================================================
// 2. collect
// ===========================================================================

#[test]
fn collect_reads_only_the_terminal_round() {
    if skip() {
        return;
    }
    let d = Drive::new();
    // Round 1 was minor-only with old-1, which round 2 no longer reports.
    d.loop_writes_round(1, "MINOR_ONLY", 1);
    d.minor(1, &[("old-1", "fixed later", "e")]);
    d.loop_writes_round(2, "MINOR_ONLY", 2);
    d.minor(
        2,
        &[("naming-1", "Rename", "e1"), ("docs-typo-2", "Typo", "e2")],
    );
    let o = d.collect();
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let ids: Vec<String> = lines_of(&d.read("followups.jsonl"))
        .iter()
        .map(|r| r["id"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        ids,
        vec!["naming-1", "docs-typo-2"],
        "only the round that ended the loop is filed"
    );
}

#[test]
fn collect_after_a_clean_round_adds_nothing() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "MINOR_ONLY", 1);
    d.minor(1, &[("old-1", "fixed later", "e")]);
    d.loop_writes_round(2, "CLEAN", 0);
    let o = d.collect();
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert!(
        lines_of(&d.read("followups.jsonl")).is_empty(),
        "a CLEAN end files nothing"
    );
}

#[test]
fn collect_refuses_a_record_that_no_longer_matches_the_manifest() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "MINOR_ONLY", 1);
    d.minor(1, &[("naming-1", "Rename", "e")]);
    // An agent rewrote the record after the loop hashed it.
    let forged = d
        .read("crusty-round-1.json")
        .replace("\"concern_count\":1", "\"concern_count\":2");
    private_file(&d.record(1), &forged);
    let o = d.collect();
    assert_ne!(o.status.code(), Some(0), "{}", show(&o));
    assert!(
        lines_of(&d.read("followups.jsonl")).is_empty(),
        "nothing is collected from a modified record"
    );
}

#[test]
fn collect_fails_on_a_bad_minor_line_instead_of_dropping_it() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "MINOR_ONLY", 2);
    private_file(
        &d.p("crusty-round-1.json.minor"),
        "{\"id\":\"naming-1\",\"summary\":\"s\",\"evidence\":\"e\"}\n{\"id\":\"bad id;\",\"summary\":\"s\",\"evidence\":\"e\"}\n",
    );
    let o = d.collect();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("ERROR: followup-set-invalid"),
        "{}",
        show(&o)
    );
}

#[test]
fn collect_keeps_the_first_occurrence_of_an_id() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.set(&[("naming-1", "first summary", "e")]);
    d.loop_writes_round(1, "MINOR_ONLY", 2);
    d.minor(
        1,
        &[
            ("naming-1", "second summary", "e"),
            ("docs-typo-2", "Typo", "e"),
        ],
    );
    assert_eq!(d.collect().status.code(), Some(0));
    assert_eq!(d.collect().status.code(), Some(0), "collect is repeatable");
    let rows = lines_of(&d.read("followups.jsonl"));
    assert_eq!(rows.len(), 2, "deduplicated by id: {rows:?}");
    assert_eq!(rows[0]["summary"], "first summary");
}

// ===========================================================================
// 3. file
// ===========================================================================

fn three() -> [(&'static str, &'static str, &'static str); 3] {
    [
        (
            "naming-1",
            "Rename tmp_rec to record_copy",
            "autodrive_last_round.sh line 41",
        ),
        (
            "docs-typo-2",
            "Fix a typo in the header",
            "README.md line 3",
        ),
        (
            "style-3",
            "Join two short comment lines",
            "autodrive_loop.sh line 12",
        ),
    ]
}

fn arg_after<'a>(call: &'a [String], flag: &str) -> Option<&'a str> {
    call.iter()
        .position(|a| a == flag)
        .and_then(|i| call.get(i + 1))
        .map(String::as_str)
}

#[test]
fn file_creates_one_issue_per_minor_finding_naming_the_task() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let creates = d.creates();
    assert_eq!(
        creates.len(),
        3,
        "one gh issue create per finding: {creates:?}"
    );
    for (call, (_, summary, _)) in creates.iter().zip(three()) {
        assert_eq!(
            arg_after(call, "--repo"),
            Some("o/r"),
            "explicit --repo from the PR URL: {call:?}"
        );
        let title = arg_after(call, "--title").expect("--title");
        assert_eq!(
            title, summary,
            "title is the finding in plain words, no task id: {title}"
        );
        assert!(!title.contains("#1979"), "no task id in the title: {title}");
        assert!(
            title.chars().count() <= 256,
            "title within GitHub's 256: {title}"
        );
        assert!(
            call.iter().any(|a| a == "--body-file"),
            "body goes through --body-file: {call:?}"
        );
        assert_eq!(
            arg_after(call, "--label"),
            Some("follow-up"),
            "every follow-up carries the follow-up label: {call:?}"
        );
        assert!(
            !call.iter().any(|a| a == "--assignee"),
            "no assignees: {call:?}"
        );
    }
    let bodies = d.bodies();
    assert_eq!(bodies.len(), 3);
    for (b, (id, _, _)) in bodies.iter().zip(three()) {
        assert!(b.contains("Task: #1979"), "{b}");
        assert!(
            b.contains(&format!("Finding: {id} (severity: minor)")),
            "{b}"
        );
        assert!(b.contains("PR #7"), "{b}");
        assert!(
            b.contains(&format!(
                "<!-- autodrive-followup task=#1979 finding={id} -->"
            )),
            "{b}"
        );
    }
    let rows = d.tsv_rows();
    assert_eq!(
        rows,
        vec![
            vec!["naming-1", "101", "#1979", "7"],
            vec!["docs-typo-2", "102", "#1979", "7"],
            vec!["style-3", "103", "#1979", "7"],
        ],
        "one tsv row per issue"
    );
    assert!(
        stdout(&o).contains("INFO: followup naming-1 -> #101 (task #1979, PR #7)")
            || stderr(&o).contains("INFO: followup naming-1 -> #101 (task #1979, PR #7)"),
        "{}",
        show(&o)
    );
    assert!(!d.p("followups.error").exists());
    let mode = std::fs::metadata(d.p("followups.tsv"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "followups.tsv is private: {mode:o}");
}

#[test]
fn file_rerun_files_nothing_new() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    assert_eq!(d.file(&["--task-id", "1979"], &[]).status.code(), Some(0));
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.creates().len(), 3, "a rerun makes no new create call");
    assert_eq!(d.tsv_rows().len(), 3);
}

#[test]
fn file_fails_when_gh_cannot_create_the_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_CREATE_EXIT", "1")]);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("ERROR: followup-create-failed"),
        "{}",
        show(&o)
    );
    assert_eq!(d.read("followups.error").trim(), "followup-create-failed");
    assert!(d.tsv_rows().is_empty(), "no row without an issue");
    // The echoed gh stderr is one sanitised line.
    assert!(stderr(&o).contains("secondary rate limit"), "{}", show(&o));
}

#[test]
fn file_partial_failure_then_rerun_files_only_the_rest_and_clears_the_error() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_CREATE_OK", "1")]);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(
        d.tsv_rows().len(),
        1,
        "the issue that was created keeps its row"
    );
    assert!(d.p("followups.error").exists());
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.tsv_rows().len(), 3);
    assert!(
        !d.p("followups.error").exists(),
        "a run that files every id removes followups.error"
    );
    let ok_creates = std::fs::read_to_string(d.log.join("created"))
        .unwrap()
        .lines()
        .count();
    assert_eq!(ok_creates, 3, "naming-1 was not filed twice");
}

#[test]
fn file_without_a_task_id_fails_and_files_nothing() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let task = d.tmp.path().join("task.txt");
    std::fs::write(&task, "Tidy the loop; no issue reference here.").unwrap();
    let o = d.file(
        &["--task-text-file", task.to_str().unwrap()],
        &[(
            "FAKE_GH_PR_BODY",
            "A PR body with no closing keyword. See #12.",
        )],
    );
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("ERROR: followup-task-unresolved"),
        "{}",
        show(&o)
    );
    assert_eq!(d.read("followups.error").trim(), "followup-task-unresolved");
    assert!(d.creates().is_empty(), "no issue without a task id");
}

#[test]
fn file_rejects_invalid_task_ids() {
    if skip() {
        return;
    }
    for bad in ["#0", "0", "12345678901", "  "] {
        let d = Drive::new();
        d.minor_drive(&three()[..1]);
        let o = d.file(&["--task-id", bad], &[]);
        assert_eq!(o.status.code(), Some(1), "task id {bad:?}\n{}", show(&o));
        assert!(d.creates().is_empty(), "task id {bad:?} filed an issue");
    }
}

/// Arguments, environment, task text and the task id `file` must record.
type TaskCase = (
    Vec<&'static str>,
    Vec<(&'static str, &'static str)>,
    Option<&'static str>,
    &'static str,
);

#[test]
fn file_task_id_forms_and_fallbacks() {
    if skip() {
        return;
    }
    let cases: Vec<TaskCase> = vec![
        (vec!["--task-id", "#1979"], vec![], None, "#1979"),
        (
            vec!["--task-id", "plan/17.104"],
            vec![],
            None,
            "plan/17.104",
        ),
        // PR body, second in order.
        (
            vec![],
            vec![("FAKE_GH_PR_BODY", "Summary.\n\nCloses #1979\nFixes #5")],
            None,
            "#1979",
        ),
        // Task description, third in order.
        (vec![], vec![], Some("Implement this.\nResolves #42"), "#42"),
        // plan_task_id wins over the PR body.
        (
            vec!["--task-id", "plan/x"],
            vec![("FAKE_GH_PR_BODY", "Closes #1979")],
            None,
            "plan/x",
        ),
        // PR body wins over the task text.
        (
            vec![],
            vec![("FAKE_GH_PR_BODY", "Fixes #8")],
            Some("Resolves #42"),
            "#8",
        ),
    ];
    for (args, env, task_text, want) in cases {
        let d = Drive::new();
        d.minor_drive(&three()[..1]);
        let task = d.tmp.path().join("task.txt");
        let mut a: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        if let Some(t) = task_text {
            std::fs::write(&task, t).unwrap();
            a.push("--task-text-file".into());
            a.push(task.to_str().unwrap().into());
        }
        let a: Vec<&str> = a.iter().map(String::as_str).collect();
        let o = d.file(&a, &env);
        assert_eq!(
            o.status.code(),
            Some(0),
            "case {args:?} {env:?} {task_text:?}\n{}",
            show(&o)
        );
        assert_eq!(
            d.tsv_rows()[0][2],
            want,
            "case {args:?} {env:?} {task_text:?}"
        );
        let title = arg_after(&d.creates()[0], "--title").unwrap().to_string();
        assert!(
            !title.contains(want) && !title.starts_with("Follow-up"),
            "the task id stays out of the title: {title}"
        );
        let body = &d.bodies()[0];
        assert!(
            body.contains(&format!("Task: {want}")),
            "the task id goes in the body: {body}"
        );
    }
}

#[test]
fn file_with_an_empty_set_files_nothing_and_needs_no_task() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "CLEAN", 0);
    let o = d.file(&[], &[]);
    assert_eq!(
        o.status.code(),
        Some(0),
        "a CLEAN drive needs no task id\n{}",
        show(&o)
    );
    assert!(d.creates().is_empty());
    assert!(d.tsv_rows().is_empty());
}

#[test]
fn file_passes_exit_79_through_without_retry() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_CREATE_EXIT", "79")]);
    assert_eq!(o.status.code(), Some(79), "{}", show(&o));
    assert_eq!(
        d.creates().len(),
        1,
        "exactly one create call, never retried"
    );
}

#[test]
fn file_refuses_an_unparseable_pr_url() {
    if skip() {
        return;
    }
    for url in [
        "",
        "not-a-url",
        "https://example.com/o/r/pull/7",
        "https://github.com/o/r/pull/7; rm -rf x",
        "https://github.com/o/r/issues/7",
    ] {
        let d = Drive::new();
        d.minor_drive(&three()[..1]);
        let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_PR_URL", url)]);
        assert_eq!(o.status.code(), Some(1), "url {url:?}\n{}", show(&o));
        assert!(
            stderr(&o).contains("ERROR: followup-repo-unresolved"),
            "url {url:?}\n{}",
            show(&o)
        );
        assert!(d.creates().is_empty(), "url {url:?} filed an issue");
    }
}

#[test]
fn file_body_neutralises_mentions_issue_links_and_urls() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&[(
        "naming-1",
        "Ask @octocat about #123",
        "see https://github.com/evil/repo and <script>|`x`",
    )]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let body = &d.bodies()[0];
    assert!(
        !body.contains("@octocat"),
        "mention not neutralised: {body}"
    );
    assert!(body.contains(&format!("@{ZW}octocat")), "{body}");
    assert!(!body.contains("#123"), "issue link not neutralised: {body}");
    assert!(
        !body.contains("github.com/evil"),
        "url not neutralised: {body}"
    );
    assert!(!body.contains("<script>"), "HTML not escaped: {body}");
    assert!(
        body.contains("Task: #1979"),
        "the task line is the one real link: {body}"
    );
}

#[test]
fn file_title_keeps_plain_characters_as_one_argument() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = "a & b | `c` $(touch pwned) ; echo";
    d.minor_drive(&[("naming-1", summary, "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let call = &d.creates()[0];
    let title = arg_after(call, "--title").unwrap();
    assert_eq!(title, summary, "title is plain text, one argv element");
    assert!(
        !title.contains("&amp;") && !title.contains("&#x"),
        "no HTML entities in the title: {title}"
    );
    assert!(
        !d.tmp.path().join("pwned").exists() && !d.state.join("pwned").exists(),
        "nothing was executed"
    );
}

#[test]
fn file_title_breaks_mentions_and_issue_references() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&[("naming-1", "Ask @user about #123 and GH-45", "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let title = arg_after(&d.creates()[0], "--title").unwrap().to_string();
    assert!(!title.contains("#1979"), "{title}");
    let summary = title.as_str();
    for raw in ["@user", "#1", "GH-4"] {
        assert!(!summary.contains(raw), "{raw} left unbroken: {title}");
    }
    assert!(summary.contains(&format!("GH-{ZW}45")), "{title}");
    assert!(
        !title.contains("&amp;") && !title.contains("&#x"),
        "{title}"
    );
}

// ---------------------------------------------------------------------------
// #2915: the follow-up label, whole plain-words titles, the body's context
// ---------------------------------------------------------------------------

fn label_creates(d: &Drive) -> Vec<Vec<String>> {
    d.gh_calls()
        .into_iter()
        .filter(|c| {
            c.first().map(String::as_str) == Some("label")
                && c.get(1).map(String::as_str) == Some("create")
        })
        .collect()
}

#[test]
fn file_labels_every_follow_up() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let creates = d.creates();
    assert_eq!(creates.len(), 3);
    for call in &creates {
        let labels: Vec<_> = call.iter().filter(|a| *a == "--label").collect();
        assert_eq!(labels.len(), 1, "exactly one --label: {call:?}");
        assert_eq!(arg_after(call, "--label"), Some("follow-up"), "{call:?}");
    }
}

/// The tool never probes for the label, so a repository without it looks the
/// same as one with it. What is observable is the order: the label is made
/// before the first issue is filed.
#[test]
fn file_creates_the_follow_up_label_before_the_first_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let calls = d.gh_calls();
    let label_at = calls
        .iter()
        .position(|c| c.starts_with(&["label".into(), "create".into(), "follow-up".into()]))
        .unwrap_or_else(|| panic!("no `label create follow-up` call: {calls:?}"));
    let issue_at = calls
        .iter()
        .position(|c| c.starts_with(&["issue".into(), "create".into()]))
        .expect("an issue create");
    assert!(label_at < issue_at, "label before first issue: {calls:?}");
    let labels = label_creates(&d);
    assert_eq!(labels.len(), 1, "once per run, not per finding: {labels:?}");
    assert_eq!(arg_after(&labels[0], "--repo"), Some("o/r"), "{labels:?}");
    assert!(labels[0].iter().any(|a| a == "--force"), "{labels:?}");
    assert!(
        arg_after(&labels[0], "--color").is_some_and(|c| !c.is_empty()),
        "a fixed colour, so --force does not recolour at random: {labels:?}"
    );
    assert!(
        arg_after(&labels[0], "--description").is_some_and(|c| !c.is_empty()),
        "{labels:?}"
    );
    assert!(
        stderr(&o).contains("follow-up") && stderr(&o).contains("o/r"),
        "the step says the label is present: {}",
        show(&o)
    );
}

#[test]
fn file_makes_no_label_call_when_there_is_nothing_to_file() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    assert_eq!(d.file(&["--task-id", "1979"], &[]).status.code(), Some(0));
    assert_eq!(label_creates(&d).len(), 1);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(label_creates(&d).len(), 1, "a rerun adds no label call");
    let e = Drive::new();
    e.set(&[]);
    assert_eq!(e.file(&[], &[]).status.code(), Some(0));
    assert!(label_creates(&e).is_empty(), "{:?}", e.gh_calls());
}

/// A label gh cannot make is logged with gh's message; the drive goes on to
/// the create, which is where a missing label would surface.
#[test]
fn file_continues_when_the_label_call_fails_and_logs_gh_message() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_LABEL_EXIT", "1")]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert!(
        stderr(&o).contains("Resource not accessible"),
        "gh's own message reaches the log: {}",
        show(&o)
    );
    assert_eq!(d.creates().len(), 1, "the create still runs");
    assert_eq!(arg_after(&d.creates()[0], "--label"), Some("follow-up"));
}

#[test]
fn file_with_label_and_create_both_failing_reports_the_create_failure() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    let o = d.file(
        &["--task-id", "1979"],
        &[("FAKE_GH_LABEL_EXIT", "1"), ("FAKE_GH_CREATE_EXIT", "1")],
    );
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert_eq!(d.read("followups.error").trim(), "followup-create-failed");
    assert!(d.tsv_rows().is_empty(), "nothing recorded as filed");
}

/// Contrived on purpose: a summary is stored at no more than 256 characters,
/// so a title only passes 256 when `break_refs` adds a zero-width space after
/// each `#N`. Sixty-six `#1 ` tokens are 198 characters and become 264.
#[test]
fn file_title_keeps_whole_words_when_break_refs_inflates_it() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = "#1 ".repeat(66);
    d.minor_drive(&[("naming-1", summary.trim_end(), "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let title = arg_after(&d.creates()[0], "--title").unwrap().to_string();
    let n = title.chars().count();
    assert!(n <= 256, "title within GitHub's limit, got {n}");
    assert!(n > 200, "shortened, not emptied: {n}");
    assert!(
        title.ends_with(&format!("#{ZW}1")),
        "whole token last: {title:?}"
    );
    assert!(!title.ends_with(char::is_whitespace), "{title:?}");
    assert!(!title.contains('…') && !title.ends_with("..."), "{title:?}");
    for tok in title.split(' ') {
        assert_eq!(tok, format!("#{ZW}1"), "every token whole: {title:?}");
    }
}

/// Contrived on purpose, like the test above: only `break_refs` inflation
/// takes a summary past 256 characters. "abcd", sixty-three ` #1` tokens and
/// " tail" are 198 characters and become 261, with a space at character 257,
/// so the first 256 characters already end on a whole word and keep it.
#[test]
fn file_title_keeps_the_last_word_when_the_cut_falls_on_a_space() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = format!("abcd{} tail", " #1".repeat(63));
    assert_eq!(summary.chars().count(), 198);
    d.minor_drive(&[("naming-1", summary.as_str(), "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let title = arg_after(&d.creates()[0], "--title").unwrap().to_string();
    let want = format!("abcd{}", format!(" #{ZW}1").repeat(63));
    assert_eq!(title, want, "the 63rd token is kept");
    assert_eq!(title.chars().count(), 256);
}

#[test]
fn file_title_passes_an_ordinary_long_summary_through_whole() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = "word ".repeat(40);
    let summary = summary.trim_end();
    assert_eq!(summary.chars().count(), 199);
    d.minor_drive(&[("naming-1", summary, "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(arg_after(&d.creates()[0], "--title"), Some(summary));
}

#[test]
fn file_title_is_never_cut_at_eighty() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = "Rename the temporary record variable in the last round helper so that it says what it holds";
    assert!(summary.chars().count() > 80);
    d.minor_drive(&[("naming-1", summary, "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(arg_after(&d.creates()[0], "--title"), Some(summary));
}

/// #2915: a plain-words finding longer than 256 characters, from the crusty
/// review through classify and collect, is filed under its longest run of
/// whole words; the 200 clip that once cut it mid-word is gone.
#[test]
fn file_title_of_a_long_reviewed_finding_ends_on_a_whole_word() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let long = "The helper that reads the last crusty round from the manifest repeats the same file and link tests that the collect command already makes, so a reader has to look in both places to learn which rule applies when the record is missing or cannot be read at filing time";
    assert!(long.chars().count() > 256);
    let c = json!([{"id": "naming-1", "severity": "minor", "summary": long, "evidence": "e"}]);
    assert_eq!(stdout(&d.classify(1, &c.to_string())).trim(), "MINOR_ONLY");
    d.loop_writes_round(1, "MINOR_ONLY", 1);
    assert_eq!(d.collect().status.code(), Some(0));
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let title = arg_after(&d.creates()[0], "--title").unwrap().to_string();
    assert!(
        title.chars().count() > 200 && title.chars().count() <= 256,
        "{title}"
    );
    assert!(long.starts_with(&title), "{title}");
    assert_eq!(
        &long[title.len()..title.len() + 1],
        " ",
        "whole words: {title}"
    );
}

#[test]
fn file_body_names_the_task_the_pr_and_the_round() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let b = &d.bodies()[0];
    assert!(b.contains("Task: #1979"), "{b}");
    assert!(b.contains("PR #7"), "{b}");
    assert!(b.contains("Crusty round: round-1"), "{b}");
}

#[test]
fn file_body_says_the_round_is_not_recorded_when_there_is_no_manifest() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor(1, &three()[..1]);
    d.set(&three()[..1]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let b = &d.bodies()[0];
    assert!(b.contains("Crusty round: not recorded"), "{b}");
}

#[test]
fn file_title_falls_back_when_the_summary_is_empty() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&[("naming-1", "", "e"), ("style-3", "   ", "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let titles: Vec<_> = d
        .creates()
        .iter()
        .map(|c| arg_after(c, "--title").unwrap().to_string())
        .collect();
    assert_eq!(
        titles,
        vec![
            "Minor crusty finding naming-1",
            "Minor crusty finding style-3"
        ]
    );
    assert!(titles.iter().all(|t| !t.contains("1979")));
}

/// #2953: a title with nothing visible falls back; direction marks go, line
/// separators become spaces, and the two joiners stay.
#[test]
fn file_title_has_no_direction_marks_and_is_never_invisible() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&[
        ("naming-1", "\u{200b}\u{200d}\u{2060}\u{feff}", "e"),
        (
            "style-3",
            "a\u{200e}b\u{200f}c\u{061c}d\u{2028}e\u{2029}f #\u{200e}12 x\u{200d}y\u{200c}z",
            "e",
        ),
    ]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let titles: Vec<_> = d
        .creates()
        .iter()
        .map(|c| arg_after(c, "--title").unwrap().to_string())
        .collect();
    assert_eq!(
        titles,
        vec![
            "Minor crusty finding naming-1".to_string(),
            format!("abcd e f #{ZW}12 x\u{200d}y\u{200c}z"),
        ]
    );
}

/// #2954: long evidence is filed up to 1000 characters, cut between words and
/// marked as cut.
#[test]
fn file_body_keeps_evidence_in_whole_words_and_marks_a_cut() {
    if skip() {
        return;
    }
    let kept = "word ".repeat(99) + "end";
    let long = "word ".repeat(400);
    let d = Drive::new();
    d.minor_drive(&[("naming-1", "s", &kept), ("style-3", "s", &long)]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let evidence: Vec<String> = d
        .bodies()
        .iter()
        .map(|b| {
            let line = b.lines().find(|l| l.starts_with("Evidence: ")).unwrap();
            line["Evidence: ".len()..].to_string()
        })
        .collect();
    assert_eq!(evidence[0], kept);
    let cut = evidence[1].strip_suffix(" […]").expect("a cut is marked");
    assert!(cut.chars().count() > 990 && evidence[1].chars().count() <= 1000);
    assert!(cut.split(' ').all(|w| w == "word"), "{cut}");
}

/// #2983: a plan task id of any length is filed and shown as text.
#[test]
fn file_takes_any_task_id_and_shows_it_as_text() {
    if skip() {
        return;
    }
    let long = "wave ".repeat(14) + "2";
    for (given, shown) in [
        (long.as_str(), long.as_str()),
        ("wave 2 -->\n<x>", "wave 2 --&gt; &lt;x&gt;"),
    ] {
        let d = Drive::new();
        d.minor_drive(&three()[..1]);
        let o = d.file(&["--task-id", given], &[]);
        assert_eq!(o.status.code(), Some(0), "{given:?}\n{}", show(&o));
        let body = d.bodies().remove(0);
        assert!(
            body.lines().any(|l| l == format!("Task: {shown}")),
            "{body}"
        );
        assert_eq!(body.matches("-->").count(), 1, "{body}");
        let o = d.check();
        assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    }
}

#[test]
fn file_title_with_an_option_like_summary_is_one_argument() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let summary = "--label evil --assignee someone";
    d.minor_drive(&[("naming-1", summary, "e")]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let call = &d.creates()[0];
    assert_eq!(arg_after(call, "--title"), Some(summary), "{call:?}");
    assert_eq!(
        call.iter().filter(|a| *a == "--label").count(),
        1,
        "{call:?}"
    );
    assert!(!call.iter().any(|a| a == "--assignee"), "{call:?}");
    assert!(!call.iter().any(|a| a == "evil"), "{call:?}");
    let call = &d.creates()[0];
    let dash = Drive::new();
    dash.minor_drive(&[("naming-1", "-x leading dash", "e")]);
    assert_eq!(
        dash.file(&["--task-id", "1979"], &[]).status.code(),
        Some(0)
    );
    assert_eq!(
        arg_after(&dash.creates()[0], "--title"),
        Some("-x leading dash"),
        "{call:?}"
    );
}

#[test]
fn file_title_breaks_mentions_and_references_at_the_start() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&[
        ("naming-1", "@user please rename this", "e"),
        ("style-3", "#12 is the wrong name", "e"),
    ]);
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let c = d.creates();
    assert_eq!(
        arg_after(&c[0], "--title"),
        Some(format!("@{ZW}user please rename this").as_str())
    );
    assert_eq!(
        arg_after(&c[1], "--title"),
        Some(format!("#{ZW}12 is the wrong name").as_str())
    );
}

/// Every bash this file starts goes through `Drive::bash`, which builds on
/// `isolated(..)` and a scratch HOME; none inherits the real HOME.
#[test]
fn every_bash_spawn_goes_through_isolated() {
    let src = include_str!("issue_1979_crusty_minor_followups.rs");
    let direct = concat!("Command", "::new(");
    assert!(!src.contains(direct), "use Drive::bash, not a direct spawn");
    let helper = concat!("isolated_amplihack::isolated(", "\"bash\")");
    assert_eq!(src.matches(helper).count(), 1, "one isolated bash helper");
}

#[test]
fn cell_breaks_gh_issue_references() {
    // Through Drive::bash, so the sourced scripts see a scratch HOME.
    let d = Drive::new();
    let tools = tools_dir();
    let o = d.bash(
        Some(r#". "$1/workflow_issue_tracking.sh" && . "$1/autodrive_finding_rules.sh" && cell 'see GH-45 and gh-7, not GHz-1'"#),
        &[tools.as_os_str()],
        &[],
        "",
    );
    assert!(o.status.success(), "{}", show(&o));
    let out = stdout(&o);
    assert_eq!(
        out,
        format!("see GH-{ZW}45 and gh-{ZW}7, not GHz-1"),
        "{}",
        show(&o)
    );
}

#[test]
fn file_refuses_a_symlinked_tsv() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    let elsewhere = d.tmp.path().join("elsewhere.tsv");
    std::fs::write(&elsewhere, "").unwrap();
    std::os::unix::fs::symlink(&elsewhere, d.p("followups.tsv")).unwrap();
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(stderr(&o).contains("followup-state-unsafe"), "{}", show(&o));
    assert!(d.creates().is_empty());
    assert_eq!(
        std::fs::read_to_string(&elsewhere).unwrap(),
        "",
        "the link target is not written"
    );
}

// ===========================================================================
// 4. check
// ===========================================================================

fn tsv(d: &Drive, rows: &[&str]) {
    let body: String = rows.iter().map(|r| format!("{r}\n")).collect();
    private_file(&d.p("followups.tsv"), &body);
}

#[test]
fn check_passes_when_every_finding_has_an_issue() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..2]);
    tsv(
        &d,
        &["naming-1\t101\t#1979\t7", "docs-typo-2\t102\t#1979\t7"],
    );
    // What `file` records after listing the follow-ups on the task issue.
    private_file(&d.p("followups.parent"), "1979:101,102,\n");
    let o = d.check();
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(stdout(&o).trim(), "followups-ok 2");
    assert!(d.gh_calls().is_empty(), "check makes no network call");
}

#[test]
fn check_passes_a_clean_drive_with_no_set() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "CLEAN", 0);
    let o = d.check();
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(stdout(&o).trim(), "followups-ok 0");
}

#[test]
fn check_fails_on_a_missing_row() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..2]);
    tsv(&d, &["naming-1\t101\t#1979\t7"]);
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stdout(&o).contains("followup-missing:docs-typo-2"),
        "{}",
        show(&o)
    );
}

#[test]
fn check_fails_when_an_error_is_recorded() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    tsv(&d, &["naming-1\t101\t#1979\t7"]);
    private_file(&d.p("followups.error"), "followup-create-failed\n");
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stdout(&o).contains("followup-error-recorded"),
        "{}",
        show(&o)
    );
}

#[test]
fn gate_notes_each_filed_issue_on_a_pass() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..2]);
    tsv(
        &d,
        &["naming-1\t101\t#1979\t7", "docs-typo-2\t102\t#1979\t7"],
    );
    // What `file` records after listing the follow-ups on the task issue.
    private_file(&d.p("followups.parent"), "1979:101,102,\n");
    let o = d.check_as("gate");
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(
        stdout(&o).trim(),
        "followups-ok 2 naming-1=#101 docs-typo-2=#102",
        "one evidence line naming every follow-up issue"
    );
    assert!(d.gh_calls().is_empty(), "gate makes no network call");
}

#[test]
fn gate_prints_the_error_and_the_blocker_on_a_miss() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three()[..2]);
    tsv(&d, &["naming-1\t101\t#1979\t7"]);
    let o = d.check_as("gate");
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("ERROR: followups-unfiled: followup-missing:docs-typo-2"),
        "{}",
        show(&o)
    );
    assert_eq!(
        stdout(&o).trim(),
        "follow-up issues not filed for every minor finding (followup-missing:docs-typo-2); the drive is not READY (#1979)"
    );
}

#[test]
fn check_fails_on_minor_only_with_an_empty_set() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "MINOR_ONLY", 2);
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(stdout(&o).contains("followup-set-empty"), "{}", show(&o));
}

#[test]
fn check_fails_on_malformed_rows() {
    if skip() {
        return;
    }
    for row in [
        "naming-1\t0\t#1979\t7",
        "naming-1\tabc\t#1979\t7",
        "naming-1\t101\t#1979",
        "naming-1\t101\t#1979\t7\textra",
        "naming-1\t101\t#1979\t8",
        "naming-1\t101\t1979\t7",
        "bad id\t101\t#1979\t7",
        "naming-1\t0101\t#1979\t7",
    ] {
        let d = Drive::new();
        d.minor_drive(&three()[..1]);
        tsv(&d, &[row]);
        let o = d.check();
        assert_eq!(o.status.code(), Some(1), "row {row:?}\n{}", show(&o));
        assert!(
            stdout(&o).contains("followup-row-malformed"),
            "row {row:?}\n{}",
            show(&o)
        );
    }
}

#[test]
fn check_refuses_unsafe_state_files() {
    if skip() {
        return;
    }
    // Group-writable tsv.
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    tsv(&d, &["naming-1\t101\t#1979\t7"]);
    std::fs::set_permissions(d.p("followups.tsv"), std::fs::Permissions::from_mode(0o620)).unwrap();
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(stdout(&o).contains("followup-state-unsafe"), "{}", show(&o));

    // Symlinked tsv.
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    let elsewhere = d.tmp.path().join("forged.tsv");
    std::fs::write(&elsewhere, "naming-1\t101\t#1979\t7\n").unwrap();
    std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o600)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, d.p("followups.tsv")).unwrap();
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(stdout(&o).contains("followup-state-unsafe"), "{}", show(&o));

    // World-writable set.
    let d = Drive::new();
    d.minor_drive(&three()[..1]);
    tsv(&d, &["naming-1\t101\t#1979\t7"]);
    std::fs::set_permissions(
        d.p("followups.jsonl"),
        std::fs::Permissions::from_mode(0o606),
    )
    .unwrap();
    let o = d.check();
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(stdout(&o).contains("followup-state-unsafe"), "{}", show(&o));
}

// ===========================================================================
// 5. autodrive_crusty_final accepts MINOR_ONLY (criterion 3)
// ===========================================================================

fn crusty_final(d: &Drive) -> Output {
    let helper = tools_dir().join("autodrive_state.sh");
    let script = format!(
        ". {:?} && autodrive_crusty_final \"$1\"",
        helper.display().to_string()
    );
    d.bash(Some(&script), &[d.state.as_os_str()], &[], "")
}

#[test]
fn crusty_final_accepts_a_minor_only_terminal_record() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.loop_writes_round(1, "MINOR_ONLY", 2);
    d.minor(1, &three()[..2]);
    // Completion authority comes from actual successful finalization, never
    // a hand-written marker with missing follow-up obligations (#2336). The
    // crusty loop's step-03 is an agent step on this branch (#2329), so the
    // shared finalizer it and the re-review call is run directly.
    let task = d.tmp.path().join("task.txt");
    private_file(&task, "Implement the thing");
    let finalize = tools_dir().join("autodrive_crusty_finalize.sh");
    let recorded = d.bash(
        None,
        &[
            finalize.as_os_str(),
            d.state.as_os_str(),
            OsStr::new(PR),
            OsStr::new("1979"),
            task.as_os_str(),
        ],
        &[],
        "",
    );
    assert_eq!(recorded.status.code(), Some(0), "{}", show(&recorded));
    let o = crusty_final(&d);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(stdout(&o).trim(), "a".repeat(40));
}

#[test]
fn crusty_final_still_rejects_a_modified_minor_only_record() {
    let d = Drive::new();
    private_file(&d.p("phases.tsv"), "crusty-loop\t2026-11-05T00:00:00Z\n");
    d.loop_writes_round(1, "CONCERNS", 2);
    // Rewritten to MINOR_ONLY after the loop hashed it.
    let forged = d
        .read("crusty-round-1.json")
        .replace("CONCERNS", "MINOR_ONLY");
    private_file(&d.record(1), &forged);
    private_file(&d.p("crusty-latest.json"), &forged);
    let o = crusty_final(&d);
    assert_ne!(o.status.code(), Some(0), "{}", show(&o));
    assert!(
        stdout(&o).contains("crusty-record-modified"),
        "{}",
        show(&o)
    );
}

#[test]
fn crusty_final_still_rejects_concerns() {
    let d = Drive::new();
    private_file(&d.p("phases.tsv"), "crusty-loop\t2026-11-05T00:00:00Z\n");
    d.loop_writes_round(1, "CONCERNS", 2);
    let o = crusty_final(&d);
    assert_ne!(o.status.code(), Some(0), "{}", show(&o));
    assert!(stdout(&o).contains("crusty-not-clean"), "{}", show(&o));
}

// ===========================================================================
// 6. Recipe step bodies
// ===========================================================================

const ROUND: &str = "autodrive-crusty-round";

fn step03(d: &Drive, review: &str) -> Output {
    let script = step_command(ROUND, "step-03-extract-crusty-verdict");
    let tools = tools_dir();
    let rec = d.record(1);
    let env: Vec<(&str, &OsStr)> = vec![
        ("RECIPE_VAR_crusty_review", OsStr::new(review)),
        ("RECIPE_VAR_autodrive_round_record", rec.as_os_str()),
        ("AUTODRIVE_ROUND_LABEL", OsStr::new("round-1")),
        ("AUTODRIVE_LAUNCH_TOOLS", tools.as_os_str()),
    ];
    d.bash(Some(&script), &[], &env, "")
}

fn last_json(o: &Output) -> Value {
    let s = stdout(o);
    let line = s
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .unwrap_or_else(|| panic!("no JSON line\n{}", show(o)));
    serde_json::from_str(line).unwrap()
}

fn review(verdict: &str, concerns: &Value) -> String {
    format!(
        "My review.\n\n{}\n",
        json!({"crusty_verdict": verdict, "concerns": concerns})
    )
}

#[test]
fn round_step03_reports_minor_only_with_the_minor_count() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let o = step03(&d, &review("CONCERNS", &two_minor()));
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let j = last_json(&o);
    assert_eq!(j["crusty_verdict"], "MINOR_ONLY", "{}", show(&o));
    assert_eq!(
        j["concern_count"],
        2,
        "the count is the number of minor findings, not 0: {}",
        show(&o)
    );
    assert_eq!(lines_of(&d.read("crusty-round-1.json.minor")).len(), 2);
    assert_eq!(d.read("crusty-round-1.json.findings"), "");
}

#[test]
fn round_step03_keeps_concerns_for_mixed_and_unknown_severities() {
    if skip() {
        return;
    }
    for concerns in [
        json!([
            concern("naming-1", "minor", "Rename"),
            concern("bug-2", "major", "Wrong")
        ]),
        json!([
            concern("naming-1", "minor", "Rename"),
            concern("bug-2", "blocking", "Crash")
        ]),
        json!([concern("naming-1", "nit", "Rename")]),
        json!([{"id": "naming-1", "summary": "Rename", "evidence": "e"}]),
        json!([]),
    ] {
        let d = Drive::new();
        let o = step03(&d, &review("CONCERNS", &concerns));
        let j = last_json(&o);
        assert_eq!(j["crusty_verdict"], "CONCERNS", "{concerns}\n{}", show(&o));
        assert!(!d.p("crusty-round-1.json.minor").exists(), "{concerns}");
    }
}

#[test]
fn round_step03_merges_concerns_given_as_a_string_of_two_arrays() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let minor = json!([concern("naming-1", "minor", "Rename x")]);
    let blocking = json!([concern("bug-2", "blocking", "Crash on start")]);
    let o = step03(
        &d,
        &review("CONCERNS", &Value::String(format!("{minor} {blocking}"))),
    );
    let j = last_json(&o);
    assert_eq!(j["crusty_verdict"], "CONCERNS", "{}", show(&o));
    assert!(!d.p("crusty-round-1.json.minor").exists(), "{}", show(&o));
    assert_eq!(
        d.read("crusty-round-1.json.findings"),
        "naming-1\nbug-2\n",
        "the hidden blocking finding is kept\n{}",
        show(&o)
    );
}

#[test]
fn round_step03_normalises_concerns_with_jq_slurp() {
    let s03 = step_command(ROUND, "step-03-extract-crusty-verdict");
    assert!(
        s03.contains(
            r#"jq -cs 'if length > 0 and all(.[]; type == "array") then add else [] end'"#
        ),
        "step-03 merges every concerns array into one"
    );
}

#[test]
fn round_step03_ignores_a_minor_only_verdict_written_by_crusty() {
    if skip() {
        return;
    }
    // Crusty emits only CLEAN or CONCERNS; MINOR_ONLY from the agent is unrecognised.
    let d = Drive::new();
    let o = step03(&d, &review("MINOR_ONLY", &two_minor()));
    let j = last_json(&o);
    assert_eq!(j["verdict_source"], "unparseable_verdict", "{}", show(&o));
    assert_eq!(j["crusty_verdict"], "CONCERNS", "{}", show(&o));
}

#[test]
fn round_step03_without_the_tool_keeps_concerns() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let empty_tools = d.tmp.path().join("no-tools");
    std::fs::create_dir_all(&empty_tools).unwrap();
    let script = step_command(ROUND, "step-03-extract-crusty-verdict");
    let rec = d.record(1);
    let rv = review("CONCERNS", &two_minor());
    let env: Vec<(&str, &OsStr)> = vec![
        ("RECIPE_VAR_crusty_review", OsStr::new(&rv)),
        ("RECIPE_VAR_autodrive_round_record", rec.as_os_str()),
        ("AUTODRIVE_LAUNCH_TOOLS", empty_tools.as_os_str()),
    ];
    let o = d.bash(Some(&script), &[], &env, "");
    assert_eq!(last_json(&o)["crusty_verdict"], "CONCERNS", "{}", show(&o));
    // The old minor-fix loop comes back here, so the log says why (PR #1981 review, round 3).
    assert!(
        stderr(&o).contains(
            "WARNING: autodrive_followups.sh not found under AUTODRIVE_LAUNCH_TOOLS; minor findings are not classified and CONCERNS stands."
        ),
        "{}",
        show(&o)
    );
    assert!(!d.p("crusty-round-1.json.minor").exists());
}

#[test]
fn round_step06_records_minor_only() {
    if skip() {
        return;
    }
    let d = Drive::new();
    let script = step_command(ROUND, "step-06-write-round-record");
    let rec = d.record(1);
    // Ordinary round evidence names the commit reviewed in the PR worktree.
    let repo = d.tmp.path().join("pr");
    crate::support::git_fixture::init_with_commit(&repo);
    let head = amplihack_git::command_in(&repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert!(head.status.success(), "{}", show(&head));
    let head = String::from_utf8(head.stdout).unwrap().trim().to_string();
    let real = crate::support::amplihack_bin::amplihack_bin();
    let ctx = json!({"pr": "7", "head_sha": head}).to_string();
    let tools = tools_dir();
    let env: Vec<(&str, &OsStr)> = vec![
        ("RECIPE_VAR_repo_path", repo.as_os_str()),
        ("REAL_AMPLIHACK", real.as_os_str()),
        (
            "RECIPE_VAR_crusty_verdict",
            OsStr::new(
                "{\"crusty_verdict\":\"MINOR_ONLY\",\"verdict_source\":\"crusty\",\"concern_count\":2}",
            ),
        ),
        ("RECIPE_VAR_crusty_round_context", OsStr::new(&ctx)),
        ("RECIPE_VAR_autodrive_round_record", rec.as_os_str()),
        ("AUTODRIVE_ROUND_LABEL", OsStr::new("round-1")),
        ("AUTODRIVE_LAUNCH_TOOLS", tools.as_os_str()),
    ];
    let o = d.bash(Some(&script), &[], &env, "");
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let r: Value = serde_json::from_str(d.read("crusty-round-1.json").trim()).unwrap();
    assert_eq!(r["crusty_verdict"], "MINOR_ONLY");
    assert_eq!(r["concern_count"], 2);
}

/// #3129: the Crusty loop is gone. The drive passes dry-run to the goal
/// loop, whose review action passes it on to each Crusty round.
#[test]
fn auto_drive_passes_dry_run_to_the_crusty_round() {
    let top = step("auto-drive-to-merge", "autodrive-loop");
    assert_eq!(top["recipe"].as_str(), Some("autodrive-goal-loop"));
    assert_eq!(
        top["context"]["autodrive_dry_run"].as_str(),
        Some("{{autodrive_dry_run}}")
    );
    assert_eq!(
        recipe_yaml("autodrive-goal-loop")["context"]["autodrive_dry_run"].as_str(),
        Some("false")
    );
    let goal = read("amplifier-bundle/tools/autodrive_pr_goal.sh");
    assert!(
        goal.contains("d=\"${RECIPE_VAR_autodrive_dry_run:-false}\"")
            && goal.contains("-c \"autodrive_dry_run=${d}\""),
        "the review action passes the run's dry-run to the Crusty round"
    );
}

// ===========================================================================
// 7. Static guards
// ===========================================================================

fn recipe_yaml(name: &str) -> serde_yaml::Value {
    serde_yaml::from_str(&read(&format!("amplifier-bundle/recipes/{name}.yaml"))).unwrap()
}

fn steps(name: &str) -> Vec<serde_yaml::Value> {
    recipe_yaml(name)["steps"].as_sequence().unwrap().clone()
}

fn step(name: &str, id: &str) -> serde_yaml::Value {
    steps(name)
        .into_iter()
        .find(|s| s["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("{name}: no step {id}"))
}

#[test]
fn new_files_exist_and_the_tool_is_executable() {
    let t = tools_dir().join(TOOL);
    let mode = std::fs::metadata(&t)
        .unwrap_or_else(|e| panic!("{}: {e}", t.display()))
        .permissions()
        .mode();
    assert!(mode & 0o111 != 0, "{TOOL} is executable");
    assert!(tools_dir().join(RULES).is_file(), "{RULES} exists");
}

#[test]
fn finding_rules_are_defined_once_and_sourced_by_the_followups_tool() {
    let rules = read(&format!("amplifier-bundle/tools/{RULES}"));
    for def in ["ID_KEYWORDS=", "TEXT_KEYWORDS=", "ZW=", "cell()"] {
        assert!(rules.contains(def), "{RULES} defines {def}");
    }
    assert!(
        !rules
            .lines()
            .any(|l| l.trim_start().starts_with("KEYWORDS=")),
        "{RULES} must not define the retired KEYWORDS list (#1982)"
    );
    // Only autodrive_followups.sh uses the rules; light mode handles no
    // finding text since #1982 and has no round tool.
    {
        let user = TOOL;
        let body = read(&format!("amplifier-bundle/tools/{user}"));
        assert!(body.contains(RULES), "{user} sources {RULES}");
        assert!(
            !body.lines().any(|l| l.trim_start().starts_with("KEYWORDS=")
                || l.trim_start().starts_with("ID_KEYWORDS=")
                || l.trim_start().starts_with("TEXT_KEYWORDS=")),
            "{user} must not define the keyword lists inline"
        );
        assert!(
            !body.lines().any(|l| l.trim_start().starts_with("cell()")),
            "{user} must not define cell() inline"
        );
    }
    // Sourcing has no side effects: nothing on stdout or stderr.
    // Through Drive::bash, so sourcing sees a scratch HOME.
    let d = Drive::new();
    let rules_path = tools_dir().join(RULES);
    let o = d.bash(Some(r#". "$1""#), &[rules_path.as_os_str()], &[], "");
    assert!(
        o.status.success() && o.stdout.is_empty() && o.stderr.is_empty(),
        "{}",
        show(&o)
    );
}

#[test]
fn light_recipe_copies_the_shared_rules_file() {
    assert!(read("amplifier-bundle/recipes/auto-drive-light.yaml").contains(RULES));
}

/// The 400-line brick budget holds for every file #1979 touches, with no
/// per-file exception: the loop and the gate were at exactly 400 lines before
/// it, and the follow-up logic lives in `autodrive_followups.sh gate` so the
/// gate gains no line (PR #1981 review, round 2).
#[test]
fn every_touched_recipe_and_tool_stays_within_400_lines() {
    for f in [
        "amplifier-bundle/tools/autodrive_followups.sh",
        "amplifier-bundle/tools/autodrive_followups_file.sh",
        "amplifier-bundle/tools/autodrive_followups_check.sh",
        "amplifier-bundle/tools/autodrive_finding_rules.sh",
        "amplifier-bundle/tools/autodrive_loop.sh",
        "amplifier-bundle/tools/autodrive_loop_record.sh",
        "amplifier-bundle/tools/autodrive_crusty_record.sh",
        "amplifier-bundle/tools/autodrive_crusty_finalize.sh",
        "amplifier-bundle/tools/autodrive_completion_context.sh",
        "amplifier-bundle/tools/autodrive_crusty_rereview.sh",
        "amplifier-bundle/tools/autodrive_state.sh",
        // #2186: the expected-checks reader the CI evidence step runs.
        "amplifier-bundle/tools/autodrive_expected_checks.sh",
        "amplifier-bundle/tools/autodrive_round_evidence.sh",
        "amplifier-bundle/recipes/autodrive-crusty-round.yaml",
        "amplifier-bundle/recipes/autodrive-crusty-loop.yaml",
        "amplifier-bundle/recipes/autodrive-merge-loop.yaml",
        "amplifier-bundle/recipes/auto-drive-to-merge.yaml",
    ] {
        let n = read(f).lines().count();
        assert!(n <= 400, "{f} has {n} lines; the budget is 400");
    }
}

#[test]
fn no_timeouts_or_numeric_caps_in_the_new_tool() {
    let body = [TOOL, FILE_TOOL, "autodrive_followups_check.sh", RULES]
        .iter()
        .map(|f| read(&format!("amplifier-bundle/tools/{f}")))
        .collect::<Vec<_>>()
        .join("\n");
    for line in body.lines().filter(|l| !l.trim_start().starts_with('#')) {
        assert!(!line.contains("timeout "), "no timeout: {line}");
        assert!(
            !line.contains("max_") && !line.contains("MAX_"),
            "no numeric cap: {line}"
        );
        assert!(
            !line.contains("eval ") && !line.contains("sh -c"),
            "no eval or sh -c: {line}"
        );
        assert!(
            !line.contains("--no-verify") && !line.contains("--admin"),
            "no bypass flags: {line}"
        );
    }
}

#[test]
fn skill_copies_are_identical() {
    assert_eq!(
        read("amplifier-bundle/skills/auto-drive-to-merge/SKILL.md"),
        read("docs/claude/skills/auto-drive-to-merge/SKILL.md")
    );
}

#[test]
fn docs_zero_concerns_wording_is_gone() {
    for f in [
        "amplifier-bundle/recipes/autodrive-crusty-loop.yaml",
        "amplifier-bundle/recipes/autodrive-crusty-round.yaml",
        "amplifier-bundle/recipes/auto-drive-to-merge.yaml",
        "amplifier-bundle/skills/auto-drive-to-merge/SKILL.md",
        "docs/claude/skills/auto-drive-to-merge/SKILL.md",
        "docs/reference/auto-drive-to-merge.md",
    ] {
        let body = read(f).to_lowercase();
        assert!(
            !body.contains("zero concerns"),
            "{f} still says 'zero concerns'"
        );
    }
}

#[test]
fn verdict_allow_lists_admit_minor_only() {
    let s06 = read("amplifier-bundle/tools/autodrive_crusty_record.sh");
    assert!(
        step_command(ROUND, "step-06-write-round-record").contains("autodrive_crusty_record.sh")
    );
    assert!(
        s06.contains("CLEAN|MINOR_ONLY|CONCERNS"),
        "step-06 allow-list"
    );
    // Step-04 and step-05 still run only on CONCERNS.
    for id in [
        "step-04-address-concerns",
        "step-05-verify-concerns-addressed",
    ] {
        let cond = step(ROUND, id)["condition"]
            .as_str()
            .unwrap_or_default()
            .to_string();
        assert!(cond.contains("'CONCERNS'"), "{id} condition: {cond}");
    }
    let state = read("amplifier-bundle/tools/autodrive_state.sh");
    assert!(
        state.contains("(CLEAN|MINOR_ONLY|CONCERNS)"),
        "crusty_final well-formed regex"
    );
    assert!(
        state.contains("(CLEAN|MINOR_ONLY)"),
        "crusty_final terminal regex"
    );
}

#[test]
fn round_step03_classifies_with_no_light_hook_before_it() {
    let s03 = step_command(ROUND, "step-03-extract-crusty-verdict");
    assert!(
        s03.contains("autodrive_followups.sh"),
        "step-03 runs classify"
    );
    assert!(
        !s03.contains("autodrive_light") && !s03.contains("light-mode"),
        "#1982: no light hook runs before classify"
    );
    assert!(
        s03.contains("AUTODRIVE_LAUNCH_TOOLS"),
        "loaded from the launch tools root"
    );
}

#[test]
fn docs_no_longer_give_light_mode_priority() {
    // Issue #1982: light mode has no rule that runs before classify, so the
    // #1979 section no longer says it keeps priority or compares ids as
    // substrings.
    let doc = read("docs/reference/auto-drive-to-merge.md");
    assert!(
        !doc.contains("Light mode keeps priority"),
        "auto-drive-to-merge.md still says light mode keeps priority"
    );
    assert!(
        !doc.contains("auto-drive-light.md#the-minor-only-rule"),
        "auto-drive-to-merge.md still links the retired light rule"
    );
    assert!(
        doc.contains("#### Cell sanitising"),
        "the cell-sanitising text moved into auto-drive-to-merge.md"
    );
    let rules = read(&format!("amplifier-bundle/tools/{RULES}"));
    assert!(
        rules.contains("docs/reference/auto-drive-to-merge.md#cell-sanitising"),
        "{RULES} links the moved cell-sanitising anchor"
    );
    assert!(
        !rules.contains("auto-drive-light.md#cell-sanitising"),
        "{RULES} must not link the retired light anchor"
    );
}

/// #3129 removed the Crusty loop, its second clean token and the re-review
/// that ran the finaliser; the finaliser's own order is unchanged.
#[test]
fn the_crusty_finaliser_collects_files_and_checks_before_done() {
    let finalizer = read("amplifier-bundle/tools/autodrive_crusty_finalize.sh");
    let collect = finalizer.find(" collect").unwrap();
    let file = finalizer.find(" file").unwrap();
    let check = finalizer.find(" check").unwrap();
    let done = finalizer
        .rfind("autodrive_record_crusty_loop_done")
        .unwrap();
    assert!(collect < file && file < check && check < done);
}

/// #3129: the loop steps that forwarded plan_task_id are gone; the drive and
/// the two one-release alias recipes still declare it.
#[test]
fn plan_task_id_is_an_input_and_reaches_both_loops() {
    for r in [
        "auto-drive-to-merge",
        "autodrive-crusty-loop",
        "autodrive-merge-loop",
    ] {
        let ctx = &recipe_yaml(r)["context"];
        assert!(
            ctx.get("plan_task_id").is_some(),
            "{r} declares plan_task_id"
        );
    }
}

/// `check` and `gate` live in their own file beside the tool, and the tool
/// refuses both when that file is missing (PR #1981 review, round 3).
#[test]
fn check_and_gate_are_split_out_and_refuse_without_their_file() {
    if skip() {
        return;
    }
    let t = read(&format!("amplifier-bundle/tools/{TOOL}"));
    assert!(!t.contains("cmd_check() {"), "cmd_check is not in {TOOL}");
    assert!(!t.contains("cmd_gate() {"), "cmd_gate is not in {TOOL}");
    let c = read("amplifier-bundle/tools/autodrive_followups_check.sh");
    assert!(c.contains("cmd_check() {") && c.contains("cmd_gate() {"));
    // #2915: `file` outgrew the tool and moved the same way.
    assert!(!t.contains("cmd_file() {"), "cmd_file is not in {TOOL}");
    let f = read(&format!("amplifier-bundle/tools/{FILE_TOOL}"));
    assert!(f.contains("cmd_file() {") && f.contains("post_parent() {"));
    let d = Drive::new();
    let copy = d.tmp.path().join("tools-copy");
    std::fs::create_dir_all(&copy).unwrap();
    for f in [
        TOOL,
        RULES,
        "autodrive_state.sh",
        "workflow_issue_tracking.sh",
    ] {
        let src = tools_dir().join(f);
        if src.exists() {
            std::fs::copy(&src, copy.join(f)).unwrap();
        }
    }
    let st = d.state.clone();
    for cmd in ["check", "gate"] {
        let tool = copy.join(TOOL);
        let args: Vec<&OsStr> = vec![
            tool.as_os_str(),
            OsStr::new(cmd),
            OsStr::new("--state-dir"),
            st.as_os_str(),
            OsStr::new("--pr"),
            OsStr::new(PR),
        ];
        let o = d.bash(None, &args, &[], "");
        assert_eq!(o.status.code(), Some(1), "{cmd}: {}", show(&o));
        assert!(
            stderr(&o).contains("autodrive_followups_check.sh is missing beside it"),
            "{cmd}: {}",
            show(&o)
        );
        assert!(!stdout(&o).contains("followups-ok"), "{cmd}: {}", show(&o));
    }
}

/// #2915: `file` outgrew the tool and moved beside it the same way. The tool
/// refuses the command when that file is missing, and files nothing.
#[test]
fn file_is_split_out_and_refuses_without_its_file() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let copy = d.tmp.path().join("tools-copy");
    std::fs::create_dir_all(&copy).unwrap();
    for f in [
        TOOL,
        RULES,
        "autodrive_state.sh",
        "workflow_issue_tracking.sh",
    ] {
        let src = tools_dir().join(f);
        if src.exists() {
            std::fs::copy(&src, copy.join(f)).unwrap();
        }
    }
    let st = d.state.clone();
    let tool = copy.join(TOOL);
    let args: Vec<&OsStr> = vec![
        tool.as_os_str(),
        OsStr::new("file"),
        OsStr::new("--state-dir"),
        st.as_os_str(),
        OsStr::new("--pr"),
        OsStr::new(PR),
        OsStr::new("--task-id"),
        OsStr::new("1979"),
    ];
    let o = d.bash(None, &args, &[], "");
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("autodrive_followups_file.sh is missing beside it"),
        "{}",
        show(&o)
    );
    assert!(d.creates().is_empty(), "nothing filed: {:?}", d.gh_calls());
    assert!(d.tsv_rows().is_empty());
}

// ===========================================================================
// The parent task comment (PR #1981 review, round 3): merging the PR closes
// the task issue, so `file` lists the follow-ups on it, and `check` waits.
// ===========================================================================

#[test]
fn file_lists_the_follow_ups_on_the_parent_task_issue_once() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    let comments = d.comments();
    assert_eq!(comments.len(), 1, "one comment on the task: {comments:?}");
    assert_eq!(comments[0].get(2).map(String::as_str), Some("1979"));
    assert_eq!(arg_after(&comments[0], "--repo"), Some("o/r"));
    assert!(comments[0].iter().any(|a| a == "--body-file"));
    let body = d.comment_bodies().pop().expect("comment body");
    for (num, (id, _, _)) in [101, 102, 103].iter().zip(three()) {
        assert!(
            body.contains(&format!("- #{num} (finding `{id}`)")),
            "{body}"
        );
    }
    assert!(body.contains("PR #7"), "{body}");
    assert!(
        body.contains("<!-- autodrive-followups-parent pr=7 -->"),
        "{body}"
    );
    assert_eq!(d.read("followups.parent").trim(), "1979:101,102,103,");
    let mode = std::fs::metadata(d.p("followups.parent"))
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o077, 0, "followups.parent is private: {mode:o}");
    let c = d.check();
    assert_eq!(stdout(&c).trim(), "followups-ok 3", "{}", show(&c));
    // A rerun posts nothing while the list is unchanged.
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.comments().len(), 1, "no second comment");
}

#[test]
fn a_new_follow_up_posts_the_full_list_again() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    assert_eq!(d.file(&["--task-id", "1979"], &[]).status.code(), Some(0));
    let mut four = three().to_vec();
    four.push(("later-4", "Reword the log line", "x.sh line 2"));
    d.set(&four);
    assert_eq!(d.check().status.code(), Some(1), "the new id is unfiled");
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.creates().len(), 4);
    assert_eq!(d.comments().len(), 2, "the changed list is posted again");
    let body = d.comment_bodies().pop().unwrap();
    assert!(body.contains("- #101 (finding `naming-1`)"), "{body}");
    assert!(body.contains("- #104 (finding `later-4`)"), "{body}");
    assert_eq!(d.read("followups.parent").trim(), "1979:101,102,103,104,");
    assert_eq!(stdout(&d.check()).trim(), "followups-ok 4");
}

#[test]
fn a_failed_parent_comment_blocks_until_a_rerun_posts_it() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_COMMENT_EXIT", "1")]);
    assert_eq!(o.status.code(), Some(1), "{}", show(&o));
    assert!(
        stderr(&o).contains("ERROR: followup-comment-failed: gh issue comment on #1979 exited 1"),
        "{}",
        show(&o)
    );
    assert_eq!(d.read("followups.error").trim(), "followup-comment-failed");
    assert_eq!(d.tsv_rows().len(), 3, "the issues are filed and recorded");
    assert!(!d.p("followups.parent").exists());
    assert_eq!(stdout(&d.check()).trim(), "followup-error-recorded");
    let g = d.check_as("gate");
    assert_eq!(g.status.code(), Some(1), "{}", show(&g));
    // The rerun files nothing again and posts the comment.
    let o = d.file(&["--task-id", "1979"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert_eq!(d.creates().len(), 3, "no issue is filed twice");
    assert!(!d.p("followups.error").exists());
    assert_eq!(stdout(&d.check()).trim(), "followups-ok 3");
}

#[test]
fn a_failed_parent_comment_with_exit_79_is_final() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "1979"], &[("FAKE_GH_COMMENT_EXIT", "79")]);
    assert_eq!(o.status.code(), Some(79), "{}", show(&o));
    assert!(!d.p("followups.parent").exists());
}

#[test]
fn check_refuses_rows_whose_parent_comment_is_not_recorded() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    assert_eq!(d.file(&["--task-id", "1979"], &[]).status.code(), Some(0));
    std::fs::remove_file(d.p("followups.parent")).unwrap();
    let c = d.check();
    assert_eq!(c.status.code(), Some(1), "{}", show(&c));
    assert_eq!(stdout(&c).trim(), "followup-parent-uncommented");
    let g = d.check_as("gate");
    assert!(
        stderr(&g).contains("ERROR: followups-unfiled: followup-parent-uncommented"),
        "{}",
        show(&g)
    );
    // A stale key (another list) is refused the same way.
    private_file(&d.p("followups.parent"), "1979:101,102,\n");
    assert_eq!(stdout(&d.check()).trim(), "followup-parent-uncommented");
}

#[test]
fn a_task_that_is_not_an_issue_gets_no_comment() {
    if skip() {
        return;
    }
    let d = Drive::new();
    d.minor_drive(&three());
    let o = d.file(&["--task-id", "plan/17.104"], &[]);
    assert_eq!(o.status.code(), Some(0), "{}", show(&o));
    assert!(d.comments().is_empty(), "{:?}", d.comments());
    assert!(
        stderr(&o).contains(
            "INFO: followups: the task is not an issue number; no comment lists the follow-ups"
        ),
        "{}",
        show(&o)
    );
    assert!(!d.p("followups.parent").exists());
    assert_eq!(stdout(&d.check()).trim(), "followups-ok 3");
}

// ── break_refs on BSD and GNU sed (issue #2931, GNUSED) ─────────────────────
//
// `break_refs` inserts a zero-width space after `#` before a digit, after
// `github.com/` in any letter case, and after `GH-` before a digit when the
// `GH` starts a word. GNU sed's `\b` and the `I` flag are not in BSD sed
// (macOS), which read `\b` as a literal backspace. The rules must give the
// same text with either sed, and a sed that fails must stop the output: a
// reference that was not broken would link or notify on GitHub.

/// Runs `break_refs "$1"` from the shared rules file through the one
/// isolated bash of this file. `extra_path` goes in front of its `PATH`. The
/// locale is UTF-8, as a user's is, so the function's own `LC_ALL=C` on the
/// `sed` call is what the cases with bytes outside ASCII rest on.
fn break_refs_with(input: &OsStr, extra_path: Option<&Path>) -> Output {
    let d = Drive::new();
    let rules = tools_dir().join(RULES);
    let path = extra_path.map(|dir| {
        std::env::join_paths(
            std::iter::once(dir.to_path_buf()).chain(std::env::split_paths(&d.path_env())),
        )
        .expect("a PATH with the stub folder first")
    });
    let mut env: Vec<(&str, &OsStr)> = vec![("LANG", OsStr::new("en_US.UTF-8"))];
    if let Some(path) = &path {
        env.push(("PATH", path.as_os_str()));
    }
    d.bash(
        Some("source \"$1\" && break_refs \"$2\""),
        &[rules.as_os_str(), input],
        &env,
        "",
    )
}

fn broken(input: &str) -> String {
    let o = break_refs_with(OsStr::new(input), None);
    assert!(o.status.success(), "{input:?}: {}", show(&o));
    String::from_utf8(o.stdout).expect("utf-8 output")
}

#[test]
fn break_refs_breaks_each_reference_form() {
    let cases: [(&str, String); 13] = [
        ("see #12", format!("see #{ZW}12")),
        ("#7 and #8", format!("#{ZW}7 and #{ZW}8")),
        ("a # b", "a # b".to_string()),
        (
            "https://github.com/o/r",
            format!("https://github.com/{ZW}o/r"),
        ),
        (
            "GitHub.com/o and GITHUB.COM/p",
            format!("GitHub.com/{ZW}o and GITHUB.COM/{ZW}p"),
        ),
        ("see GH-45", format!("see GH-{ZW}45")),
        ("gh-7 and Gh-12", format!("gh-{ZW}7 and Gh-{ZW}12")),
        (
            "GH-12 at the line start",
            format!("GH-{ZW}12 at the line start"),
        ),
        ("(GH-3)", format!("(GH-{ZW}3)")),
        ("fixes: GH-1,GH-2", format!("fixes: GH-{ZW}1,GH-{ZW}2")),
        ("GH-1 GH-2", format!("GH-{ZW}1 GH-{ZW}2")),
        (
            "GH-x is not a reference",
            "GH-x is not a reference".to_string(),
        ),
        ("@octocat", format!("@{ZW}octocat")),
    ];
    for (input, expected) in cases {
        assert_eq!(broken(input), expected, "{input:?}");
    }
}

#[test]
fn break_refs_leaves_gh_inside_a_longer_word_alone() {
    for input in ["GHz-1", "xGH-1", "9GH-1", "_GH-1", "ghost-1", "NGH-22"] {
        assert_eq!(broken(input), input, "{input:?}");
    }
}

/// A non-ASCII neighbour is not a word character to a portable sed, so the
/// reference is broken: the safe side. The test pins that the link is broken,
/// not that the neighbour counts as a word.
#[test]
fn break_refs_breaks_a_reference_beside_a_non_ascii_letter() {
    let out = broken("café GH-5");
    assert!(out.contains(&format!("GH-{ZW}5")), "{out:?}");
    let out = broken("éGH-5");
    assert!(out.contains(&format!("GH-{ZW}5")), "{out:?}");
}

#[cfg(unix)]
#[test]
fn break_refs_survives_input_that_is_not_utf_8() {
    use std::os::unix::ffi::OsStrExt;
    let o = break_refs_with(OsStr::from_bytes(b"bad \xff GH-9 #4"), None);
    assert!(o.status.success(), "{}", show(&o));
    let text = String::from_utf8_lossy(&o.stdout).into_owned();
    assert!(text.contains(&format!("GH-{ZW}9")), "{text:?}");
    assert!(text.contains(&format!("#{ZW}4")), "{text:?}");
}

/// A sed that exits non-zero must stop the output and fail the function.
#[cfg(unix)]
#[test]
fn break_refs_fails_closed_when_sed_fails() {
    let stubs = tempfile::tempdir().unwrap();
    crate::support::exec_stub::write_executable(
        &stubs.path().join("sed"),
        "#!/bin/sh\nprintf 'half-done GH-1'\nexit 1\n",
        0o755,
    );
    let o = break_refs_with(OsStr::new("see GH-1"), Some(stubs.path()));
    assert!(!o.status.success(), "{}", show(&o));
    assert!(
        o.stdout.is_empty(),
        "no text may leave when sed failed: {}",
        show(&o)
    );
}

/// The program text of every sed call is fixed: input only ever arrives as
/// data (issue #2931 S12).
#[test]
fn break_refs_does_not_put_its_input_in_the_sed_program() {
    let hostile = "s/x/y/e;w /dev/null\n#1 $(id) `id`";
    let out = broken(hostile);
    assert!(out.contains(&format!("#{ZW}1")), "{out:?}");
    assert!(out.contains("$(id) `id`"), "{out:?}");
}
