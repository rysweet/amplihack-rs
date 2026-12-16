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
//! | `-p <pointer sentence>`, no guidance | unchanged |
//! | `-p <pointer sentence>`, with guidance | a pointer to a private copy with the block after the prompt |
//! | `-p` with no `--approval-mode`, `-y` or `--yolo` | `--approval-mode yolo` added |
//! | `--model M` and every other argument | unchanged |
//! | anything after `--` | unchanged |
//!
//! `--approval-mode yolo` gives a headless step the same trust a Codex or
//! Claude step gets (`danger-full-access`, `--dangerously-skip-permissions`).
//! A caller's own approval choice is never replaced or widened.
//!
//! Gemini parses `--include-directories` as a greedy array: it takes every
//! following argument up to the next flag. The pairs therefore go last,
//! before any `--`, so they can never swallow a positional query.
//!
//! Gemini reads files only inside its workspace, so the private directory
//! that holds a prompt copy is added as an include directory. An interactive
//! `amplihack gemini` with no `-p` gets its arguments back unchanged, apart
//! from the `--add-dir` spelling.

use super::passthrough_rewrite::{PromptBlock, Rewritten, write_private_file};
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};
use anyhow::{Result, bail};
use tempfile::TempDir;

/// `gemini --help` from @google/gemini-cli 0.74.0, run in a private HOME.
/// The tests check every flag this module emits against it.
#[cfg(test)]
pub(crate) const GEMINI_HELP_FIXTURE: &str = include_str!("fixtures/gemini-help-0.74.0.txt");

const INCLUDE_DIRECTORIES: &str = "--include-directories";
const PROMPT_FILE_NAME: &str = "gemini-prompt.md";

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

/// The prompt file a pointer sentence names.
fn pointer_path(pointer: &str) -> Option<&str> {
    let (_, suffix) = FILE_REFERENCE_TEMPLATE.split_once("{path}")?;
    pointer
        .strip_prefix(FILE_REFERENCE_PREFIX)?
        .strip_suffix(suffix)
        .filter(|path| path.starts_with('/'))
}

/// The prompt a caller's pointer sentence names, read in full; `None` when
/// it is not a regular UTF-8 file. Gemini could read the same file.
fn read_pointed_prompt(pointer: &str) -> Option<String> {
    let path = std::path::Path::new(pointer_path(pointer)?);
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    std::fs::read_to_string(path).ok()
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
/// `prompt_suffix` is the run's operator-guidance block (#2535). It goes
/// after the `-p` prompt in the private copy and never reaches argv.
///
/// # Errors
///
/// - a second `-p`/`--prompt` was given;
/// - the private file could not be written, or its path holds a newline.
///
/// No message names argument text.
pub(crate) fn rewrite_gemini_passthrough(
    args: &[String],
    prompt_suffix: Option<&str>,
) -> Result<Rewritten> {
    let mut out: Vec<String> = Vec::with_capacity(args.len() + 4);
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
        if text.starts_with(FILE_REFERENCE_PREFIX) {
            match prompt_suffix {
                None => out.extend(args[i..i + consumed].iter().cloned()),
                Some(block) => match read_pointed_prompt(text) {
                    Some(prompt) => {
                        let with_block = crate::run_guidance::append_block(&prompt, block);
                        out.push(flag.to_string());
                        out.push(private_pointer(&mut dir, flag, &with_block)?);
                        prompt_block = PromptBlock::Added;
                    }
                    None => {
                        out.extend(args[i..i + consumed].iter().cloned());
                        prompt_block = PromptBlock::PromptFileNotCopied;
                    }
                },
            }
        } else {
            let with_suffix;
            let text = match prompt_suffix {
                Some(block) => {
                    with_suffix = crate::run_guidance::append_block(text, block);
                    prompt_block = PromptBlock::Added;
                    with_suffix.as_str()
                }
                None => text,
            };
            out.push(flag.to_string());
            out.push(private_pointer(&mut dir, flag, text)?);
        }
        i += consumed;
    }
    if headless && !has_approval_choice(args) {
        out.push("--approval-mode".to_string());
        out.push("yolo".to_string());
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
    Ok(rewritten)
}

/// Whether `args` give Gemini a `-p`/`--prompt` before `--`.
pub(crate) fn gemini_has_prompt_flag(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| prompt_flag(a).is_some())
}
