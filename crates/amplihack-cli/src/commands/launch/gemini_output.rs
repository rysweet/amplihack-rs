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

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::thread::JoinHandle;

use serde::Serialize;
use serde_json::Value;

use super::model_tiers::record::append_numbered;
use super::model_tiers::table::validate_model_id;
use crate::commands::recipe::run::limit_patterns::gemini_limit_line;

/// The file in `AMPLIHACK_RUN_DIR` each headless Gemini launch appends to.
pub(crate) const USAGE_FILE: &str = "agent-usage.jsonl";

/// The schema version of a usage line.
const USAGE_VERSION: u32 = 1;

/// The most stdout held to be read as JSON. Past it, the output is passed on
/// as it came and no usage is recorded.
const MAX_STDOUT: usize = 64 * 1024 * 1024;

/// The stderr tail kept to find Gemini's error report in.
const MAX_STDERR_TAIL: usize = 64 * 1024;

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
/// when there is none or it is not a quota stop.
pub(crate) fn limit_line_from_stderr(tail: &[u8]) -> Option<String> {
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
    )
}

/// Append one usage line to `run_dir`'s `agent-usage.jsonl`, by the rules
/// the model-tier record follows: nothing without a run directory, and a
/// line skipped rather than a launch held up.
pub(crate) fn append_usage(
    run_dir: Option<&Path>,
    run_id: Option<&str>,
    step_id: Option<&str>,
    usage: &Usage,
) {
    append_numbered(run_dir, USAGE_FILE, |seq| {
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
    });
}

/// The readers of a headless Gemini child's two pipes.
pub(crate) struct Reader {
    stdout: Option<JoinHandle<Option<Vec<u8>>>>,
    stderr: Option<JoinHandle<Vec<u8>>>,
}

impl Reader {
    /// Start reading the child's stdout (held whole, up to [`MAX_STDOUT`])
    /// and its stderr (passed on line by line, its tail kept).
    pub(crate) fn start(
        stdout: Option<std::process::ChildStdout>,
        stderr: Option<std::process::ChildStderr>,
    ) -> Self {
        Self {
            stdout: stdout.map(|pipe| std::thread::spawn(move || hold_stdout(pipe))),
            stderr: stderr.map(|pipe| std::thread::spawn(move || pass_stderr(pipe))),
        }
    }

    /// After the child has exited: print the response, record the usage,
    /// and print the limit line for a quota stop.
    pub(crate) fn finish(
        self,
        run_dir: Option<&Path>,
        run_id: Option<&str>,
        step_id: Option<&str>,
    ) {
        let tail = self
            .stderr
            .and_then(|handle| handle.join().ok())
            .unwrap_or_default();
        let held = self.stdout.and_then(|handle| handle.join().ok()).flatten();
        if let Some(stdout) = held {
            let mut out = std::io::stdout().lock();
            match parse_result(&stdout) {
                GeminiResult::Json { response, usage } => {
                    if let Some(text) = response.filter(|t| !t.is_empty()) {
                        let _ = out.write_all(text.as_bytes());
                        if !text.ends_with('\n') {
                            let _ = out.write_all(b"\n");
                        }
                    }
                    if let Some(usage) = usage {
                        append_usage(run_dir, run_id, step_id, &usage);
                    }
                }
                GeminiResult::Raw => {
                    let _ = out.write_all(&stdout);
                }
            }
            let _ = out.flush();
        }
        if let Some(line) = limit_line_from_stderr(&tail) {
            eprintln!("{line}");
        }
    }
}

/// Hold the whole stdout, or pass it on once it outgrows [`MAX_STDOUT`] and
/// return `None`.
fn hold_stdout(pipe: std::process::ChildStdout) -> Option<Vec<u8>> {
    let mut held = Vec::new();
    let mut reader = pipe.take(MAX_STDOUT as u64 + 1);
    if reader.read_to_end(&mut held).is_err() {
        // What was read is still passed on below.
    }
    if held.len() <= MAX_STDOUT {
        return Some(held);
    }
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(&held);
    let _ = std::io::copy(&mut reader.into_inner(), &mut out);
    let _ = out.flush();
    None
}

/// Pass every stderr line on as it arrives and keep the last
/// [`MAX_STDERR_TAIL`] bytes.
fn pass_stderr(pipe: std::process::ChildStderr) -> Vec<u8> {
    let mut tail: Vec<u8> = Vec::new();
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let mut err = std::io::stderr().lock();
                let _ = err.write_all(&line);
                let _ = err.flush();
                tail.extend_from_slice(&line);
                if tail.len() > MAX_STDERR_TAIL {
                    let cut = tail.len() - MAX_STDERR_TAIL;
                    tail.drain(..cut);
                }
            }
        }
    }
    tail
}
