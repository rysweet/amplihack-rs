//! Issue #3819: rewrite the arguments `amplihack gemini` passes through to
//! the Gemini CLI.
//!
//! The recipe runner starts every agent that is neither Claude nor Codex with
//! a generic argv: `--add-dir <dir>`, `--model <id>` and `-p <pointer
//! sentence>`. Gemini CLI 0.74.0 (`gemini --help`, frozen in
//! `fixtures/gemini-help-0.74.0.txt`) names these differently:
//!
//! | Caller passes | Child receives |
//! | --- | --- |
//! | `--add-dir D`, `--add-dir=D` | `--include-directories D`, at the end |
//! | `-p <text>`, `--prompt <text>`, `--prompt=<text>` | `-p`/`--prompt` and a pointer to a private 0600 copy |
//! | `-p <pointer sentence>` | a pointer to a private copy of the file it names |
//! | `-p <pointer sentence>`, file not readable | unchanged, with a warning |
//! | `-p` with no `--approval-mode`, `-y` or `--yolo` | `--approval-mode yolo` added |
//! | `-p` with no `--skip-trust` and no `GEMINI_CLI_TRUST_WORKSPACE` | `--skip-trust` added, whatever the approval mode |
//! | `-p` with no `-o` or `--output-format` | `--output-format json` added; the launch prints only the response |
//! | `--model M` and every other argument | unchanged |
//! | anything after `--` | unchanged |
//!
//! The private copy holds, in order: amplihack's system-prompt text (the
//! contract, when the launch sends it), the task, and the run's operator
//! guidance (#2535). Gemini reads files only inside its workspace, so the
//! private directory is added as an include directory; the runner's own
//! file, wherever it is, is never handed over. Gemini's `GEMINI_SYSTEM_MD`
//! is not used: it replaces Gemini's own system prompt and its tool rules.
//!
//! Gemini's file reader shortens every line longer than 2,000 characters.
//! A line longer than [`MAX_LINE_UNITS`] is therefore split into several,
//! each piece but the last ending with [`CONTINUED`], and a note at the top
//! says so. No text is dropped.
//!
//! `--approval-mode yolo` gives a headless step the same trust a Codex or
//! Claude step gets (`danger-full-access`, `--dangerously-skip-permissions`),
//! and `--skip-trust` lets it run in a folder Gemini has not been told to
//! trust: Gemini 0.74.0 turns folder trust on by default and stops a
//! headless run in an untrusted folder at once. The two are decided apart:
//! approval mode says what the agent may do, folder trust says whether the
//! run starts at all. A caller's own approval choice is never replaced or
//! widened, and `--skip-trust` is still added beside it, so an auto-mode
//! turn (which passes `--approval-mode yolo` itself) or a `plan` step still
//! runs. Only a trust choice in `GEMINI_CLI_TRUST_WORKSPACE`, or the caller's
//! own `--skip-trust`, stops it being added.
//!
//! Gemini parses `--include-directories` as a greedy array: it takes every
//! following argument up to the next flag. The pairs therefore go last,
//! before any `--`, so they can never swallow a positional query.
//!
//! An interactive `amplihack gemini` with no `-p` gets its arguments back
//! unchanged, apart from the `--add-dir` spelling.

use super::passthrough_rewrite::{PromptBlock, Rewritten, write_private_file};
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};
use anyhow::{Result, bail};
use tempfile::TempDir;

/// `gemini --help` from @google/gemini-cli 0.74.0, run in a private HOME.
/// The tests check every flag this module emits against it.
#[cfg(test)]
pub(crate) const GEMINI_HELP_FIXTURE: &str = include_str!("fixtures/gemini-help-0.74.0.txt");

const INCLUDE_DIRECTORIES: &str = "--include-directories";
const OUTPUT_FORMAT: &str = "--output-format";
const SKIP_TRUST: &str = "--skip-trust";
const PROMPT_FILE_NAME: &str = "gemini-prompt.md";
/// The longest line, in UTF-16 code units as Gemini counts them, that the
/// private copy keeps whole. Gemini's reader shortens lines over 2,000.
pub(crate) const MAX_LINE_UNITS: usize = 1_900;
/// Ends each piece of a split line but the last.
pub(crate) const CONTINUED: &str = " \u{23CE}";
/// Between amplihack's system-prompt text and the task.
const CONTRACT_SEPARATOR: &str = "\n\n---\n\n";

/// What `amplihack gemini` adds around the caller's arguments.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct GeminiLaunch<'a> {
    /// amplihack's system-prompt text, put before the task.
    pub contract: Option<&'a str>,
    /// The run's operator-guidance block (#2535), put after the task.
    pub guidance: Option<&'a str>,
    /// `GEMINI_CLI_TRUST_WORKSPACE` is set: the caller chose the trust.
    pub trust_chosen: bool,
}

/// Which prompt flag a token is, with its value when attached.
fn prompt_flag(arg: &str) -> Option<(&'static str, Option<&str>)> {
    if arg == "-p" {
        return Some(("-p", None));
    }
    if arg == "--prompt" {
        return Some(("--prompt", None));
    }
    if let Some(value) = arg.strip_prefix("--prompt=") {
        return Some(("--prompt", Some(value)));
    }
    None
}

/// Whether `args` hold the caller's own approval choice before `--`:
/// `--approval-mode` (either form), `-y` or `--yolo`. A prompt value that
/// happens to read like a flag does not count.
pub(crate) fn has_approval_choice(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return false;
        }
        if arg == "--approval-mode"
            || arg.starts_with("--approval-mode=")
            || arg == "-y"
            || arg == "--yolo"
        {
            return true;
        }
        i += match prompt_flag(arg) {
            Some((_, None)) => 2,
            _ => 1,
        };
    }
    false
}

/// Whether `args` hold the caller's own `--skip-trust` before `--`. A
/// prompt value that happens to read like the flag does not count.
pub(crate) fn has_skip_trust(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return false;
        }
        if arg == SKIP_TRUST {
            return true;
        }
        i += match prompt_flag(arg) {
            Some((_, None)) => 2,
            _ => 1,
        };
    }
    false
}

/// Whether `args` hold the caller's own output format before `--`:
/// `-o`, `--output-format` or `--output-format=`. A prompt value that
/// happens to read like a flag does not count.
pub(crate) fn has_output_format_choice(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return false;
        }
        if arg == "-o" || arg == OUTPUT_FORMAT || arg.starts_with("--output-format=") {
            return true;
        }
        i += match prompt_flag(arg) {
            Some((_, None)) => 2,
            _ => 1,
        };
    }
    false
}

/// The prompt file a pointer sentence names.
pub(crate) fn pointer_path(pointer: &str) -> Option<&str> {
    let (_, suffix) = FILE_REFERENCE_TEMPLATE.split_once("{path}")?;
    pointer
        .strip_prefix(FILE_REFERENCE_PREFIX)?
        .strip_suffix(suffix)
        .filter(|path| path.starts_with('/'))
}

/// The prompt a caller's pointer sentence names, read in full; `None` when
/// it is not a regular UTF-8 file. Gemini could read the same file.
pub(crate) fn read_pointed_prompt(pointer: &str) -> Option<String> {
    let path = std::path::Path::new(pointer_path(pointer)?);
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

/// `text` with each line longer than [`MAX_LINE_UNITS`] split into pieces
/// that end with [`CONTINUED`]; whether any line was split.
pub(crate) fn split_long_lines(text: &str) -> (String, bool) {
    let mut out = String::with_capacity(text.len() + text.len() / MAX_LINE_UNITS * 4);
    let mut split = false;
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let mut units = 0;
        for ch in line.chars() {
            if units + ch.len_utf16() > MAX_LINE_UNITS {
                out.push_str(CONTINUED);
                out.push('\n');
                units = 0;
                split = true;
            }
            out.push(ch);
            units += ch.len_utf16();
        }
    }
    (out, split)
}

/// The private copy's text: contract, task, guidance, long lines split.
pub(crate) fn compose_prompt(task: &str, launch: &GeminiLaunch<'_>) -> String {
    let mut text = match launch.contract {
        Some(contract) => format!(
            "{}{CONTRACT_SEPARATOR}{task}",
            contract.trim_end_matches(['\n', '\r'])
        ),
        None => task.to_string(),
    };
    if let Some(block) = launch.guidance {
        text = crate::run_guidance::append_block(&text, block);
    }
    let (text, split) = split_long_lines(&text);
    if !split {
        return text;
    }
    format!(
        "(Lines longer than {MAX_LINE_UNITS} characters are split in this file, so that the file \
         reader does not shorten them. Each piece of a split line but the last ends with{CONTINUED}; \
         join the pieces without the marker and the line break.)\n\n{text}"
    )
}

/// Writes `text` to the private prompt file and returns the pointer sentence.
fn private_pointer(dir: &mut Option<TempDir>, flag: &str, text: &str) -> Result<String> {
    let path = write_private_file(dir, PROMPT_FILE_NAME, flag, text)?;
    let path_text = path.to_string_lossy();
    if path_text.contains('\n') || path_text.contains('\0') {
        bail!("the private file path for {flag} contains a newline");
    }
    Ok(FILE_REFERENCE_TEMPLATE.replace("{path}", &path_text))
}

/// Rewrite `amplihack gemini` passthrough arguments; see the module docs.
///
/// # Errors
///
/// - a second `-p`/`--prompt` was given;
/// - the private file could not be written, or its path holds a newline.
///
/// No message names argument text.
pub(crate) fn rewrite_gemini_passthrough(
    args: &[String],
    launch: &GeminiLaunch<'_>,
) -> Result<Rewritten> {
    let mut out: Vec<String> = Vec::with_capacity(args.len() + 6);
    let mut include: Vec<String> = Vec::new();
    let mut tail: Vec<String> = Vec::new();
    let mut dir: Option<TempDir> = None;
    let mut prompt_block = PromptBlock::Absent;
    let mut headless = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            tail.extend(args[i..].iter().cloned());
            break;
        }
        if arg == "--add-dir" {
            match args.get(i + 1) {
                Some(value) => {
                    include.push(value.clone());
                    i += 2;
                }
                // No value: Gemini has no `--add-dir`; drop the stray flag
                // rather than pass an option Gemini rejects.
                None => i += 1,
            }
            continue;
        }
        if let Some(value) = arg.strip_prefix("--add-dir=") {
            include.push(value.to_string());
            i += 1;
            continue;
        }
        let Some((flag, inline)) = prompt_flag(arg) else {
            out.push(arg.to_string());
            i += 1;
            continue;
        };
        let (text, consumed) = match inline {
            Some(text) => (text, 1),
            None => match args.get(i + 1) {
                Some(next) => (next.as_str(), 2),
                // No value: Gemini reports the error itself.
                None => {
                    out.push(arg.to_string());
                    break;
                }
            },
        };
        if headless {
            bail!("amplihack gemini: {flag} was given twice; Gemini takes one prompt");
        }
        headless = true;
        let task = if text.starts_with(FILE_REFERENCE_PREFIX) {
            read_pointed_prompt(text)
        } else {
            Some(text.to_string())
        };
        match task {
            Some(task) => {
                out.push(flag.to_string());
                out.push(private_pointer(
                    &mut dir,
                    flag,
                    &compose_prompt(&task, launch),
                )?);
                if launch.guidance.is_some() {
                    prompt_block = PromptBlock::Added;
                }
            }
            None => {
                eprintln!(
                    "amplihack: warning: the prompt file named after {flag} could not be read; \
                     Gemini is given the pointer unchanged and may be unable to open it."
                );
                out.extend(args[i..i + consumed].iter().cloned());
                if launch.guidance.is_some() {
                    prompt_block = PromptBlock::PromptFileNotCopied;
                }
            }
        }
        i += consumed;
    }
    if headless && !has_approval_choice(args) {
        out.push("--approval-mode".to_string());
        out.push("yolo".to_string());
    }
    // Folder trust is decided apart from the approval mode: a caller who
    // chose `plan`, or auto-mode, which passes `--approval-mode yolo` itself,
    // still needs a headless run that does not stop in an untrusted folder.
    if headless && !launch.trust_chosen && !has_skip_trust(args) {
        out.push(SKIP_TRUST.to_string());
    }
    // Issue #3819: a headless launch asks for Gemini's JSON result, which
    // carries the step's token counts, unless the caller chose a format.
    let gemini_json = headless && !has_output_format_choice(args);
    if gemini_json {
        out.push(OUTPUT_FORMAT.to_string());
        out.push("json".to_string());
    }
    if let Some(dir) = dir.as_ref() {
        include.push(dir.path().to_string_lossy().into_owned());
    }
    for path in include {
        out.push(INCLUDE_DIRECTORIES.to_string());
        out.push(path);
    }
    out.extend(tail);
    let mut rewritten = Rewritten::from_parts(out, None, dir);
    rewritten.prompt_block = prompt_block;
    rewritten.gemini_json = gemini_json;
    Ok(rewritten)
}

/// Whether `args` give Gemini a `-p`/`--prompt` before `--`.
pub(crate) fn gemini_has_prompt_flag(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| prompt_flag(a).is_some())
}
