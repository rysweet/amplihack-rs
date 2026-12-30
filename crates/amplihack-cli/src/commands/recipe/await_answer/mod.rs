//! Issue #3931: pausing a recipe run on an event, with no process left.
//!
//! `amplihack recipe await --kind K --params JSON ...` checks the event once.
//! When it has already happened, it prints
//! `{"event":"occurred","kind":K,"result":...}` and exits 0, so the step goes on.
//! A resumed run gets the same object as `await_result`. With `--answered`
//! a step first takes its own recorded answer from the answered-pause
//! record ([`answered`]); otherwise it accepts the `--answered` value only
//! when its `for` is this step's pause identity (issue #3951).
//! Otherwise it writes the pause record, `<run folder>/await.json`
//! ([`record`]), prints `{"event":"paused",...}` and exits [`PAUSED_EXIT`].
//! With `--pause-if-answered` it writes the record and exits
//! [`PAUSED_EXIT`] even when the event has already happened
//! (`"occurred":true`), so `recipe resume` starts the run again at once.
//! Every layer above (the goal loop, the drive recipe, `recipe run`) passes
//! that code up as a pause, not a failure, and ends. Nothing waits: no
//! sleep, timer or interval exists in this path. `recipe resume` checks the
//! event once more when something outside calls it.
//!
//! The contract is docs/reference/await-answer.md.

pub(crate) mod answered;
pub(crate) mod close;
pub(crate) mod event;
pub(crate) mod failed_drive;
mod limit;
mod liveness;
pub(crate) mod record;
pub(crate) mod resume;
pub(crate) mod resume_inputs;
pub(crate) mod sources;

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Map, Value, json};

use crate::cli_subcommands::AwaitArgs;
use crate::command_error::exit_error;
use crate::commands::cleanup::run_dir::now_rfc3339;
use crate::run_guidance::sanitize::sanitize_line;
use event::{
    CheckCtx, Outcome, answer_mark_now, check_once, guidance_mark_now, mark_missing,
    unread_is_not_yet, validate,
};
use record::{
    AWAIT_CONTEXT_FILE, AwaitRecord, EventSpec, KIND_PAUSED, Resume, VERSION, pause_identity,
};

/// The exit code of a paused run. 75, 79 and 81 are taken; 86 is not.
pub const PAUSED_EXIT: i32 = 86;

/// The one shape of `await_result`: what a step prints when its event has
/// happened, and what a resumed run is given. `pause_for` is the pause
/// identity of the step ([`record::pause_identity`]).
pub(crate) fn occurred_value(kind: &str, result: Value, pause_for: Value) -> Value {
    json!({"event": "occurred", "kind": kind, "result": result, "for": pause_for})
}
/// The correlation id of the current attempt, set by `recipe run`.
const ATTEMPT_ENV: &str = "AMPLIHACK_RECIPE_RUN_ID";
/// The run folder of the current run.
pub(crate) const RUN_DIR_ENV: &str = "AMPLIHACK_RUN_DIR";
/// The largest `--params` accepted, in bytes.
const MAX_PARAMS_BYTES: usize = 32 * 1024;

/// `amplihack recipe await`.
pub fn run_await(args: AwaitArgs) -> Result<()> {
    match pause(&args) {
        Ok((code, line)) => {
            println!("{line}");
            if code == 0 {
                Ok(())
            } else {
                Err(exit_error(code))
            }
        }
        Err(error) => {
            eprintln!("{}", sanitize_line(&format!("recipe await: {error:#}")));
            Err(exit_error(1))
        }
    }
}

fn env_or(flag: &Option<String>, var: &str) -> String {
    flag.clone()
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var(var).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default()
}

/// The event params: `--params`, with the question flags filled in for a
/// `question`.
fn params_of(args: &AwaitArgs) -> Result<Value> {
    let raw = args.params.as_deref().unwrap_or("{}");
    if raw.len() > MAX_PARAMS_BYTES {
        bail!("--params is larger than {MAX_PARAMS_BYTES} bytes");
    }
    let mut params: Value = serde_json::from_str(raw).context("--params is not JSON")?;
    let Some(map) = params.as_object_mut() else {
        bail!("--params must be a JSON object");
    };
    if args.kind == "question" {
        for (key, value) in [
            ("question", &args.question),
            ("owner", &args.owner),
            ("target", &args.target),
        ] {
            if let Some(value) = value.as_ref().filter(|v| !v.is_empty()) {
                map.entry(key).or_insert_with(|| json!(value));
            }
        }
    }
    Ok(params)
}

/// The recipe and working folder `run.json` names, or empty strings.
fn run_defaults(run_dir: &Path) -> (String, String) {
    crate::commands::cleanup::run_dir::read_capped_nofollow(
        &run_dir.join("run.json"),
        record::MAX_CONTEXT_BYTES,
    )
    .ok()
    .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
    .map(|run| {
        let field = |key: &str| {
            run.get(key)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        (field("recipe"), field("cwd"))
    })
    .unwrap_or_default()
}

/// The context to save: the object in `--context-file`, or none.
fn context_of(path: Option<&Path>) -> Result<Option<Map<String, Value>>> {
    let Some(path) = path else {
        return Ok(None);
    };
    let bytes =
        crate::commands::cleanup::run_dir::read_capped_nofollow(path, record::MAX_CONTEXT_BYTES)
            .with_context(|| format!("cannot read --context-file {}", path.display()))?;
    match serde_json::from_slice(&bytes) {
        Ok(Value::Object(map)) => Ok(Some(map)),
        _ => bail!("--context-file must hold one JSON object"),
    }
}

/// Issue #3951: the answer this step already has in a resumed run, only
/// with `--answered`. First the answered-pause record's entry for this
/// pause not yet used in this attempt. When the record names this pause
/// but every entry is used in this attempt, nothing: one answer is counted
/// once. When it names it not at all, the `--answered` value, when its
/// `for` is this pause.
fn answered_already(args: &AwaitArgs, pause_for: &Value) -> Result<Option<Value>> {
    let Some(given) = args.answered.as_deref() else {
        return Ok(None);
    };
    let run_dir = PathBuf::from(env_or(&args.run_dir, RUN_DIR_ENV));
    if run_dir.is_absolute() {
        let attempt = std::env::var(ATTEMPT_ENV).unwrap_or_default();
        match answered::take(&run_dir, pause_for, &attempt)? {
            answered::Taken::Value(value) => return Ok(Some(value)),
            answered::Taken::Spent => return Ok(None),
            answered::Taken::None => {}
        }
    }
    let Ok(value) = serde_json::from_str::<Value>(given.trim()) else {
        return Ok(None);
    };
    let matches = value.get("event").and_then(Value::as_str) == Some("occurred")
        && value.get("kind").and_then(Value::as_str) == Some(args.kind.as_str())
        && value.get("for") == Some(pause_for);
    Ok(matches.then_some(value))
}

/// Checks once, then pauses. Returns the exit code and the one line to print.
fn pause(args: &AwaitArgs) -> Result<(i32, Value)> {
    pause_at(args, now_rfc3339)
}

/// [`pause`], with `now` giving the time of the pause.
fn pause_at(args: &AwaitArgs, now: impl FnOnce() -> String) -> Result<(i32, Value)> {
    if !event::valid_kind_name(&args.kind) {
        bail!("unknown event kind {:?}", args.kind);
    }
    let params = params_of(args)?;
    validate(&args.kind, &params)?;
    let step = args.step.clone().unwrap_or_default();
    let pause_for = pause_identity(&args.kind, &step, &params);
    // A resumed run already holds the answer this step paused for.
    if let Some(value) = answered_already(args, &pause_for)? {
        return Ok((0, value));
    }
    // An `answer` on a pull request comment is marked now, so the run's own
    // comments and those already there do not answer it.
    let (mut params, unread) = answer_mark_now(&args.kind, &params)?;
    let run_dir = PathBuf::from(env_or(&args.run_dir, RUN_DIR_ENV));
    if run_dir.as_os_str().is_empty() || !run_dir.is_absolute() {
        bail!("no run folder: give --run-dir or run inside a recipe run ({RUN_DIR_ENV})");
    }
    // The run id is the run folder's name, as `recipe run` made it, so
    // `recipe resume <run_id>` and `recipe waiting` find the same folder.
    let run_id = run_dir
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    let guidance_mark = match &args.guidance_mark {
        Some(mark) => mark.clone(),
        None => guidance_mark_now(&params, &run_dir),
    };
    let ctx = CheckCtx {
        run_dir: &run_dir,
        guidance_mark: &guidance_mark,
        pausing: true,
    };
    // With --pause-if-answered an event that has already happened still
    // pauses the run: the record is written, and `recipe resume` finds the
    // event at once and starts the same run again with the answer. A step
    // that cannot read the answer itself (an end of the goal loop) uses it,
    // so the run keeps its context instead of ending.
    // A mark that met GitHub's limit is the check's read: no second one.
    let outcome = match &unread {
        Some(error) => unread_is_not_yet(&args.kind, &params, error),
        None => check_once(&args.kind, &params, &ctx)?,
    };
    let occurred = match outcome {
        Outcome::Occurred(result) if !args.pause_if_answered => {
            return Ok((0, occurred_value(&args.kind, result, pause_for)));
        }
        Outcome::Occurred(_) => true,
        Outcome::NotYet => false,
    };
    // Taken after the reads: what was written while they ran is from before
    // the pause.
    let paused_at = now();
    if unread.is_some() {
        mark_missing(&mut params, &paused_at);
    }
    // What the step did not name comes from the run folder itself: the
    // recipe and working folder from run.json, the inputs from
    // resume-context.json (written by `recipe run`).
    let (run_recipe, run_cwd) = run_defaults(&run_dir);
    let saved_inputs = run_dir.join(record::RESUME_CONTEXT_FILE);
    let context_file = match &args.context_file {
        Some(path) => Some(path.clone()),
        None => std::fs::symlink_metadata(&saved_inputs)
            .is_ok_and(|m| m.file_type().is_file())
            .then_some(saved_inputs),
    };
    let context = context_of(context_file.as_deref())?;
    if let Some(context) = &context {
        record::write_context(&run_dir, context)?;
    }
    let text = |v: &Option<String>| v.clone().unwrap_or_default();
    let or_run = |v: &Option<String>, fallback: &str| match v.as_deref() {
        Some(value) if !value.is_empty() => value.to_string(),
        _ => fallback.to_string(),
    };
    let record = AwaitRecord {
        version: VERSION,
        kind: KIND_PAUSED.to_string(),
        run_id: run_id.clone(),
        recipe: or_run(&args.recipe, &run_recipe),
        step: text(&args.step),
        event: EventSpec {
            kind: args.kind.clone(),
            params,
        },
        resume: Resume {
            recipe: or_run(&args.recipe, &run_recipe),
            context_file: if context.is_some() {
                AWAIT_CONTEXT_FILE.to_string()
            } else {
                String::new()
            },
            working_dir: or_run(&args.working_dir, &run_cwd),
            autodrive_state_dir: text(&args.autodrive_state_dir),
            guidance_mark,
        },
        target: text(&args.target),
        owner: text(&args.owner),
        question: text(&args.question),
        paused_at,
        pause_for,
    };
    let path = record::write_record(&run_dir, &record)?;
    Ok((
        PAUSED_EXIT,
        json!({
            "event": "paused",
            "kind": args.kind,
            "run_id": run_id,
            "record": path.display().to_string(),
            "occurred": occurred,
            "exit": PAUSED_EXIT,
        }),
    ))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
