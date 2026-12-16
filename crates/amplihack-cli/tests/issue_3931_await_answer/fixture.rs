//! A recipe run whose one step pauses on an event through `recipe await`,
//! then runs the fake agent once the run is resumed.
//!
//! The runner stand-in (the #2535 fixture's) counts its attempts and, on an
//! attempt whose context carries `await_result`, appends one line to the fake
//! agent's invocation log. Otherwise it calls the real `amplihack recipe
//! await` with the kind and params the test gives. A fake `gh` on `PATH`
//! answers from files under the records folder, so a test makes an event
//! happen by writing a file. Nothing sleeps, polls or reads a clock.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

use serde_json::Value;

use crate::support::recipe_guide::{GuideFixture, private_dir, private_file, show, stdout};

/// The pause exit code.
pub const PAUSED: i32 = 86;

/// The step body. `KIND`, `PARAMS` and `RECIPE_PATH` come from the test.
const RUNNER_BODY: &str = r#"
n=$(( $(cat "$RECORD_DIR/attempts" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$RECORD_DIR/attempts"
printf '%s\n' "$AMPLIHACK_RUN_DIR" > "$RECORD_DIR/run_dir.$n"
if [ -n "${DIE_ON_FIRST:-}" ] && [ "$n" = 1 ]; then
  # The drive's process dies mid-step. The runner's parent is `recipe run`:
  # this keeps its stderr (the test's pipe) open, so the test sees this
  # runner exit too, then kills `recipe run` before it can record an end.
  case "$(tr '\0' ' ' < "/proc/$PPID/cmdline")" in
    *" recipe run "*) ;;
    *) echo "the runner's parent is not recipe run" > "$RECORD_DIR/die.err"; exit 1 ;;
  esac
  exec 9>"/proc/$PPID/fd/2"
  kill -KILL "$PPID"
  exit 0
fi
ctx=; prev=
for a in "$@"; do [ "$prev" = "--context-file" ] && ctx=$a; prev=$a; done
: > "$RECORD_DIR/context.$n"
[ -n "$ctx" ] && cp "$ctx" "$RECORD_DIR/context.$n"
printf '%s\n' "$@" >> "$RECORD_DIR/context.$n"
if grep -q 'await_result' "$RECORD_DIR/context.$n"; then
  echo "agent $n" >> "$RECORD_DIR/agent.log"
else
  # The step's TMPDIR is inside the run folder, so the test-home guard would
  # hide the fixture's user config: the fixture root holds HOME.
  TMPDIR="$FIXTURE_DIR" "$AMP_BIN" recipe await --kind "$KIND" --params "$PARAMS" --recipe "$RECIPE_PATH" \
    --step after-pause --owner "the operator" --question "Go on?" \
    > "$RECORD_DIR/await.out.$n" 2> "$RECORD_DIR/await.err.$n"
  rc=$?
  echo "$rc" > "$RECORD_DIR/await.rc.$n"
  if [ "$rc" != 0 ]; then
    printf '%s\n' '{"recipe_name":"issue-2535-guide","success":false,"step_results":[{"step_id":"pause","status":"error","error":"exit '"$rc"'","output":""}],"context":{}}'
    exit 1
  fi
  echo "agent $n" >> "$RECORD_DIR/agent.log"
fi
"#;

/// A fake `gh`: `pr view` prints `gh/pr.json`, a comments listing prints
/// `gh/comments.json` and a check-runs listing prints `gh/checks.json`.
const FAKE_GH: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$RECORD_DIR/gh.calls"
case "$1 $2" in
  "pr view") exec cat "$RECORD_DIR/gh/pr.json" ;;
esac
for a in "$@"; do
  case "$a" in
    */comments) exec cat "$RECORD_DIR/gh/comments.json" ;;
    */check-runs) exec cat "$RECORD_DIR/gh/check-runs.json" ;;
  esac
done
exit 2
"#;

pub struct Paused {
    pub f: GuideFixture,
    pub kind: String,
    pub params: String,
    /// More variables for `recipe run` and `recipe resume` (issue #3951).
    pub extra_env: Vec<(String, String)>,
}

impl Paused {
    /// A fixture whose step pauses on `kind` with `params`.
    pub fn new(kind: &str, params: &str) -> Self {
        let f = GuideFixture::new();
        crate::support::exec_stub::write_executable(&f.tools.join("gh"), FAKE_GH, 0o755);
        private_dir(&f.records.join("gh"));
        Self {
            f,
            kind: kind.to_string(),
            params: params.to_string(),
            extra_env: Vec::new(),
        }
    }

    fn env(&self) -> Vec<(&str, String)> {
        let mut env = vec![
            ("KIND", self.kind.clone()),
            ("PARAMS", self.params.clone()),
            ("RECIPE_PATH", self.f.recipe.display().to_string()),
        ];
        env.extend(self.extra_env.iter().map(|(k, v)| (k.as_str(), v.clone())));
        env
    }

    /// `recipe run` whose process is killed (SIGKILL) during its first
    /// step, so it records no end and writes no pause record. Returns the
    /// run folder.
    pub fn run_and_die(&self, args: &[&str]) -> PathBuf {
        let mut env = self.env();
        env.push(("DIE_ON_FIRST", "1".to_string()));
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let o = self.f.recipe_run(RUNNER_BODY, args, &env);
        assert_eq!(
            self.f.record_opt("die.err"),
            None,
            "the runner could not kill recipe run"
        );
        assert_eq!(o.status.code(), None, "recipe run was killed: {}", show(&o));
        assert_eq!(self.attempts(), 1);
        let dir = self.run_dir(1);
        assert!(self.record_bytes(&dir).is_none(), "no pause record");
        dir
    }

    /// `recipe run` of the fixture recipe, to its end.
    pub fn run(&self, args: &[&str]) -> Output {
        let env = self.env();
        let env: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
        self.f.recipe_run(RUNNER_BODY, args, &env)
    }

    /// The `recipe resume <target> --json` command, not yet started.
    pub fn resume_command(&self, target: &str) -> std::process::Command {
        let mut c = self.f.amplihack(&["recipe", "resume", target, "--json"]);
        c.env(
            "RECIPE_RUNNER_RS_PATH",
            self.f.tools.join("recipe-runner-rs"),
        )
        .env("AMPLIHACK_AGENT_BINARY", "claude");
        for (k, v) in self.env() {
            c.env(k, v);
        }
        c
    }

    /// `recipe resume <target> --json`, in a new process.
    pub fn resume(&self, target: &str) -> Output {
        self.f.run_with_stdin(self.resume_command(target), None)
    }

    /// The run folder of attempt `n`.
    pub fn run_dir(&self, n: u32) -> PathBuf {
        PathBuf::from(self.f.record(&format!("run_dir.{n}")).trim())
    }

    pub fn attempts(&self) -> u32 {
        self.f
            .record_opt("attempts")
            .map_or(0, |s| s.trim().parse().unwrap())
    }

    /// Lines in the fake agent's invocation log.
    pub fn agent_calls(&self) -> usize {
        self.f
            .record_opt("agent.log")
            .map_or(0, |s| s.lines().count())
    }

    pub fn record_bytes(&self, run_dir: &Path) -> Option<Vec<u8>> {
        fs::read(run_dir.join("await.json")).ok()
    }

    pub fn record(&self, run_dir: &Path) -> Value {
        serde_json::from_slice(&self.record_bytes(run_dir).expect("await.json")).unwrap()
    }

    /// Writes a fake `gh` answer file.
    pub fn gh(&self, name: &str, body: &str) {
        private_file(&self.f.records.join("gh").join(name), body);
    }

    /// Runs, checks the run paused, and returns its folder.
    pub fn run_to_pause(&self, args: &[&str]) -> PathBuf {
        let o = self.run(args);
        let err = self.f.record_opt("await.err.1").unwrap_or_default();
        assert_eq!(o.status.code(), Some(PAUSED), "{}\nawait: {err}", show(&o));
        assert_eq!(self.attempts(), 1, "{}", show(&o));
        assert_eq!(self.f.record("await.rc.1").trim(), "86", "{}", show(&o));
        let dir = self.run_dir(1);
        let rec = self.record(&dir);
        assert_eq!(rec["kind"], "paused");
        assert_eq!(rec["event"]["kind"].as_str(), Some(self.kind.as_str()));
        assert_eq!(rec["run_id"].as_str(), dir.file_name().unwrap().to_str());
        assert_eq!(self.agent_calls(), 0);
        dir
    }

    /// Resumes once the event has happened and checks the run finished in
    /// the same folder with `await_result` in its context.
    pub fn resume_to_end(&self, dir: &Path) -> Value {
        let run_id = dir.file_name().unwrap().to_str().unwrap().to_string();
        let o = self.resume(&run_id);
        assert!(o.status.success(), "{}", show(&o));
        let first: Value = serde_json::from_str(stdout(&o).lines().next().unwrap())
            .unwrap_or_else(|e| panic!("{e}: {}", show(&o)));
        assert_eq!(first["event"], "occurred", "{}", show(&o));
        assert_eq!(first["run_id"].as_str(), Some(run_id.as_str()));
        assert_eq!(self.attempts(), 2, "{}", show(&o));
        assert_eq!(self.run_dir(2), dir, "the resumed attempt keeps its run id");
        assert!(self.f.record("context.2").contains("await_result"));
        assert_eq!(self.agent_calls(), 1);
        assert!(self.record_bytes(dir).is_none(), "the record is consumed");
        first["result"].clone()
    }

    /// Resumes before the event and checks nothing changed.
    pub fn resume_not_yet(&self, dir: &Path) {
        let before = self.record_bytes(dir).unwrap();
        let o = self.resume(dir.file_name().unwrap().to_str().unwrap());
        assert_eq!(o.status.code(), Some(PAUSED), "{}", show(&o));
        let first: Value = serde_json::from_str(stdout(&o).trim()).unwrap();
        assert_eq!(first["event"], "not-yet");
        assert_eq!(self.record_bytes(dir).unwrap(), before, "record unchanged");
        assert_eq!(self.attempts(), 1, "nothing started");
        assert_eq!(self.agent_calls(), 0);
    }
}
