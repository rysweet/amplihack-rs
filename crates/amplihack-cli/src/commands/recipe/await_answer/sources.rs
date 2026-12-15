//! Issue #3931: event sources a deployment adds by configuration alone.
//!
//! In the user file, `~/.amplihack/config.toml`, and only there:
//!
//! ```toml
//! [await.sources.chat]
//! command = ["/usr/local/bin/chat-answer", "--channel", "ops"]
//! ```
//!
//! The command runs once per check, with no shell, with the pause's params
//! as JSON on stdin. Exit 0: the event happened, and stdout (JSON, or
//! nothing) is the result. Exit 1: not yet. Anything else is an error. The
//! program must be an absolute path. A project file cannot add a source,
//! because it arrives with a repository someone else wrote.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use super::event::{BUILTIN_KINDS, Outcome, valid_kind_name};
use crate::user_config::files::user_file;
use crate::user_config::home_dir;
use crate::user_config::safe::{insecure_reason, read_bounded};

/// The most stdout read from a source.
const MAX_SOURCE_OUTPUT: u64 = 1024 * 1024;
/// The most arguments a source command may have.
const MAX_ARGS: usize = 64;

/// The argv of source `name` in the user file at `path`.
pub(crate) fn command_in(path: &Path, name: &str) -> Result<Vec<String>> {
    if BUILTIN_KINDS.contains(&name) || !valid_kind_name(name) {
        bail!("{name:?} cannot name an event source");
    }
    let text = read_bounded(path)
        .map_err(|reason| anyhow::anyhow!("{}: {reason}", path.display()))?
        .with_context(|| {
            format!(
                "no event source {name:?}: {} does not exist",
                path.display()
            )
        })?;
    if let Some(reason) = insecure_reason(path) {
        bail!(
            "{}: {reason}; event sources are not read from it",
            path.display()
        );
    }
    let doc: toml::Table = text
        .parse()
        .with_context(|| format!("{}: not valid TOML", path.display()))?;
    let command = doc
        .get("await")
        .and_then(|t| t.get("sources"))
        .and_then(|t| t.get(name))
        .and_then(|t| t.get("command"))
        .with_context(|| format!("no event source {name:?} in {}", path.display()))?;
    let argv: Vec<String> = command
        .as_array()
        .context("await.sources command must be an array of strings")?
        .iter()
        .map(|v| v.as_str().map(str::to_string))
        .collect::<Option<_>>()
        .context("await.sources command must be an array of strings")?;
    let Some(program) = argv.first() else {
        bail!("await.sources.{name}.command is empty");
    };
    if !Path::new(program).is_absolute() {
        bail!("await.sources.{name}.command must start with an absolute path");
    }
    if argv.len() > MAX_ARGS || argv.iter().any(|a| a.contains('\0')) {
        bail!("await.sources.{name}.command is not a usable argument list");
    }
    Ok(argv)
}

/// The user file, when there is a home.
fn user_config_path() -> Result<PathBuf> {
    let home = home_dir().context("no HOME, so no configured event sources")?;
    Ok(user_file(&home))
}

/// The argv of configured source `name`.
pub(crate) fn command_for(name: &str) -> Result<Vec<String>> {
    command_in(&user_config_path()?, name)
}

/// Runs source `name` once with `params` on stdin.
pub(crate) fn check(name: &str, params: &Value) -> Result<Outcome> {
    run_source(&command_for(name)?, params)
}

/// Runs `argv` once with `params` as JSON on stdin and reads its answer.
pub(crate) fn run_source(argv: &[String], params: &Value) -> Result<Outcome> {
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .with_context(|| format!("cannot run event source {}", argv[0]))?;
    let input = serde_json::to_vec(params)?;
    if let Some(mut stdin) = child.stdin.take() {
        // A source that does not read its stdin closes the pipe; that is
        // its business, not an error.
        let _ = stdin.write_all(&input);
    }
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .context("event source stdout")?
        .take(MAX_SOURCE_OUTPUT)
        .read_to_end(&mut out)?;
    let status = child.wait()?;
    match status.code() {
        Some(0) => {
            let text = String::from_utf8_lossy(&out);
            let result = if text.trim().is_empty() {
                Value::Null
            } else {
                serde_json::from_str(text.trim())
                    .context("event source printed something that is not JSON")?
            };
            Ok(Outcome::Occurred(result))
        }
        Some(1) => Ok(Outcome::NotYet),
        _ => bail!("event source {} failed ({status})", argv[0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn write(path: &Path, text: &str, mode: u32) {
        std::fs::write(path, text).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_source_is_read_from_the_user_file() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        write(
            &cfg,
            "[await.sources.chat]\ncommand = [\"/bin/true\", \"-x\"]\n",
            0o600,
        );
        assert_eq!(command_in(&cfg, "chat").unwrap(), vec!["/bin/true", "-x"]);
        assert!(command_in(&cfg, "other").is_err());
        assert!(command_in(&cfg, "question").is_err());
    }

    #[test]
    fn a_relative_program_or_a_string_command_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = tmp.path().join("config.toml");
        write(&cfg, "[await.sources.chat]\ncommand = [\"true\"]\n", 0o600);
        assert!(command_in(&cfg, "chat").is_err());
        write(
            &cfg,
            "[await.sources.chat]\ncommand = \"/bin/true\"\n",
            0o600,
        );
        assert!(command_in(&cfg, "chat").is_err());
    }

    #[test]
    fn exit_codes_map_to_occurred_not_yet_and_error() {
        let tmp = tempfile::tempdir().unwrap();
        let script = tmp.path().join("src.sh");
        write(
            &script,
            "#!/bin/sh\nread line\ncase \"$line\" in *yes*) echo '{\"ok\":1}'; exit 0;; *no*) exit 1;; *) exit 5;; esac\n",
            0o700,
        );
        let argv = vec![script.display().to_string()];
        assert_eq!(
            run_source(&argv, &serde_json::json!({"v": "yes"})).unwrap(),
            Outcome::Occurred(serde_json::json!({"ok": 1}))
        );
        assert_eq!(
            run_source(&argv, &serde_json::json!({"v": "no"})).unwrap(),
            Outcome::NotYet
        );
        assert!(run_source(&argv, &serde_json::json!({"v": "x"})).is_err());
    }
}
