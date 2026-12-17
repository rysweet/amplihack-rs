//! Issue #3819: the JSON result of a headless Gemini launch.
//!
//! When `amplihack gemini` adds `--output-format json` (see `gemini_args`),
//! Gemini CLI 0.74.0 writes one JSON object to stdout,
//! `{"session_id", "response", "stats"}`, and on a stop writes
//! `[ERROR] {"session_id", "error": {"type", "message", "code"}}` to stderr.
//! The recipe runner reads a step's stdout as its answer, so the launch
//! prints only `response` there. It appends the step's token counts from
//! `stats` to `agent-usage.jsonl` in the run directory, and for a quota stop
//! prints the line `limit_patterns::gemini_limit_line` builds, which the
//! limit readers recognise. Every stderr line is passed on as it arrives.
//!
//! The usage record holds counts only: no prompt, no response, no path, no
//! argv and no credential. Gemini reports no cost, so `cost_usd` is left out
//! of the line, and no cap is checked against anything recorded.
//!
//! Output that is not Gemini's JSON is passed on as it came.
//!
//! Inside a run, a launch that writes no usage line says so on stderr with
//! the reason (see [`NoUsage`]), so a run never undercounts its spend
//! silently. The pipes are read for at most [`PIPE_GRACE`] after Gemini
//! exits, so a process Gemini started that holds a pipe open cannot hang
//! the step.

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::gemini_pipes::{MAX_STDOUT, PIPE_GRACE, Reader, Stdout};
use super::model_tiers::record::{Skipped, append_numbered};
use super::model_tiers::table::validate_model_id;
use crate::commands::recipe::run::limit_patterns::gemini_limit_line;

/// The file in `AMPLIHACK_RUN_DIR` each headless Gemini launch appends to.
pub(crate) const USAGE_FILE: &str = "agent-usage.jsonl";

/// The schema version of a usage line.
const USAGE_VERSION: u32 = 1;

/// Where Gemini's error report starts on stderr.
const ERROR_REPORT: &str = "[ERROR] {";

/// One headless Gemini launch's token counts, summed over the models it
/// called.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub(crate) struct Usage {
    /// The models Gemini reported, in its order. An id that is not a safe
    /// model id is left out.
    pub(crate) models: Vec<String>,
    pub(crate) input_tokens: u64,
    pub(crate) output_tokens: u64,
    pub(crate) cached_tokens: u64,
    pub(crate) thoughts_tokens: u64,
    pub(crate) tool_tokens: u64,
    pub(crate) total_tokens: u64,
}

/// One line of `agent-usage.jsonl`.
#[derive(Debug, Serialize)]
struct UsageLine<'a> {
    v: u32,
    seq: u64,
    run_id: Option<&'a str>,
    step_id: Option<&'a str>,
    harness: &'static str,
    #[serde(flatten)]
    usage: &'a Usage,
    /// Gemini CLI reports no cost, so this is always left out of the line.
    #[serde(skip_serializing_if = "Option::is_none")]
    cost_usd: Option<f64>,
}

/// What a headless Gemini launch's stdout held.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum GeminiResult {
    /// Gemini's JSON result: the response text to print, and the counts.
    Json {
        response: Option<String>,
        usage: Option<Usage>,
    },
    /// Anything else, passed on as it came.
    Raw,
}

/// Read Gemini's JSON result from its whole stdout.
pub(crate) fn parse_result(stdout: &[u8]) -> GeminiResult {
    let Ok(Value::Object(object)) = serde_json::from_slice::<Value>(stdout) else {
        return GeminiResult::Raw;
    };
    if !object.contains_key("response") && !object.contains_key("stats") {
        return GeminiResult::Raw;
    }
    GeminiResult::Json {
        response: object
            .get("response")
            .and_then(Value::as_str)
            .map(str::to_owned),
        usage: object.get("stats").and_then(usage_from_stats),
    }
}

/// The counts in Gemini's `stats`, summed over `stats.models`; `None` when
/// it names no model.
pub(crate) fn usage_from_stats(stats: &Value) -> Option<Usage> {
    let models = stats.get("models")?.as_object()?;
    if models.is_empty() {
        return None;
    }
    let mut usage = Usage::default();
    for (id, model) in models {
        if validate_model_id(id).is_ok() {
            usage.models.push(id.clone());
        }
        let tokens = model.get("tokens");
        let count = |name: &str| {
            tokens
                .and_then(|t| t.get(name))
                .and_then(Value::as_u64)
                .unwrap_or(0)
        };
        // `input` is the prompt less its cached part; an older Gemini that
        // reports only `prompt` gives that.
        let input = tokens
            .and_then(|t| t.get("input"))
            .and_then(Value::as_u64)
            .unwrap_or_else(|| count("prompt"));
        usage.input_tokens = usage.input_tokens.saturating_add(input);
        usage.output_tokens = usage.output_tokens.saturating_add(count("candidates"));
        usage.cached_tokens = usage.cached_tokens.saturating_add(count("cached"));
        usage.thoughts_tokens = usage.thoughts_tokens.saturating_add(count("thoughts"));
        usage.tool_tokens = usage.tool_tokens.saturating_add(count("tool"));
        usage.total_tokens = usage.total_tokens.saturating_add(count("total"));
    }
    Some(usage)
}

/// The limit line for the last error report in a stderr tail, or `None`
/// when there is none or it is not a quota stop. A reset it states is counted
/// from `now`, in Unix seconds.
pub(crate) fn limit_line_from_stderr(tail: &[u8], now: i64) -> Option<String> {
    let text = String::from_utf8_lossy(tail);
    let at = text.rfind(ERROR_REPORT)?;
    let json = &text[at + ERROR_REPORT.len() - 1..];
    let report: Value = serde_json::Deserializer::from_str(json)
        .into_iter::<Value>()
        .next()?
        .ok()?;
    let error = report.get("error")?;
    gemini_limit_line(
        error
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or_default(),
        now,
    )
}

/// How long a usage line waits for another writer's lock. Two Gemini steps
/// of one run that finish together would otherwise lose one line.
pub(crate) const USAGE_LOCK_WAIT: Duration = Duration::from_secs(2);

/// Append one usage line to `run_dir`'s `agent-usage.jsonl`, waiting up to
/// `lock_wait` for another writer, and say why no line was written.
pub(crate) fn append_usage(
    run_dir: Option<&Path>,
    run_id: Option<&str>,
    step_id: Option<&str>,
    usage: &Usage,
    lock_wait: Duration,
) -> Result<(), Skipped> {
    append_numbered(run_dir, USAGE_FILE, lock_wait, |seq| {
        serde_json::to_string(&UsageLine {
            v: USAGE_VERSION,
            seq,
            run_id,
            step_id,
            harness: "gemini",
            usage,
            cost_usd: None,
        })
        .ok()
    })
}

/// Why a headless Gemini launch recorded no usage line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NoUsage {
    /// The caller chose the output format, so amplihack did not read it.
    CallerFormat,
    /// Gemini's stdout was not its JSON result.
    NotJson,
    /// The JSON result named no model in `stats.models`.
    NoModels,
    /// Stdout outgrew the size held to be read as JSON.
    TooLarge,
    /// Stdout could not be read at all.
    Unread,
    /// The line was built and not written.
    Skipped(Skipped),
}

impl std::fmt::Display for NoUsage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CallerFormat => write!(f, "the caller chose Gemini's output format"),
            Self::NotJson => write!(f, "Gemini's stdout was not its JSON result"),
            Self::NoModels => write!(f, "Gemini's JSON result named no model in stats.models"),
            Self::TooLarge => write!(f, "Gemini's stdout was larger than {MAX_STDOUT} bytes"),
            Self::Unread => write!(f, "Gemini's stdout could not be read"),
            Self::Skipped(why) => write!(f, "{why}"),
        }
    }
}

/// The warning a launch prints when it records no usage line, or `None`
/// when the line was written or no run directory was set (outside a run
/// there is no record to fall short).
pub(crate) fn no_usage_warning(
    outcome: &Result<(), NoUsage>,
    run_dir: Option<&Path>,
    step_id: Option<&str>,
) -> Option<String> {
    let why = outcome.as_ref().err()?;
    if run_dir.is_none() || matches!(why, NoUsage::Skipped(Skipped::NoRunDir)) {
        return None;
    }
    Some(format!(
        "amplihack: gemini: no usage line written to {USAGE_FILE} for step {}: {why}",
        step_id.unwrap_or("(unnamed)")
    ))
}

/// Record the usage in a parsed result, waiting up to `lock_wait` for the
/// file's lock.
pub(crate) fn record_usage(
    result: &GeminiResult,
    run_dir: Option<&Path>,
    run_id: Option<&str>,
    step_id: Option<&str>,
    lock_wait: Duration,
) -> Result<(), NoUsage> {
    match result {
        GeminiResult::Raw => Err(NoUsage::NotJson),
        GeminiResult::Json { usage: None, .. } => Err(NoUsage::NoModels),
        GeminiResult::Json {
            usage: Some(usage), ..
        } => append_usage(run_dir, run_id, step_id, usage, lock_wait).map_err(NoUsage::Skipped),
    }
}

/// After the child has exited: print the response, record the usage,
/// print the limit line for a quota stop, and warn on stderr when no
/// usage line was written or a pipe was left open.
pub(crate) fn finish(
    reader: Reader,
    run_dir: Option<&Path>,
    run_id: Option<&str>,
    step_id: Option<&str>,
) {
    // Gemini has just exited, so this is when its stop's reset counts from.
    let stopped = chrono::Utc::now().timestamp();
    let collected = reader.gather(PIPE_GRACE);
    if !collected.still_open.is_empty() {
        eprintln!(
            "amplihack: gemini: {} still open {}s after Gemini exited, held by a process \
             it started; going on with what was read",
            collected.still_open.join(" and "),
            PIPE_GRACE.as_secs()
        );
    }
    let outcome = match collected.stdout {
        Stdout::Held(stdout) => {
            let result = parse_result(&stdout);
            let mut out = std::io::stdout().lock();
            match &result {
                GeminiResult::Json { response, .. } => {
                    if let Some(text) = response.as_deref().filter(|t| !t.is_empty()) {
                        let _ = out.write_all(text.as_bytes());
                        if !text.ends_with('\n') {
                            let _ = out.write_all(b"\n");
                        }
                    }
                }
                GeminiResult::Raw => {
                    let _ = out.write_all(&stdout);
                }
            }
            let _ = out.flush();
            drop(out);
            record_usage(&result, run_dir, run_id, step_id, USAGE_LOCK_WAIT)
        }
        Stdout::PassedOn => Err(NoUsage::TooLarge),
        Stdout::Unread => Err(NoUsage::Unread),
    };
    if let Some(warning) = no_usage_warning(&outcome, run_dir, step_id) {
        eprintln!("{warning}");
    }
    if let Some(line) = limit_line_from_stderr(&collected.stderr_tail, stopped) {
        eprintln!("{line}");
    }
}
