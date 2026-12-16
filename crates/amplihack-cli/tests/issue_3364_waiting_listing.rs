//! Issue #3364: a run that waits for its owner leaves `waiting.json` in its
//! run folder, and `amplihack recipe waiting` lists it; a run that ends with
//! open decisions leaves `open-decisions.json`, listed until guidance answers
//! it or its pull request is merged or closed.
//!
//! The turn tool is the bundle's `autodrive_goal_turn.sh wait-owner`, run as
//! a step of a real `amplihack recipe run` (the #2535 fixture's runner
//! stand-in), so the run is live with its own run folder, process record and
//! guidance folder. `AMPLIHACK_BIN` points the turn tool at a wrapper that
//! blocks on a FIFO before it starts the real `amplihack recipe guidance
//! wait`: the FIFO open is the rendezvous, so the waiting record has been
//! written when the test reads it. No sleep, poll or timer.
//!
//! The tests compare JSON fields, paths, counts and exit codes, never wording.
//! The open-decisions record is written by an agent step whose output cannot
//! be run deterministically, so its test writes a record of the shape that
//! step is asked for and checks what the listing does with it.

#![cfg(target_os = "linux")]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::fifo_release;
use crate::support::recipe_guide::{GuideFixture, PR_URL, private_dir, private_file, show, stdout};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};

const SESSION: &str = "build-3364-waiting";
const OWNER: &str = "the operator";
const QUESTION: &str = "Merge now, or wait for the second review?";

/// Blocks `recipe guidance wait` on a FIFO, then runs the real binary.
/// Instance `a` waits for instance `b`; `b` opens `a`'s FIFO (which returns
/// once `a` is blocked on it), then blocks on the test's FIFO, so when the
/// test's open returns both turn tools have written their record.
const WAIT_WRAPPER: &str = r#"#!/bin/sh
case "$1 $2 $3" in
  "recipe guidance wait")
    case "${INSTANCE:-}" in
      a) read _ < "$FIFO_A" ;;
      b) exec 3> "$FIFO_A"; read _ < "$RELEASE_FIFO"; exec 3>&- ;;
      *) read _ < "$RELEASE_FIFO" ;;
    esac ;;
esac
exec "$AMP_BIN" "$@"
"#;

/// The turn tool with the turn's environment. `$1` names the instance.
/// Without the run's saved inputs the run cannot pause (#3931), so the
/// wait-owner turn takes the blocking owner wait these tests cover.
const TURN: &str = r#"
turn() {
  rm -f -- "$AMPLIHACK_RUN_DIR/resume-context.json"
  INSTANCE="$1" AUTODRIVE_STATE_DIR="$ASTATE" AMPLIHACK_BIN="$WAIT_BIN" AMPLIHACK_RECIPE_LOG="$RUN_LOG" \
    bash "$TURN_TOOL" wait-owner "$ASTATE/turns/001" > "$RECORD_DIR/turn.out.$1" 2> "$RECORD_DIR/turn.err.$1"
  echo $? > "$RECORD_DIR/turn.rc.$1"
}
"#;

fn turn_tool() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../amplifier-bundle/tools/autodrive_goal_turn.sh")
}

struct Drive {
    f: GuideFixture,
    astate: PathBuf,
    run_log: PathBuf,
}

/// A fixture with one turn folder whose decision is `wait-owner`.
fn drive() -> Drive {
    let f = GuideFixture::new();
    let astate = f.root.join("astate");
    let turn = astate.join("turns").join("001");
    for d in [&astate, &astate.join("turns"), &turn] {
        private_dir(d);
    }
    private_file(
        &turn.join("reading.json"),
        json!({"schema_version": 1, "goal": {"summary": "s"}, "guidance_newest": ""}).to_string(),
    );
    private_file(
        &turn.join("decision.json"),
        json!({"action": "wait-owner", "args": {"owner": OWNER, "question": QUESTION}, "why": "w"})
            .to_string(),
    );
    let run_log = f.root.join("run.log");
    private_file(&run_log, "");
    crate::support::exec_stub::write_executable(
        &f.tools.join("wait-amplihack"),
        WAIT_WRAPPER,
        0o755,
    );
    Drive { f, astate, run_log }
}

impl Drive {
    /// Starts `recipe run` with `body` and returns once it is blocked on
    /// `release`, its process record is written and the session log that
    /// names the run is written.
    fn start(&self, body: &str, release: &Path, fifo_a: &Path) -> (fifo_release::Live, PathBuf) {
        let tool = turn_tool();
        let wait_bin = self.f.tools.join("wait-amplihack");
        let command = self.f.recipe_run_command(
            &format!("{TURN}{body}"),
            &[],
            &[
                ("ASTATE", self.astate.to_str().unwrap()),
                ("RUN_LOG", self.run_log.to_str().unwrap()),
                ("TURN_TOOL", tool.to_str().unwrap()),
                ("WAIT_BIN", wait_bin.to_str().unwrap()),
                ("RELEASE_FIFO", release.to_str().unwrap()),
                ("FIFO_A", fifo_a.to_str().unwrap()),
            ],
        );
        let live = fifo_release::start(command, release, "amplihack recipe run");
        let run_dir = self.f.runs().join(self.f.record("run_id.run").trim());
        let corr = self.f.record("corr_id.run");
        // #3939: the stand-in can block before `recipe run` has written the
        // process record that makes the run live. If `recipe run` exits
        // first, the wait panics rather than hangs.
        crate::support::process_record::wait_for(&run_dir, corr.trim(), live.pid());
        let pointer = GuideFixture::pointer(corr.trim(), Some(&run_dir));
        self.f.session_log_from_pointer(SESSION, &pointer);
        (live, run_dir)
    }

    fn fifo(&self, name: &str) -> PathBuf {
        let p = self.f.root.join(name);
        fifo_release::mkfifo(&p);
        p
    }
}

/// `amplihack recipe waiting --json`, parsed.
fn listing(f: &GuideFixture) -> Vec<Value> {
    let o = f.run_with_stdin(f.amplihack(&["recipe", "waiting", "--json"]), None);
    assert!(o.status.success(), "{}", show(&o));
    serde_json::from_str::<Vec<Value>>(stdout(&o).trim())
        .unwrap_or_else(|e| panic!("{e}: {}", show(&o)))
}

fn for_dir<'a>(items: &'a [Value], dir: &Path) -> Vec<&'a Value> {
    items
        .iter()
        .filter(|i| i["run_dir"] == dir.display().to_string())
        .collect()
}

fn read_json(p: &Path) -> Value {
    serde_json::from_str(&fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
        .unwrap()
}

#[test]
fn a_wait_owner_turn_writes_the_record_before_it_blocks_and_the_listing_drops_it_once_guidance_arrives()
 {
    let d = drive();
    let release = d.fifo("release.fifo");
    let fifo_a = d.fifo("a.fifo");
    let body = r#"turn one
"$AMP_BIN" recipe waiting --json > "$RECORD_DIR/after.json" 2> "$RECORD_DIR/after.err"
"#;
    let (mut live, run_dir) = d.start(body, &release, &fifo_a);

    let record = read_json(&run_dir.join("waiting.json"));
    assert_eq!(record["kind"], "waiting");
    assert_eq!(record["owner"], OWNER);
    assert_eq!(record["question"], QUESTION);
    assert_eq!(record["turn"], "001");
    assert_eq!(record["run_id"], d.f.record("run_id.run").trim());
    assert!(record["started_at"].as_str().is_some_and(|s| !s.is_empty()));
    assert_eq!(
        fs::read_to_string(&d.run_log).unwrap().lines().count(),
        1,
        "the run log gains one line when the wait begins"
    );

    let items = listing(&d.f);
    let mine = for_dir(&items, &run_dir);
    assert_eq!(mine.len(), 1, "{items:?}");
    assert_eq!(mine[0]["kind"], "waiting");
    assert_eq!(mine[0]["owner"], OWNER);
    assert_eq!(mine[0]["class"], "owner");
    assert_eq!(mine[0]["question"], QUESTION);
    assert!(
        mine[0]["age_seconds"].as_i64().is_some_and(|a| a >= 0),
        "{:?}",
        mine[0]
    );

    let text =
        d.f.run_with_stdin(d.f.amplihack(&["recipe", "waiting"]), None);
    assert!(text.status.success(), "{}", show(&text));
    let lines: Vec<String> = stdout(&text).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let fields: Vec<&str> = lines[0].split('\t').collect();
    assert_eq!(fields.len(), 6, "{lines:?}");
    assert_eq!(fields[0], "waiting");
    assert_eq!(fields[1], "owner");
    assert_eq!(fields[3], OWNER);
    assert_eq!(fields[5], d.f.record("run_id.run").trim());

    let o = d.f.guide_text(&[SESSION], "Merge it.");
    assert!(o.status.success(), "{}", show(&o));
    let out = live.finish();
    assert!(out.status.success(), "{}", show(&out));
    assert_eq!(
        d.f.record("turn.rc.one").trim(),
        "0",
        "{}",
        d.f.record("turn.err.one")
    );
    assert_eq!(
        read_json(&d.astate.join("turns/001/result.json"))["outcome"],
        "guidance-arrived"
    );
    assert!(
        !run_dir.join("waiting.json").exists(),
        "the record is removed when the wait returns"
    );
    let after: Vec<Value> = serde_json::from_str(d.f.record("after.json").trim()).unwrap();
    assert!(
        for_dir(&after, &run_dir).is_empty(),
        "listed while still live after guidance arrived: {after:?}"
    );
    assert_eq!(fs::read_to_string(&d.run_log).unwrap().lines().count(), 1);
}

#[test]
fn a_run_waiting_for_its_owner_is_listed_once_though_two_turn_tools_wait() {
    let d = drive();
    let release = d.fifo("release.fifo");
    let fifo_a = d.fifo("a.fifo");
    let body = "turn a & pa=$!\nturn b & pb=$!\nwait $pa\nwait $pb\n";
    let (mut live, run_dir) = d.start(body, &release, &fifo_a);

    let items = listing(&d.f);
    let mine = for_dir(&items, &run_dir);
    assert_eq!(mine.len(), 1, "{items:?}");
    assert_eq!(mine[0]["kind"], "waiting");

    let o = d.f.guide_text(&[SESSION], "Merge it.");
    assert!(o.status.success(), "{}", show(&o));
    let out = live.finish();
    assert!(out.status.success(), "{}", show(&out));
    for i in ["a", "b"] {
        assert_eq!(
            d.f.record(&format!("turn.rc.{i}")).trim(),
            "0",
            "{}",
            d.f.record(&format!("turn.err.{i}"))
        );
    }
    assert!(!run_dir.join("waiting.json").exists());
}

/// #3599: the goal loop's record for a wait that no owner answers is listed
/// with its class, service and account, and with no owner or question.
#[test]
fn a_class_wait_is_listed_with_its_class_service_and_account_and_no_owner() {
    let d = drive();
    let release = d.fifo("release.fifo");
    let fifo_a = d.fifo("a.fifo");
    let body = r#"printf '%s' '{"kind":"waiting","class":"usage_limit","service":"codex","account":"acct-b","target":"","turn":"002","started_at":"2026-11-26T09:00:00Z"}' > "$AMPLIHACK_RUN_DIR/waiting.json"
read _ < "$RELEASE_FIFO"
rm -f "$AMPLIHACK_RUN_DIR/waiting.json"
"#;
    let (mut live, run_dir) = d.start(body, &release, &fifo_a);

    let items = listing(&d.f);
    let mine = for_dir(&items, &run_dir);
    assert_eq!(mine.len(), 1, "{items:?}");
    assert_eq!(mine[0]["kind"], "waiting");
    assert_eq!(mine[0]["class"], "usage_limit");
    assert_eq!(mine[0]["service"], "codex");
    assert_eq!(mine[0]["account"], "acct-b");
    assert_eq!(mine[0]["owner"], "");
    assert_eq!(mine[0]["question"], "");

    let text =
        d.f.run_with_stdin(d.f.amplihack(&["recipe", "waiting"]), None);
    assert!(text.status.success(), "{}", show(&text));
    let lines: Vec<String> = stdout(&text).lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    let fields: Vec<&str> = lines[0].split('\t').collect();
    assert_eq!(fields.len(), 6, "{lines:?}");
    assert_eq!(fields[1], "usage_limit");
    assert!(fields[3].starts_with("codex"), "{lines:?}");
    assert!(fields[3].contains("acct-b"), "{lines:?}");

    let out = live.finish();
    assert!(out.status.success(), "{}", show(&out));
}

#[test]
fn the_fallback_hand_off_leaves_no_waiting_record() {
    // No guidance folder is listed and no target is named, so the real
    // `recipe guidance wait` cannot arm a wake and exits 3.
    let d = drive();
    let run_dir = d.f.make_run("3364-fallback-run", "corr-3364-fallback");
    let goal_tool = d.f.tools.join("goal-tool.sh");
    crate::support::exec_stub::write_executable(
        &goal_tool,
        "#!/bin/bash\n[ \"$1\" = publish ] && cp -- \"$2\" \"$FIXTURE_DIR/published.md\"\n",
        0o755,
    );
    let tool = turn_tool();
    let td = d.astate.join("turns/001");
    let mut c = d.f.amplihack_at(
        Path::new("/bin/bash"),
        &[tool.to_str().unwrap(), "wait-owner", td.to_str().unwrap()],
    );
    c.env("AUTODRIVE_STATE_DIR", &d.astate)
        .env("AMPLIHACK_BIN", amplihack_bin())
        .env("AMPLIHACK_RUN_DIR", &run_dir)
        .env("AMPLIHACK_RUN_ID", "3364-fallback-run")
        .env("AMPLIHACK_RECIPE_LOG", &d.run_log)
        .env("AUTODRIVE_GOAL_TOOL", &goal_tool)
        .env_remove("AMPLIHACK_RUN_GUIDANCE_DIRS");
    let o = d.f.run_with_stdin(c, None);
    assert!(o.status.success(), "{}", show(&o));
    let result = read_json(&td.join("result.json"));
    assert_eq!(result["outcome"], "ended", "{result}");
    assert_eq!(result["end"], "handoff", "{result}");
    assert!(
        d.f.root.join("published.md").is_file(),
        "the hand-off was published"
    );
    assert!(!run_dir.join("waiting.json").exists());
    assert_eq!(fs::read_to_string(&d.run_log).unwrap().lines().count(), 1);
}

#[test]
fn a_waiting_record_left_in_a_run_that_is_not_live_is_not_listed() {
    let f = GuideFixture::new();
    let ended = f.make_run("3364-ended-run", "corr-3364-ended");
    let mut report = read_json(&ended.join("run.json"));
    report["ended_at"] = "2026-11-26T10:00:00Z".into();
    report["outcome"] = "success".into();
    private_file(&ended.join("run.json"), report.to_string());
    // Not ended, but no runner is alive for it.
    let gone = f.make_run("3364-gone-run", "corr-3364-gone");
    let mut pointers = Vec::new();
    for (dir, corr) in [(&ended, "corr-3364-ended"), (&gone, "corr-3364-gone")] {
        private_file(
            &dir.join("waiting.json"),
            json!({"kind": "waiting", "run_id": corr, "target": "", "owner": OWNER,
                   "question": QUESTION, "turn": "001", "started_at": "2026-11-26T09:00:00Z"})
            .to_string(),
        );
        pointers.push(GuideFixture::pointer(corr, Some(dir)));
    }
    f.session_log_from_pointers(SESSION, &pointers);
    assert!(
        listing(&f).iter().all(|i| i["kind"] != "waiting"),
        "{:?}",
        listing(&f)
    );
    let text = f.run_with_stdin(f.amplihack(&["recipe", "waiting"]), None);
    assert!(text.status.success(), "{}", show(&text));
    assert!(stdout(&text).trim().is_empty(), "{}", show(&text));
}

/// A stand-in `gh` that reports the state in `$FIXTURE_DIR/pr_state`, or
/// fails when it holds `fail`.
const FAKE_GH_STATE: &str = r#"#!/bin/sh
s="$(cat "$FIXTURE_DIR/pr_state")"
[ "$s" = fail ] && exit 1
printf '{"state":"%s"}\n' "$s"
"#;

fn open_decisions(f: &GuideFixture, folder: &str, target: &str) -> PathBuf {
    let dir = f.make_run(folder, &format!("corr-{folder}"));
    private_file(
        &dir.join("open-decisions.json"),
        json!({"kind": "open-decisions", "run_id": folder, "target": target,
               "questions": [QUESTION, "Keep the old flag?"],
               "where": [format!("{target}#issuecomment-1")],
               "created_at": "2026-01-01T00:00:00Z"})
        .to_string(),
    );
    dir
}

#[test]
fn an_open_decisions_record_is_listed_until_guidance_answers_it_or_the_pull_request_closes() {
    let f = GuideFixture::new();
    crate::support::exec_stub::write_executable(&f.tools.join("gh"), FAKE_GH_STATE, 0o755);
    let state = |s: &str| fs::write(f.root.join("pr_state"), s).unwrap();
    let pr8 = PR_URL.replace("/7", "/8");
    let answered = open_decisions(&f, "3364-open-a", PR_URL);
    let other = open_decisions(&f, "3364-open-b", &pr8);

    state("OPEN");
    let items = listing(&f);
    for dir in [&answered, &other] {
        let mine = for_dir(&items, dir);
        assert_eq!(mine.len(), 1, "{items:?}");
        assert_eq!(mine[0]["kind"], "open-decisions");
        assert_eq!(mine[0]["questions"].as_array().map(Vec::len), Some(2));
        assert_eq!(mine[0]["where"].as_array().map(Vec::len), Some(1));
        assert_eq!(mine[0]["pr_state"], "OPEN");
        assert!(mine[0]["age_seconds"].as_i64().is_some_and(|a| a > 0));
    }

    state("fail");
    let items = listing(&f);
    assert_eq!(for_dir(&items, &answered).len(), 1, "{items:?}");
    assert_eq!(for_dir(&items, &answered)[0]["pr_state"], "unknown");

    for closed in ["CLOSED", "MERGED"] {
        state(closed);
        let items = listing(&f);
        assert!(
            for_dir(&items, &answered).is_empty() && for_dir(&items, &other).is_empty(),
            "{items:?}"
        );
    }

    state("OPEN");
    let o = f.guide_text(&["3364-open-a"], "Keep the old flag.");
    assert!(o.status.success(), "{}", show(&o));
    let items = listing(&f);
    assert!(
        for_dir(&items, &answered).is_empty(),
        "answered by guidance: {items:?}"
    );
    assert_eq!(for_dir(&items, &other).len(), 1, "{items:?}");
}

/// Issue #3600. A stand-in `gh` that declines the pull request read with a
/// secondary limit and no `Retry-After`, and whose rate-limit lookup shows
/// requests remaining, so neither gives a retry deadline. Each call is
/// logged in `$RECORD_DIR/gh.calls`.
const DECLINING_GH: &str = r#"#!/bin/bash
printf '%s\n' "$*" >> "$RECORD_DIR/gh.calls"
case "$*" in
  "api rate_limit")
    printf '{"resources":{"core":{"remaining":10,"reset":%s}}}\n' "$(( $(date +%s) + 30 ))" ;;
  *repos/o/r/pulls/7*)
    printf 'HTTP/2.0 429\r\nX-RateLimit-Remaining: 10\r\n\r\n'
    echo 'gh: secondary rate limit (HTTP 429)' >&2
    exit 1 ;;
  *) echo "stand-in gh: unexpected call: $*" >&2; exit 1 ;;
esac
"#;

const READING_CLOCK: &str = r#"#!/bin/sh
if [ "$#" -eq 1 ] && [ "$1" = +%s ]; then echo 1796299200; exit 0; fi
exec /usr/bin/date "$@"
"#;

/// A goal reading's GitHub read, through the bundle's own helpers, with the
/// guidance wait every goal reading defines.
const READING: &str = r#"set -uo pipefail
. "$TOOLS_DIR/autodrive_goal_lib.sh" || exit 2
. "$TOOLS_DIR/workflow_gh_retry.sh" || exit 2
GH_READ_DIR="$(mktemp -d "$FIXTURE_DIR/reading.XXXXXX")" || exit 1
trap 'gh_goal_cancel; goal_read_waiting_clear; rm -rf -- "$GH_READ_DIR"' EXIT
GUIDANCE_SINCE=""
GUIDANCE_TARGET=""
gh_rate_limit_guidance() { goal_read_guidance; }
gh_goal_read core true api --include repos/o/r/pulls/7
echo "$?" > "$RECORD_DIR/reading.rc"
"#;

#[test]
fn a_readings_guidance_wait_after_a_declined_read_is_listed_with_its_class_and_resource() {
    let d = drive();
    let release = d.fifo("release.fifo");
    let reading = d.f.root.join("reading.sh");
    fs::write(&reading, READING).unwrap();
    crate::support::exec_stub::write_executable(&d.f.tools.join("gh"), DECLINING_GH, 0o755);
    crate::support::exec_stub::write_executable(&d.f.tools.join("date"), READING_CLOCK, 0o755);
    let tools = turn_tool().parent().unwrap().to_path_buf();
    let wait_bin = d.f.tools.join("wait-amplihack");
    let body = r#"unset AMPLIHACK_HOME CODEX_HOME
AMPLIHACK_BIN="$WAIT_BIN" AMPLIHACK_RECIPE_LOG="$RUN_LOG" bash "$READING" 2> "$RECORD_DIR/reading.err"
"#;
    let mut command = d.f.recipe_run_command(
        body,
        &[],
        &[
            ("RUN_LOG", d.run_log.to_str().unwrap()),
            ("TOOLS_DIR", tools.to_str().unwrap()),
            ("WAIT_BIN", wait_bin.to_str().unwrap()),
            ("READING", reading.to_str().unwrap()),
            ("RELEASE_FIFO", release.to_str().unwrap()),
        ],
    );
    command
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    let mut live = fifo_release::start(command, &release, "amplihack recipe run");
    let run_dir = d.f.runs().join(d.f.record("run_id.run").trim());
    let pointer = GuideFixture::pointer(d.f.record("corr_id.run").trim(), Some(&run_dir));
    d.f.session_log_from_pointer(SESSION, &pointer);

    // Everything is read while the wait is pending, and the wait is released
    // before any assertion, so a failure cannot leave the run blocked.
    let record: Option<Value> = fs::read_to_string(run_dir.join("waiting.json"))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok());
    let log_lines = fs::read_to_string(&d.run_log).unwrap().lines().count();
    let mut json_command = d.f.amplihack(&["recipe", "waiting", "--json"]);
    json_command
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    let json_out = d.f.run_with_stdin(json_command, None);
    let items: Vec<Value> = serde_json::from_str(stdout(&json_out).trim()).unwrap();
    let mut text_command = d.f.amplihack(&["recipe", "waiting"]);
    text_command
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    let text = d.f.run_with_stdin(text_command, None);
    let mut guide_command = d.f.amplihack(&["recipe", "guide", SESSION, "-"]);
    guide_command
        .env_remove("AMPLIHACK_HOME")
        .env_remove("CODEX_HOME");
    let o =
        d.f.run_with_stdin(guide_command, Some(b"Read GitHub again later."));
    let out = live.finish();
    assert!(o.status.success(), "{}", show(&o));
    assert!(out.status.success(), "{}", show(&out));

    let record = record.expect("waiting.json while the reading waits for guidance");
    assert_eq!(record["kind"], "waiting");
    assert_eq!(record["class"], "github-rate-limit");
    assert_eq!(record["resource"], "core");
    assert_eq!(record["run_id"], d.f.record("run_id.run").trim());
    assert_eq!(
        log_lines, 1,
        "the run log gains one line when the wait begins"
    );
    let mine = for_dir(&items, &run_dir);
    assert_eq!(mine.len(), 1, "{items:?}");
    assert_eq!(mine[0]["kind"], "waiting");
    assert_eq!(mine[0]["class"], "github-rate-limit");
    assert_eq!(mine[0]["resource"], "core");
    assert!(mine[0]["service"].is_null());
    assert!(mine[0]["account"].is_null());
    assert!(text.status.success(), "{}", show(&text));
    let line = stdout(&text);
    let fields: Vec<&str> = line.trim_end().split('\t').collect();
    assert_eq!(fields.len(), 6, "{line}");
    assert_eq!(fields[1], "github-rate-limit");
    assert!(fields[3].contains("core"), "{line}");
    assert_ne!(fields[4], record["question"].as_str().unwrap());
    assert!(
        !run_dir.join("waiting.json").exists(),
        "the record is removed when the wait returns"
    );
    // Guidance ends the wait, and the read reports the decline as unresolved.
    assert_eq!(
        d.f.record("reading.rc").trim(),
        "1",
        "{}",
        d.f.record("reading.err")
    );
    let calls = d.f.record("gh.calls");
    assert_eq!(calls.lines().filter(|c| c.contains("pulls/7")).count(), 1);
    assert_eq!(calls.lines().filter(|c| *c == "api rate_limit").count(), 1);
}

#[test]
fn reading_wait_cleanup_preserves_a_replacement_record() {
    let f = GuideFixture::new();
    crate::support::exec_stub::write_executable(&f.tools.join("date"), READING_CLOCK, 0o755);
    let tools = turn_tool().parent().unwrap().to_path_buf();
    let script = r#"
set -euo pipefail
. "$TOOLS_DIR/autodrive_goal_lib.sh"
GH_READ_DIR="$FIXTURE_DIR"
AMPLIHACK_RUN_DIR="$FIXTURE_DIR"
GUIDANCE_SINCE=""
GUIDANCE_TARGET=""
GH_READ_DECLINED_RESOURCE=core
gh_goal_command() {
  if [ -n "$REPLACEMENT" ]; then
    printf '%s\n' "$REPLACEMENT" | goal_atomic_write "$AMPLIHACK_RUN_DIR/waiting.json"
  fi
  printf '%s\n' '{"event":"guidance","entry":"20260101T000000.000000000Z-1-0.md"}'
}
goal_read_guidance
"#;
    for replacement in [
        None,
        Some(json!({"kind":"waiting", "owner":"the operator", "question":"Continue?"})),
        Some(json!({"kind":"waiting", "class":"usage_limit", "service":"codex"})),
        Some(json!({"kind":"waiting", "class":"github-rate-limit", "resource":"graphql"})),
    ] {
        let mut command = f.amplihack_at(Path::new("/bin/bash"), &["-c", script]);
        command
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME")
            .env("TOOLS_DIR", &tools)
            .env(
                "REPLACEMENT",
                replacement
                    .as_ref()
                    .map(Value::to_string)
                    .unwrap_or_default(),
            );
        let out = f.run_with_stdin(command, None);
        assert!(out.status.success(), "{}", show(&out));
        let path = f.root.join("waiting.json");
        match replacement {
            None => assert!(!path.exists()),
            Some(expected) => assert_eq!(read_json(&path), expected),
        }
    }
}

/// A `recipe run` that exits before it writes its process record fails the
/// wait at once; it does not leave the test blocked.
#[test]
#[should_panic(expected = "exited before it wrote")]
fn the_process_record_wait_fails_when_the_run_exits_without_a_record() {
    let run_dir = tempfile::tempdir().unwrap();
    let mut child = std::process::Command::new("true").spawn().unwrap();
    let pid = child.id();
    // Not reaped until the wait is over, so the pid cannot be reused.
    let waited = std::panic::catch_unwind(|| {
        crate::support::process_record::wait_for(run_dir.path(), "r", pid);
    });
    child.wait().unwrap();
    if let Err(panic) = waited {
        std::panic::resume_unwind(panic);
    }
}
