//! Issue #3817: a step that stops at a spend limit while it runs on one
//! model, on a plan login, records a limit on that model for that login,
//! with the #3706 record and its ends, and hands no limit event on. The
//! rotator's #3706 rules then move the live login off for that model. A
//! credit login, and a stop whose model cannot be told, hand the spend
//! limit on for the login as before (issue #3997: a one-time event file).
//!
//! The first two tests run the real binary on the rotate fixture: a
//! private HOME and profile root, the fixture's fake `claude`, wrapped so
//! that the step's first call meets the organisation's spend-limit answer,
//! and the fixture's loopback stand-in for the usage endpoint, which
//! answers each login with the figures the test sets. The rotator runs as
//! one-shot `profile rotate` commands. The other tests run the #1618 step
//! fixture on `$HOME/.claude` with a rotate ledger naming X live, and end
//! the step's wait with a login change in `~/.claude`.
//!
//! The assertions are on the rotate ledger, the live login, the stored
//! readings and the structured fields of the wait's start event. None pins
//! the wording of a line, and none waits on a timer.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture as StepFixture, SPEND_TEXT, describe, events};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::x_is_live;
use crate::support::exec_stub::write_executable;
use crate::support::profile_rotate::{Fixture, email, private_file, text};
use crate::support::wait::{Drained, spawn_once, wait_child, wait_until};
use amplihack_utils::limit_model::LimitModel;
use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::{Child, Stdio};

/// The span of a record whose message stated no reset (#3706).
const WEEK: i64 = 7 * 86_400;
/// The prompt the step is given. The launch passes it on stdin.
const PROMPT: &str = "issue-3817-step";

/// The rotate fixture's fake `claude`, wrapped: a print-mode call that is
/// not a usage probe is the step. Its first call reads its prompt, prints
/// `$SPEND_TEXT` on stderr and fails; every later one succeeds. Every other
/// call, such as a usage probe or `--version`, goes to the fake.
const STEP_CLAUDE: &str = r#"#!/bin/sh
case " $* " in
  *" --input-format "*) exec "$REAL_CLAUDE" "$@" ;;
  *" -p "*)
    cat > /dev/null
    n=$(( $(cat "$RECORD_DIR/step.count" 2>/dev/null || echo 0) + 1 ))
    echo "$n" > "$RECORD_DIR/step.count"
    if [ "$n" -le 1 ]; then printf '%s\n' "$SPEND_TEXT" >&2; exit 1; fi
    echo "step output"
    exit 0 ;;
esac
exec "$REAL_CLAUDE" "$@"
"#;

/// What the stand-in answers for `p`: the session and all-models week, and
/// one week per `(label, used)` in `models`, all resetting in three hours.
fn answer(f: &Fixture, p: &str, session: u32, week: u32, models: &[(&str, u32)]) {
    let at = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
    let models: Vec<Value> = models
        .iter()
        .map(|(label, used)| json!({"display_name": label, "utilization": used, "resets_at": at}))
        .collect();
    let body = json!({
        "five_hour": {"utilization": session, "resets_at": at},
        "seven_day": {"utilization": week, "resets_at": at},
        "model_scoped": models,
    });
    let path = f.canned.join(format!("{}.direct.json", email(p)));
    fs::write(path, body.to_string()).unwrap();
}

/// The reading of `p` that the rotator stored, from auto-switch's
/// `usage.json`.
fn stored(f: &Fixture, p: &str) -> Value {
    let raw = fs::read(f.root.join(".auto-switch.d/usage.json")).expect("usage.json");
    let file: Value = serde_json::from_slice(&raw).unwrap();
    file["accounts"][p].clone()
}

/// The stored week of `p` whose label names `model`, if any.
fn stored_model_week(f: &Fixture, p: &str, model: LimitModel) -> Option<Value> {
    stored(f, p)["week_models"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|w| w["label"].as_str().and_then(LimitModel::parse) == Some(model))
        .cloned()
}

/// Installs the wrapped `claude` and starts the step on `$HOME/.claude`
/// with `--model <model>`, its output drained from the start.
fn start_step(f: &Fixture, model: &str) -> (Child, Drained) {
    let real = f.tools.join("claude.real");
    fs::rename(f.tools.join("claude"), &real).unwrap();
    write_executable(&f.tools.join("claude"), STEP_CLAUDE, 0o755);
    let mut c = f.cmd(&[
        "claude",
        "--subprocess-safe",
        "--",
        "-p",
        "--model",
        model,
        PROMPT,
    ]);
    c.env("SPEND_TEXT", SPEND_TEXT)
        .env("REAL_CLAUDE", &real)
        // The #1811 governor would hold the step before its limit.
        .env("AMPLIHACK_GOVERNOR", "off")
        // The wait's polls run ten times faster; nothing waits on them.
        .env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_SCALE", "10")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = spawn_once("the step", &mut c);
    let drained = Drained::start(&mut child);
    (child, drained)
}

/// The step's calls to `claude` so far.
fn step_calls(f: &Fixture) -> u32 {
    fs::read_to_string(f.records.join("step.count"))
        .map(|s| s.trim().parse().unwrap())
        .unwrap_or(0)
}

/// T1: a step on Fable meets the spend limit on the live plan login `work`.
/// The ledger holds a Fable record for `work`, no event is handed on, and the next
/// one-shot cycle moves the live login to `spare`, whose reading has room
/// for Fable, while `work`'s other figures are stored as read.
fn a_spend_stop_on_fable_moves_the_live_login(f: &Fixture, model: &str) {
    answer(f, "work", 10, 20, &[]);
    answer(f, "spare", 10, 20, &[]);
    answer(f, "extra", 50, 50, &[]);
    f.ok(&["profile", "rotate"]);
    let l = f.ledger().expect("the one-shot rotate wrote the ledger");
    assert_eq!(l["live"], "work", "{l}");

    let (mut child, drained) = start_step(f, model);
    // The step's stop is booked when the ledger holds a Fable record or a
    // limit event for `work` is handed on; the step's end means it was
    // booked as neither.
    wait_until("the step's Fable record, event or end", || {
        let booked = f
            .ledger()
            .is_some_and(|l| l["model_limits"]["work"]["Fable"].is_object())
            || !limit_events(&f.rotate_dir(), "work").is_empty();
        booked || child.try_wait().ok().flatten().is_some()
    });
    let l = f.ledger().unwrap();
    let rec = &l["model_limits"]["work"]["Fable"];
    assert!(rec.is_object(), "{l}\n{}", drained.evidence());
    assert!(rec.get("credit").is_none(), "{l}");
    assert_eq!(rec["stated"], false, "{l}");
    let span = rec["until"].as_i64().unwrap() - rec["at"].as_i64().unwrap();
    assert_eq!(span, WEEK, "{l}");
    assert!(limit_events(&f.rotate_dir(), "work").is_empty(), "{l}");
    assert_eq!(step_calls(f), 1, "the step is waiting");

    answer(f, "work", 12, 22, &[("Opus", 30)]);
    answer(f, "spare", 15, 25, &[("Fable", 40)]);
    answer(f, "extra", 100, 100, &[]);
    let rotated = f.ok(&["profile", "rotate"]);
    let l = f.ledger().unwrap();
    assert_eq!(
        l["live"],
        "spare",
        "{l}\nrotate stderr: {}",
        text(&rotated.stderr)
    );

    let status = wait_child("the step", &mut child);
    let (_, stderr) = drained.finish("the step");
    assert!(status.success(), "{status}: {}", text(&stderr));
    assert_eq!(step_calls(f), 2, "the limit, then the retry");

    let work = stored(f, "work");
    assert_eq!(work["five_hour"]["used_percentage"], 12.0, "{work}");
    assert_eq!(work["seven_day"]["used_percentage"], 22.0, "{work}");
    let opus = stored_model_week(f, "work", LimitModel::Opus).expect("work's Opus week");
    assert_eq!(opus["used_percentage"], 30.0, "{work}");
    assert!(
        stored_model_week(f, "work", LimitModel::Fable).is_none(),
        "no Fable week is stored as measured: {work}"
    );
}

#[test]
fn a_spend_stop_on_fable_records_fable_on_the_plan_login_and_the_cycle_moves_off_it() {
    let f = Fixture::new();
    a_spend_stop_on_fable_moves_the_live_login(&f, "fable");
}

/// The recipe path: a step declares the tier `strong`, which the
/// operator's tier file maps to a Fable id. The supervisor resolves it as
/// the launch does.
#[test]
fn a_tier_word_that_maps_to_a_fable_id_is_read_as_fable() {
    let f = Fixture::new();
    private_file(
        &f.home.join(".amplihack").join("model-tiers.toml"),
        "version = 1\n\n[claude.strong]\nmodel = \"claude-fable-5-2\"\n",
    );
    a_spend_stop_on_fable_moves_the_live_login(&f, "strong");
}

// --- T2 and T3: the #1618 step fixture --------------------------------------

fn step_ledger(f: &StepFixture) -> Value {
    let path = f.profiles.join(".auto-switch.d/rotate/ledger.json");
    serde_json::from_str(&fs::read_to_string(path).expect("the rotate ledger")).unwrap()
}

/// A `$HOME/.claude` step with X live, whose first call meets the spend
/// limit naming no model, carrying `--model <model>` when one is given.
/// Its wait is ended by a login change in `~/.claude`.
fn spend_stop_on_x(f: &StepFixture, model: Option<&str>) -> std::process::Output {
    fs::create_dir_all(f.home.join(".claude")).unwrap();
    x_is_live(f);
    let mut args = vec!["claude", "--subprocess-safe", "--", "-p"];
    if let Some(model) = model {
        args.extend(["--model", model]);
    }
    args.push("step");
    let mut c = f.cmd(&args);
    c.env_remove("CLAUDE_CONFIG_DIR")
        .env("LIMIT_CALLS", "1")
        .env("LIMIT_MESSAGE", SPEND_TEXT);
    let out = f.run_with_a_login_change_in(&f.home.join(".claude"), &mut c);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "the limit, then the retry");
    out
}

/// The limit events handed on for `login` under the rotate folder `rotate`
/// (issue #3997), parsed.
fn limit_events(rotate: &Path, login: &str) -> Vec<Value> {
    let Ok(entries) = fs::read_dir(rotate.join("handoff")) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| serde_json::from_slice::<Value>(&fs::read(e.path()).ok()?).ok())
        .filter(|h| h["login"] == login && h.get("kind").is_some())
        .collect()
}

/// The spend limit handed on for X as one event of kind `spend`, and no
/// record for any model.
fn assert_spend_event_and_no_model_record(f: &StepFixture, case: &str) {
    let l = step_ledger(f);
    let events = limit_events(&f.profiles.join(".auto-switch.d/rotate"), "X");
    assert_eq!(events.len(), 1, "{case}: {events:?}");
    assert_eq!(events[0]["kind"], "spend", "{case}: {events:?}");
    assert!(
        l["model_limits"].get("X").is_none(),
        "{case}: no model record on X: {l}"
    );
}

/// The `key=value` fields of the wait's `start` event.
fn start_fields(out: &std::process::Output) -> std::collections::BTreeMap<String, String> {
    let ev = events(out);
    let start = ev
        .iter()
        .find(|l| l.starts_with("start "))
        .unwrap_or_else(|| panic!("no start event: {ev:?}"));
    start
        .split_whitespace()
        .filter_map(|w| w.split_once('='))
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

/// T2: on a credit login, `--model fable` changes nothing: the spend event
/// and the credit login's wait, which a login change ends (#3627).
#[test]
fn a_credit_login_keeps_its_spend_event_and_wait_with_model_fable() {
    let f = with_profiles();
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "X"]));
    assert!(out.status.success(), "overflow add X: {}", describe(&out));
    let out = spend_stop_on_x(&f, Some("fable"));
    assert_spend_event_and_no_model_record(&f, "credit login");
    let start = start_fields(&out);
    assert_eq!(
        start.get("wait").map(String::as_str),
        Some("login_change"),
        "{start:?}"
    );
    assert_eq!(
        start.get("ends_on").map(String::as_str),
        Some("login_change"),
        "{start:?}"
    );
}

/// T3: on a plan login, a stop whose model cannot be told keeps the spend
/// event: with no `--model`, and with a model that names none of the models
/// a limit names.
#[test]
fn a_spend_stop_whose_model_cannot_be_told_keeps_the_spend_event() {
    for model in [None, Some("haiku")] {
        let f = with_profiles();
        spend_stop_on_x(&f, model);
        assert_spend_event_and_no_model_record(&f, &format!("--model {model:?}"));
    }
}
