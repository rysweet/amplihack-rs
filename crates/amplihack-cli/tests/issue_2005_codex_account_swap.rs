//! Issue #2005: a recipe's Codex step that meets a usage limit goes on under
//! another account of the Codex profiles root, with its conversation.
//!
//! The accounts are folders in a temporary home. The `codex` is a stand-in
//! that answers as the app-server from `<account>.rate` and runs
//! `<account>.sh` as the step. Each account's `auth.json` is a FIFO, so a
//! read of it never ends.
#![cfg(unix)]

use crate::issue_1741_fixture::{Fixture, describe};
use crate::issue_1985_codex_agent_step_flags::{command, run, tools_dir};
use crate::issue_2001_codex_usage::mkfifo;
use crate::support::amplihack_bin::amplihack_bin;
use serde_json::{Value, json};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const ID: &str = "01a2a73f-561e-7e12-ba93-2d9d8a3efcdd";
const DAY: &str = "sessions/2026/12/24";
const PROMPT: &str = "the whole task";
const LIMIT: &str = "ERROR: You\u{2019}ve hit your usage limit. Try again later.";
const CREDITS: &str = "ERROR: Your workspace is out of credits. Add credits to continue.";

const STAND_IN: &str = r#"
account=${CODEX_HOME##*/}
if [ "$1" = app-server ]; then
  read -r _; echo '{"id":1,"result":{}}'
  read -r _; read -r _; cat "$HOME/$account.rate"
  exec cat > /dev/null
fi
printf '%s: %s\n' "$account" "${*##*final }" >> "$HOME/runs"
cat > "$HOME/$account.stdin"
. "$HOME/$account.sh"
"#;

struct Step {
    home: tempfile::TempDir,
    tools: PathBuf,
}

impl Step {
    /// `first` prints the errors of its own commands and stops on `limit`,
    /// after it wrote a conversation that opens with `meta`; `second` has 40%
    /// used and `roomy` 10%.
    fn new(limit: &str, meta: &str) -> Self {
        Self::with_ending(limit, meta, "exit 1")
    }

    fn with_ending(limit: &str, meta: &str, end: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        let tools = tools_dir(home.path(), STAND_IN);
        let step = Self { home, tools };
        for (name, used) in [("first", 100), ("second", 40), ("roomy", 10)] {
            fs::create_dir_all(step.account(name)).unwrap();
            mkfifo(&step.account(name).join("auth.json"));
            step.used(name, used);
            step.script(name, "exit 0");
        }
        step.script(
            "first",
            &format!(
                "echo 'session id: {ID}' >&2\nmkdir -p \"$CODEX_HOME/{DAY}\"\n\
                 printf '%s\\nearlier work\\n' '{meta}' > \"$CODEX_HOME/{}\"\n\
                 echo 'test result: FAILED. 3 passed; 1 failed' >&2\n\
                 echo 'cat: notes.md: No such file or directory' >&2\n\
                 printf '%s\\ntokens used\\n1,234\\n' '{limit}' >&2\n{end}",
                conversation()
            ),
        );
        step
    }

    fn account(&self, name: &str) -> PathBuf {
        self.home.path().join("accounts").join(name)
    }

    fn used(&self, name: &str, percent: u32) {
        let rate = format!(
            r#"{{"id":2,"result":{{"rateLimits":{{"primary":{{"usedPercent":{percent}}}}}}}}}"#
        );
        fs::write(self.home.path().join(format!("{name}.rate")), rate + "\n").unwrap();
    }

    fn script(&self, name: &str, body: &str) {
        fs::write(self.home.path().join(format!("{name}.sh")), body).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.home.path().join(name)).unwrap_or_default()
    }

    /// Runs the step as the recipe runner starts it, with `codex_home`.
    fn run_in(&self, codex_home: &PathBuf) -> Output {
        run(self.command(codex_home), PROMPT.as_bytes())
    }

    fn command(&self, codex_home: &PathBuf) -> Command {
        let home = self.home.path();
        let tail = ["exec", "--output-last-message", "final", "-"];
        let mut c = command(home, &self.tools, &tail);
        self.accounts(&mut c, codex_home)
            .env("AMPLIHACK_RECIPE_RUN_ID", "run-2005")
            .env("AMPLIHACK_RECIPE_LOG", home.join("recipe.log"))
            .current_dir(home);
        c
    }

    fn accounts<'a>(&self, c: &'a mut Command, codex_home: &PathBuf) -> &'a mut Command {
        c.env("CODEX_HOME", codex_home)
            .env("CODEX_PROFILES_ROOT", self.home.path().join("accounts"))
            .env("CODEX_BIN", self.tools.join("codex"))
    }

    fn runs(&self) -> Vec<String> {
        self.read("runs").lines().map(String::from).collect()
    }
}

fn conversation() -> String {
    format!("{DAY}/rollout-2026-12-24T01-00-00-{ID}.jsonl")
}

fn meta() -> String {
    format!(r#"{{"type":"session_meta","payload":{{"id":"{ID}"}}}}"#)
}

#[test]
fn a_step_at_its_limit_goes_on_under_the_account_with_most_room() {
    for (limit, reason) in [(LIMIT, "usage limit"), (CREDITS, "out of credits")] {
        let step = Step::new(limit, &meta());
        let out = step.run_in(&step.account("first"));
        assert_eq!(
            step.runs(),
            ["first: -", &format!("roomy: resume {ID} -")],
            "{out:?}"
        );
        assert!(out.status.success(), "{out:?}");
        assert_ne!(step.read("roomy.stdin"), PROMPT);
        let read = |name| fs::read_to_string(step.account(name).join(conversation())).unwrap();
        assert_eq!(read("roomy"), read("first"));
        let log = step.read("recipe.log");
        assert!(
            log.lines()
                .any(|l| ["first", "roomy", reason].iter().all(|w| l.contains(w))),
            "{log}"
        );
        for name in ["first", "roomy"] {
            use std::os::unix::fs::FileTypeExt;
            let login = fs::symlink_metadata(step.account(name).join("auth.json")).unwrap();
            assert!(login.file_type().is_fifo(), "{name}'s login was replaced");
        }
    }
}

#[test]
fn a_conversation_that_cannot_go_on_starts_again_under_the_chosen_account() {
    let unknown = Step::new(LIMIT, r#"{"type":"another_format"}"#);
    let out = unknown.run_in(&unknown.account("first"));
    assert_eq!(unknown.runs(), ["first: -", "roomy: -"], "{out:?}");
    assert_eq!(unknown.read("roomy.stdin"), PROMPT);
    assert!(!unknown.account("roomy").join("sessions").exists());

    let refused = Step::new(LIMIT, &meta());
    refused.script(
        "roomy",
        &format!(
            "case \"$*\" in *resume*) echo 'session id: {ID}' >&2; \
             echo 'ERROR: invalid_encrypted_content' >&2; exit 1;; esac; exit 0"
        ),
    );
    let out = refused.run_in(&refused.account("first"));
    assert_eq!(
        refused.runs(),
        ["first: -", &format!("roomy: resume {ID} -"), "roomy: -"],
        "{out:?}"
    );
    assert_eq!(refused.read("roomy.stdin"), PROMPT);
    assert!(out.status.success(), "{out:?}");
}

/// Keep the capacity probe available when the client removes itself. The
/// conversation reaching the new account proves the supervisor moved it.
fn missing_after_move(end: &str) {
    let step = Step::with_ending(LIMIT, &meta(), &format!("rm \"$0\" || exit 9; {end}"));
    let stub = step.tools.join("codex");
    let probe = step.tools.join("probe");
    fs::hard_link(&stub, &probe).unwrap();
    let mut c = step.command(&step.account("first"));
    c.env("CODEX_BIN", probe);
    let out = run(c, PROMPT.as_bytes());
    assert!(!stub.exists(), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(stub.to_str().unwrap()),
        "{out:?}"
    );
    assert!(
        step.account("roomy").join(conversation()).exists(),
        "{out:?}"
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("amplihack.launch.turned_away"),
        "{out:?}"
    );
}

#[test]
fn missing_codex_after_a_signal_is_a_launch_failure() {
    missing_after_move("kill -TERM $$");
}

#[test]
fn missing_codex_after_an_ordinary_limit_is_a_launch_failure() {
    missing_after_move("exit 7");
}

#[test]
fn a_resumed_client_can_exit_83_itself() {
    let step = Step::new(LIMIT, &meta());
    step.script("roomy", &format!("echo 'session id: {ID}' >&2; exit 83"));
    let out = step.run_in(&step.account("first"));
    assert_eq!(out.status.code(), Some(83), "{out:?}");
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("amplihack.launch.turned_away"),
        "{out:?}"
    );
}

#[test]
fn codex_notices_start_a_line_only_when_written_to_stderr() {
    let step = Step::new(LIMIT, &meta());
    step.used("second", 100);
    step.used("roomy", 100);
    step.script(
        "first",
        &format!("printf 'work\\n%s' '{LIMIT}' >&2; exit 7"),
    );
    let mut c = step.command(&step.account("first"));
    c.env_remove("AMPLIHACK_RECIPE_LOG");
    let out = run(c, PROMPT.as_bytes());
    assert_eq!(out.status.code(), Some(7), "{out:?}");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains(&format!("{LIMIT}\namplihack: ")),
        "{out:?}"
    );

    let out = step.run_in(&step.account("first"));
    assert!(out.stderr.ends_with(LIMIT.as_bytes()), "{out:?}");
    assert!(!step.read("recipe.log").is_empty());

    step.script("first", "printf 'last byte' >&2; exit 7");
    let mut c = step.command(&step.account("first"));
    c.env_remove("AMPLIHACK_RECIPE_LOG");
    let out = run(c, PROMPT.as_bytes());
    assert!(out.stderr.ends_with(b"last byte"), "{out:?}");
}

/// The next launch writes to stderr before its client does, and the notice
/// of the move is in the recipe log.
#[test]
fn the_next_launch_after_a_move_starts_its_own_line() {
    let step = Step::new(LIMIT, &meta());
    step.script(
        "first",
        &format!("printf 'work\\n%s' '{LIMIT}' >&2; exit 7"),
    );
    step.script("roomy", "echo 'next client' >&2");
    let out = step.run_in(&step.account("first"));
    assert!(out.status.success(), "{out:?}");
    assert_eq!(step.runs().len(), 2, "{out:?}");
    assert!(out.stderr.ends_with(b"next client\n"), "{out:?}");
    let stderr = String::from_utf8_lossy(&out.stderr);
    let (_, after) = stderr.split_once(LIMIT).expect("the client's line");
    assert!(after.starts_with("\n"), "{out:?}");
}

#[test]
fn a_step_stays_where_it_is_with_no_room_elsewhere_or_a_home_outside_the_root() {
    let full = Step::new(LIMIT, &meta());
    full.used("second", 100);
    let refusal = r#"{"id":2,"error":{"message":"not logged in"}}"#;
    fs::write(full.home.path().join("roomy.rate"), format!("{refusal}\n")).unwrap();
    let out = full.run_in(&full.account("first"));
    assert_eq!(full.runs(), ["first: -"], "{out:?}");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    let log = full.read("recipe.log");
    assert!(log.contains("\"roomy\" (not signed in)"), "{log}");

    let outside = Step::new(LIMIT, &meta());
    let home = outside.home.path().join("first");
    fs::create_dir(&home).unwrap();
    let out = outside.run_in(&home);
    assert_eq!(outside.runs(), ["first: -"], "{out:?}");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
}

#[test]
fn a_limit_line_that_does_not_close_the_run_moves_no_step() {
    let step = Step::new(LIMIT, &meta());
    step.script(
        "first",
        &format!("echo '{LIMIT}' >&2; echo 'ERROR: stream disconnected' >&2; exit 1"),
    );
    let out = step.run_in(&step.account("first"));
    assert_eq!(step.runs(), ["first: -"], "{out:?}");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
}

/// The run's `failure_cause` is what the step reported to the recipe runner.
#[test]
fn a_step_with_no_account_left_tells_the_run_of_its_usage_limit() {
    let step = Step::new(LIMIT, &meta());
    step.used("second", 100);
    step.used("roomy", 100);
    let f = Fixture::new();
    let recipe = f.root.join("one-step.yaml");
    let work = json!({"id": "work", "type": "agent", "prompt": PROMPT});
    f.write_recipe(&recipe, &json!({"name": "one-step", "steps": [work]}));
    let mut c = f.command(&recipe, &f.repo, "2005", &[]);
    let out = step
        .accounts(&mut c, &step.account("first"))
        .env("HOME", step.home.path())
        .env("AMPLIHACK_AGENT_BINARY", "codex")
        .env("CODEX_BINARY_PATH", step.tools.join("codex"))
        .env("AMPLIHACK_LAUNCHER_BINARY", amplihack_bin())
        .output()
        .unwrap();
    assert_eq!(step.runs().len(), 1, "{}", describe(&out));
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(
        result["failure_cause"]["class"], "usage_limit",
        "{result:#}"
    );
}
