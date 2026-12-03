//! The recipe runner's Claude launch form, and the same step's launch on an
//! overflow harness (issue #1621).
//!
//! The runner starts a Claude step as `amplihack claude --
//! --system-prompt-file <file> -p [--add-dir .] [--model <m>]`, with the task
//! and its footer on stdin. It starts a Codex step as `amplihack codex --
//! exec --output-last-message <file> [--model <m>] -`, with one envelope on
//! stdin: `# System instructions\n<system>\n\n# Task instructions\n<task
//! and footer>`. Both use the same system text and the same footer, so the
//! Codex envelope is exactly the bytes of the system prompt file between a
//! fixed head and a fixed middle, followed by the Claude step's stdin. That
//! is what makes a Claude step's prompt something another harness can be
//! given whole. Any other form is held to Claude (`launch_form`).

use super::Harness;
use crate::commands::launch::model_tiers::table::Tier;
use crate::commands::profile::limit_wait::claude_args;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The envelope's head and middle, as the runner writes them for Codex.
const SYSTEM_HEAD: &[u8] = b"# System instructions\n";
const TASK_HEAD: &[u8] = b"\n\n# Task instructions\n";

/// The largest system prompt file read. A runner prompt is a few kilobytes;
/// a larger file is not one, and the step is held to its harness.
pub(crate) const MAX_SYSTEM_PROMPT: u64 = 4 * 1024 * 1024;

/// A Claude step in the runner's form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Form {
    /// The `--system-prompt-file` value.
    pub(crate) system_prompt_file: PathBuf,
    /// The tier word the step asked for, when it asked for one. A concrete
    /// Claude model name means nothing to another harness and is dropped.
    pub(crate) tier: Option<String>,
}

/// One overflow attempt's command line and what it reads first on stdin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Launch {
    pub(crate) harness: Harness,
    /// The arguments after the amplihack binary.
    pub(crate) args: Vec<OsString>,
    /// Written to the attempt's stdin before the step's own prompt.
    pub(crate) prefix: Vec<u8>,
}

impl Form {
    /// The form of `args`, a Claude step's arguments; `None` unless it is the
    /// runner's: a bare print flag with no prompt in the arguments, a
    /// `--system-prompt-file`, and no `--input-format`.
    pub(crate) fn parse<S: AsRef<str>>(args: &[S]) -> Option<Self> {
        let parsed = claude_args::parse(args);
        if !parsed.print || parsed.prompt {
            return None;
        }
        let mut system_prompt_file = None;
        let mut model = None;
        let mut i = 0;
        while i < args.len() {
            let arg = args[i].as_ref();
            if arg == "--" {
                break;
            }
            let end = claude_args::option_end(args, i);
            let (name, inline) = match arg.strip_prefix("--").map(|l| l.split_once('=')) {
                Some(Some((name, value))) => (name, Some(value.to_string())),
                Some(None) => (&arg[2..], None),
                None => ("", None),
            };
            let value = || {
                inline
                    .clone()
                    .or_else(|| args.get(i + 1).map(|v| v.as_ref().to_string()))
            };
            match name {
                "system-prompt-file" => system_prompt_file = value(),
                "model" => model = value(),
                "input-format" => return None,
                _ => {}
            }
            i = end.max(i + 1);
        }
        let system_prompt_file = PathBuf::from(system_prompt_file.filter(|v| !v.is_empty())?);
        let tier = model.filter(|m| Tier::parse(m).is_some());
        Some(Self {
            system_prompt_file,
            tier,
        })
    }

    /// The launch of this step on `harness`, whose final message goes to
    /// `final_message`; `None` for a harness with no adapter, or when the
    /// system prompt file cannot be read.
    pub(crate) fn launch(&self, harness: Harness, final_message: &Path) -> Option<Launch> {
        if harness != Harness::Codex {
            return None;
        }
        let system = read_system_prompt(&self.system_prompt_file)?;
        let mut args: Vec<OsString> = ["codex", "--", "exec", "--output-last-message"]
            .into_iter()
            .map(OsString::from)
            .collect();
        args.push(final_message.as_os_str().to_owned());
        if let Some(tier) = &self.tier {
            args.push("--model".into());
            args.push(tier.into());
        }
        args.push("-".into());
        Some(Launch {
            harness,
            args,
            prefix: envelope_prefix(&system),
        })
    }
}

/// What a Codex step reads before the task: the head, the system text and
/// the middle.
pub(crate) fn envelope_prefix(system: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SYSTEM_HEAD.len() + system.len() + TASK_HEAD.len());
    out.extend_from_slice(SYSTEM_HEAD);
    out.extend_from_slice(system);
    out.extend_from_slice(TASK_HEAD);
    out
}

/// The system prompt file's bytes: a regular file, never followed as a
/// symlink, at most [`MAX_SYSTEM_PROMPT`].
fn read_system_prompt(path: &Path) -> Option<Vec<u8>> {
    match amplihack_utils::secure_files::read_bounded_nofollow(path, MAX_SYSTEM_PROMPT) {
        Ok(Some((bytes, _))) => Some(bytes),
        _ => None,
    }
}
