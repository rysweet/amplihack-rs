//! Issue #3827: rewrite the arguments `amplihack agy` passes through to
//! agy, Google's Antigravity CLI.
//!
//! The recipe runner starts every agent that is neither Claude nor Codex with
//! a generic argv: `--add-dir <dir>`, `--model <id>` and `-p <pointer
//! sentence>`. agy 1.6.1 (`agy --help`, frozen in
//! `fixtures/agy-help-1.6.1.txt`) takes `--add-dir` and `--model` under the
//! same names, so only the prompt and the permission flag change:
//!
//! | Caller passes | Child receives |
//! | --- | --- |
//! | `-p <text>`, `--print <text>`, `--prompt <text>`, or the `=` forms | the same flag and a pointer to a private 0600 copy |
//! | `-p <pointer sentence>` | a pointer to a private copy of the file it names |
//! | `-p <pointer sentence>`, file not readable | unchanged, with a warning |
//! | a prompt with no `--dangerously-skip-permissions` and no `--mode` | `--dangerously-skip-permissions` added |
//! | a prompt | `--add-dir <private dir>` added, so agy may read the copy |
//! | `--add-dir`, `--model` and every other argument | unchanged |
//! | anything after `--` | unchanged |
//!
//! The private copy holds, in order: amplihack's system-prompt text (the
//! contract, when the launch sends it), the task, and the run's operator
//! guidance (#2535). agy has no system-prompt file flag, so the contract
//! goes into the prompt, as for Gemini. The runner's own file is never
//! handed over.
//!
//! `--dangerously-skip-permissions` is agy's documented flag for a run with
//! no one to answer a permission request. It gives a headless step the same
//! trust a Claude step gets. A caller's own permission flag or `--mode` is
//! never replaced or widened.
//!
//! The flags amplihack adds go before the caller's arguments, so that they
//! are read as flags whatever agy makes of the arguments after the prompt.
//!
//! `--add-dir <framework>` is added to every launch that is not one of agy's
//! subcommands, when amplihack's skills or agents are installed
//! ([`super::agy_assets`]). Apart from that, an interactive `amplihack agy`
//! with no prompt gets its arguments back unchanged.

use super::gemini_args::read_pointed_prompt;
use super::passthrough_rewrite::{PromptBlock, Rewritten, write_private_file};
use amplihack_utils::prompt_delivery::{FILE_REFERENCE_PREFIX, FILE_REFERENCE_TEMPLATE};
use anyhow::{Result, bail};
use tempfile::TempDir;

/// `agy --help` from agy 1.6.1. The tests check every flag this module
/// emits against it.
#[cfg(test)]
pub(crate) const AGY_HELP_FIXTURE: &str = include_str!("fixtures/agy-help-1.6.1.txt");

/// agy's documented flag for a headless run with no permission prompts.
pub(crate) const SKIP_PERMISSIONS: &str = "--dangerously-skip-permissions";
const ADD_DIR: &str = "--add-dir";
const MODE: &str = "--mode";
const PROMPT_FILE_NAME: &str = "agy-prompt.md";
/// Between amplihack's system-prompt text and the task.
const CONTRACT_SEPARATOR: &str = "\n\n---\n\n";

/// What `amplihack agy` adds around the caller's arguments.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AgyLaunch<'a> {
    /// amplihack's system-prompt text, put before the task.
    pub contract: Option<&'a str>,
    /// The run's operator-guidance block (#2535), put after the task.
    pub guidance: Option<&'a str>,
    /// The folder holding amplihack's skills and agents, added to agy's
    /// workspace ([`super::agy_assets`]).
    pub framework: Option<&'a std::path::Path>,
}

/// Which prompt flag a token is, with its value when attached.
fn prompt_flag(arg: &str) -> Option<(&'static str, Option<&str>)> {
    match arg {
        "-p" => return Some(("-p", None)),
        "--print" => return Some(("--print", None)),
        "--prompt" => return Some(("--prompt", None)),
        _ => {}
    }
    for (prefix, flag) in [
        ("-p=", "-p"),
        ("--print=", "--print"),
        ("--prompt=", "--prompt"),
    ] {
        if let Some(value) = arg.strip_prefix(prefix) {
            return Some((flag, Some(value)));
        }
    }
    None
}

/// Whether `args` hold `pred` as a flag before `--`. A prompt value that
/// happens to read like a flag does not count.
fn has_flag(args: &[String], pred: impl Fn(&str) -> bool) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            return false;
        }
        if pred(arg) {
            return true;
        }
        i += match prompt_flag(arg) {
            Some((_, None)) => 2,
            _ => 1,
        };
    }
    false
}

/// Whether `args` hold the caller's own permission choice before `--`:
/// agy's permission flag, or an execution mode (`--mode`, either form).
pub(crate) fn has_permission_choice(args: &[String]) -> bool {
    has_flag(args, |arg| {
        arg == SKIP_PERMISSIONS
            || arg.starts_with("--dangerously-skip-permissions=")
            || arg == MODE
            || arg.starts_with("--mode=")
    })
}

/// The private copy's text: contract, task, guidance.
pub(crate) fn compose_prompt(task: &str, launch: &AgyLaunch<'_>) -> String {
    let text = match launch.contract {
        Some(contract) => format!(
            "{}{CONTRACT_SEPARATOR}{task}",
            contract.trim_end_matches(['\n', '\r'])
        ),
        None => task.to_string(),
    };
    match launch.guidance {
        Some(block) => crate::run_guidance::append_block(&text, block),
        None => text,
    }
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

/// Rewrite `amplihack agy` passthrough arguments; see the module docs.
///
/// # Errors
///
/// - a second prompt flag was given;
/// - the private file could not be written, or its path holds a newline.
///
/// No message names argument text.
pub(crate) fn rewrite_agy_passthrough(
    args: &[String],
    launch: &AgyLaunch<'_>,
) -> Result<Rewritten> {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let mut dir: Option<TempDir> = None;
    let mut prompt_block = PromptBlock::Absent;
    let mut headless = false;
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            out.extend(args[i..].iter().cloned());
            break;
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
                // No value: agy reports the error itself.
                None => {
                    out.push(arg.to_string());
                    break;
                }
            },
        };
        if headless {
            bail!("amplihack agy: {flag} was given twice; agy takes one prompt");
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
                     agy is given the pointer unchanged and may be unable to open it."
                );
                out.extend(args[i..i + consumed].iter().cloned());
                if launch.guidance.is_some() {
                    prompt_block = PromptBlock::PromptFileNotCopied;
                }
            }
        }
        i += consumed;
    }
    let mut front: Vec<String> = Vec::new();
    if let Some(framework) = launch.framework {
        front.push(ADD_DIR.to_string());
        front.push(framework.to_string_lossy().into_owned());
    }
    if headless && !has_permission_choice(args) {
        front.push(SKIP_PERMISSIONS.to_string());
    }
    if let Some(dir) = dir.as_ref() {
        front.push(ADD_DIR.to_string());
        front.push(dir.path().to_string_lossy().into_owned());
    }
    front.extend(out);
    let mut rewritten = Rewritten::from_parts(front, None, dir);
    rewritten.prompt_block = prompt_block;
    Ok(rewritten)
}

/// Whether `args` give agy a prompt flag before `--`.
pub(crate) fn agy_has_prompt_flag(args: &[String]) -> bool {
    args.iter()
        .take_while(|a| a.as_str() != "--")
        .any(|a| prompt_flag(a).is_some())
}
