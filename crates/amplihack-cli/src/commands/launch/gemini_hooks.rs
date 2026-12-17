//! Issue #3819: amplihack's hooks for an `amplihack gemini` launch.
//!
//! Gemini CLI 0.74.0 takes hooks from its settings files and from the
//! extensions in `<home>/.gemini/extensions`. It skips a system settings file
//! that root does not own, whatever `GEMINI_CLI_SYSTEM_SETTINGS_PATH` says, so
//! amplihack cannot pass one. `GEMINI_CLI_HOME` moves the home it looks in;
//! its `docs/cli/enterprise.md` describes that for isolating one job.
//!
//! Each launch gets a private home (0700, under the amplihack home's
//! `runtime/`) and names it in `GEMINI_CLI_HOME` for the child only:
//!
//! ```text
//! gemini-home-<pid>-XXXXXX/
//!   user-home                         -> the home Gemini would have used
//!   gemini-child                      the started Gemini's process id
//!   .env, .agents                     -> the user's, when present
//!   .gemini/<entry>                   -> ~/.gemini/<entry>, for each entry
//!   .gemini/extensions/<entry>        -> ~/.gemini/extensions/<entry>
//!   .gemini/extensions/amplihack-launch-hooks/
//!     gemini-extension.json, hooks/hooks.json
//! ```
//!
//! amplihack adds nothing of its own to the user's `~/.gemini`, and reads and
//! copies no credential: the login is reached through its link. Gemini saves
//! some files by renaming a new one into place, which replaces the link. When
//! the launch ends those files are moved to where Gemini would have saved them
//! (`give_back`), the later write winning, as it does when two Gemini sessions
//! share one folder. A launcher that was killed cannot do this, so the next
//! launch does it, once the Gemini it started has gone too: `gemini-child`
//! names that process.
//!
//! Each hook is `env AMPLIHACK_HOOK_PROTOCOL=gemini <amplihack-hooks> <sub>`
//! under Gemini's event for it; `amplihack-hooks` maps the payloads and
//! answers (`protocol/gemini.rs`). Timeouts are in milliseconds for Gemini.
//!
//! | amplihack (Claude Code) event | Gemini event   |
//! |-------------------------------|----------------|
//! | `PreToolUse`                  | `BeforeTool`   |
//! | `PostToolUse`                 | `AfterTool`    |
//! | `UserPromptSubmit`            | `BeforeAgent`  |
//! | `Stop`                        | `AfterAgent`   |
//! | `SessionStart`                | `SessionStart` |
//! | `SessionEnd`                  | `SessionEnd`   |
//! | `PreCompact`                  | `PreCompress`  |
//!
//! Gemini has no equivalent for the two background resume hooks
//! (`StopFailure` `limit-resume` and `Stop` `move-resume`): it has no
//! failed-turn event and runs no hook in the background to wake a session
//! (`docs/reference/gemini-agent-binary.md`).

use super::hook_settings::{LAUNCH_FILE, WriteError, home_is_private, private_runtime_dir};
use crate::commands::install::hook_block::{TableHook, hook_target, quoted_hooks_binary, table};
use serde_json::{Map, Value, json};
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};

/// The variable naming the home whose `.gemini` Gemini uses.
pub(crate) const GEMINI_HOME_ENV: &str = "GEMINI_CLI_HOME";
/// The home Gemini would have used without amplihack. A launch made from
/// inside a Gemini session inherits that session's private home, which may
/// be gone before the new launch ends, and links to this one instead.
pub(crate) const USER_HOME_ENV: &str = "AMPLIHACK_GEMINI_USER_HOME";
const HOME_PREFIX: &str = "gemini-home-";
const USER_HOME_LINK: &str = "user-home";
/// The file naming the Gemini process that uses a private home: its process
/// id and, where the system gives one, its start time.
const CHILD_FILE: &str = "gemini-child";
const GEMINI_DIR: &str = ".gemini";
const EXTENSIONS: &str = "extensions";
/// The extension's name and its folder. Gemini refuses to start when two
/// extensions have one name, so it is not plain `amplihack`.
const EXTENSION: &str = "amplihack-launch-hooks";

/// Gemini's event for an entry of amplihack's hook table, `None` when Gemini
/// has none.
pub(crate) fn gemini_event(hook: &TableHook) -> Option<&'static str> {
    if hook.background {
        return None;
    }
    Some(match hook.event {
        "PreToolUse" => "BeforeTool",
        "PostToolUse" => "AfterTool",
        "UserPromptSubmit" => "BeforeAgent",
        "Stop" => "AfterAgent",
        "SessionStart" => "SessionStart",
        "SessionEnd" => "SessionEnd",
        "PreCompact" => "PreCompress",
        _ => return None,
    })
}

/// The entries of amplihack's hook table that Gemini has no event for.
#[cfg(test)]
pub(crate) fn without_equivalent() -> Vec<TableHook> {
    table()
        .into_iter()
        .filter(|hook| gemini_event(hook).is_none())
        .collect()
}

/// amplihack's hooks for Gemini, keyed by Gemini event, in table order.
pub(crate) fn hooks_block(bin: &Path) -> Map<String, Value> {
    let quoted = quoted_hooks_binary(bin);
    let mut events = Map::new();
    for hook in table() {
        let Some(event) = gemini_event(&hook) else {
            continue;
        };
        let mut entry = Map::new();
        entry.insert("type".into(), json!("command"));
        entry.insert(
            "name".into(),
            json!(format!("amplihack {}", hook.subcommand)),
        );
        entry.insert(
            "command".into(),
            json!(format!(
                "env AMPLIHACK_HOOK_PROTOCOL=gemini {quoted} {}",
                hook.subcommand
            )),
        );
        if let Some(secs) = hook.timeout_secs {
            entry.insert("timeout".into(), json!(secs * 1000));
        }
        let mut group = Map::new();
        if let Some(matcher) = hook.matcher {
            group.insert("matcher".into(), json!(matcher));
        }
        group.insert("hooks".into(), Value::Array(vec![Value::Object(entry)]));
        let slot = events
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(groups) = slot {
            groups.push(Value::Object(group));
        }
    }
    events
}

/// Gemini's subcommands that manage its own configuration. They run no agent,
/// so they need no hooks, and work on the user's own folder.
const MANAGEMENT: &[&str] = &[
    "extensions",
    "extension",
    "gemma",
    "hooks",
    "hook",
    "mcp",
    "skills",
    "skill",
];

/// What the caller's arguments and environment mean for the hooks: `None` to
/// add them, `Some(reason)` to leave them out.
fn not_wanted(args: &[String], sandbox_env: Option<&OsStr>) -> Option<Option<String>> {
    if args
        .first()
        .is_some_and(|arg| MANAGEMENT.contains(&arg.as_str()))
    {
        return Some(None);
    }
    let flags = || args.iter().take_while(|arg| *arg != "--");
    if flags().any(|a| a == "-e" || a == "--extensions" || a.starts_with("--extensions=")) {
        return Some(Some(
            "the caller's --extensions list decides which extensions run".to_string(),
        ));
    }
    let sandboxed = flags().any(|a| a == "-s" || a == "--sandbox" || a == "--sandbox=true")
        || sandbox_env.is_some_and(|v| !v.is_empty() && v != "false" && v != "0");
    sandboxed.then(|| Some("a Gemini sandbox cannot reach the hooks binary".to_string()))
}

/// The home to link to: the recorded user home when the inherited one is a
/// private home amplihack made, else the inherited one, else `HOME`.
fn source_home(
    gemini_home: Option<OsString>,
    user_home: Option<OsString>,
    home: Option<OsString>,
) -> Option<PathBuf> {
    let set = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
    let Some(inherited) = set(gemini_home) else {
        return set(home);
    };
    let ours = inherited
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with(HOME_PREFIX));
    if ours {
        set(user_home).or_else(|| set(home))
    } else {
        Some(inherited)
    }
}

/// The `.gemini` folder of the user's own home, from `var`: never the private
/// home of one launch. The goal loop's limit wait watches the login there.
pub(crate) fn user_gemini_dir(var: impl Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    source_home(var(GEMINI_HOME_ENV), var(USER_HOME_ENV), var("HOME"))
        .map(|home| home.join(GEMINI_DIR))
}

#[cfg(unix)]
fn link(target: &Path, at: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(target, at)
}

#[cfg(not(unix))]
fn link(_target: &Path, _at: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Links every entry of `from` into `to`, except `skip`. A missing `from` has
/// no entries.
fn link_entries(from: &Path, to: &Path, skip: &str) -> io::Result<()> {
    let entries = match std::fs::read_dir(from) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if entry.file_name() != skip {
            link(&entry.path(), &to.join(entry.file_name()))?;
        }
    }
    Ok(())
}

/// Fills the private home `root`; see the module documentation.
fn fill(root: &Path, user_home: &Path, bin: &Path) -> io::Result<()> {
    link(user_home, &root.join(USER_HOME_LINK))?;
    for name in [".env", ".agents"] {
        let theirs = user_home.join(name);
        if theirs.exists() {
            link(&theirs, &root.join(name))?;
        }
    }
    let theirs = user_home.join(GEMINI_DIR);
    let ours = root.join(GEMINI_DIR);
    let extensions = ours.join(EXTENSIONS);
    let hooks = extensions.join(EXTENSION).join("hooks");
    std::fs::create_dir_all(&hooks)?;
    link_entries(&theirs, &ours, EXTENSIONS)?;
    link_entries(&theirs.join(EXTENSIONS), &extensions, EXTENSION)?;
    std::fs::write(
        extensions.join(EXTENSION).join("gemini-extension.json"),
        json!({"name": EXTENSION, "version": env!("CARGO_PKG_VERSION")}).to_string(),
    )?;
    std::fs::write(
        hooks.join("hooks.json"),
        json!({"hooks": hooks_block(bin)}).to_string(),
    )
}

/// Whether `new` was written after `old`. Unreadable times answer no, so the
/// user's file is kept.
fn newer(new: &Path, old: &Path) -> bool {
    let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified());
    matches!((time(new), time(old)), (Ok(new), Ok(old)) if new > old)
}

/// Moves one file, through a private copy beside `to` when the two are on
/// different file systems. A link at `to` is followed, not replaced.
fn move_file(from: &Path, to: &Path) -> io::Result<()> {
    let to = std::fs::canonicalize(to).unwrap_or_else(|_| to.to_path_buf());
    if std::fs::rename(from, &to).is_ok() {
        return Ok(());
    }
    let dir = to.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let mut copy = tempfile::NamedTempFile::new_in(dir)?;
    io::copy(&mut std::fs::File::open(from)?, &mut copy)?;
    copy.persist(&to).map_err(|error| error.error)?;
    Ok(())
}

/// Moves what Gemini saved in `from` to `to`: everything there that is not a
/// link. Returns the names that could not be moved.
fn give_back(from: &Path, to: &Path, unsaved: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name();
        let text = name.to_string_lossy().into_owned();
        // A link is untouched. Lock and temporary files are of no use later.
        if kind.is_symlink()
            || name == EXTENSION
            || text.ends_with(".lock")
            || text.ends_with(".tmp")
        {
            continue;
        }
        let (source, target) = (entry.path(), to.join(&name));
        if kind.is_dir() {
            // A whole new folder keeps its modes when it can be renamed.
            let moved = !target.exists()
                && std::fs::create_dir_all(to).is_ok()
                && std::fs::rename(&source, &target).is_ok();
            if moved {
                continue;
            }
            if target.is_dir() || std::fs::create_dir_all(&target).is_ok() {
                give_back(&source, &target, unsaved);
            } else {
                unsaved.push(text);
            }
        } else if (!target.exists() || newer(&source, &target))
            && (std::fs::create_dir_all(to).is_err() || move_file(&source, &target).is_err())
        {
            unsaved.push(text);
        }
    }
}

/// Gives back what Gemini saved in the private home `root`, then removes it.
fn finish(root: &Path) {
    let Ok(user_home) = std::fs::read_link(root.join(USER_HOME_LINK)) else {
        let _ = std::fs::remove_dir_all(root);
        return;
    };
    let mut unsaved = Vec::new();
    let ours = root.join(GEMINI_DIR);
    // `extensions` always exists here; it is not a reason to make the user's.
    let extensions = ours.join(EXTENSIONS);
    let _ = std::fs::remove_dir_all(extensions.join(EXTENSION));
    if std::fs::read_dir(&extensions).is_ok_and(|mut dir| dir.next().is_none()) {
        let _ = std::fs::remove_dir(&extensions);
    }
    give_back(&ours, &user_home.join(GEMINI_DIR), &mut unsaved);
    if !unsaved.is_empty() {
        eprintln!(
            "amplihack: warning: Gemini's changes to {} were not saved to {}.",
            unsaved.join(", "),
            user_home.join(GEMINI_DIR).display()
        );
    }
    // Links are removed, never followed.
    let _ = std::fs::remove_dir_all(root);
}

/// Records `pid` as the Gemini process that uses the private home `root`.
fn record_child(root: &Path, pid: u32) -> io::Result<()> {
    let start = crate::run_guidance::step::process_start(pid)
        .map(|start| start.to_string())
        .unwrap_or_default();
    std::fs::write(root.join(CHILD_FILE), format!("{pid} {start}\n"))
}

/// Whether the Gemini process recorded in the private home `root` still runs.
/// The start time tells it from a later process with the same id. A home with
/// no record has no such process: the launcher died before it started one.
fn child_alive(root: &Path) -> bool {
    use crate::run_guidance::step::{judge_alive, pid_exists, process_start};
    let Ok(text) = std::fs::read_to_string(root.join(CHILD_FILE)) else {
        return false;
    };
    let mut words = text.split_whitespace();
    let Some(pid) = words.next().and_then(|pid| pid.parse::<u32>().ok()) else {
        return false;
    };
    let start = words.next().and_then(|start| start.parse::<u64>().ok());
    judge_alive(start, process_start(pid), pid_exists(pid))
}

/// Finishes the private homes of launchers that no longer exist. The owner's
/// process id is in the name. A launcher killed outright can leave its Gemini
/// running; that home stays until a launch after Gemini has gone.
fn sweep(runtime: &Path) {
    let Ok(entries) = std::fs::read_dir(runtime) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let owner = name
            .to_str()
            .and_then(|n| n.strip_prefix(HOME_PREFIX))
            .and_then(|rest| rest.split('-').next())
            .and_then(|pid| pid.parse::<u32>().ok());
        if owner.is_some_and(|pid| !crate::run_guidance::step::pid_exists(pid))
            && entry.file_type().is_ok_and(|t| t.is_dir())
            && !child_alive(&entry.path())
        {
            finish(&entry.path());
        }
    }
}

/// The private home of one launch. Keep it until the child has exited;
/// dropping it gives back what Gemini saved and removes it.
pub(crate) struct Applied {
    root: PathBuf,
    user_home: PathBuf,
}

impl Applied {
    pub(crate) fn apply(&self, command: &mut std::process::Command) {
        command
            .env(GEMINI_HOME_ENV, &self.root)
            .env(USER_HOME_ENV, &self.user_home);
    }

    /// Names the started Gemini in the home, so that a later launch leaves
    /// the home alone while that process runs, even if this one is killed.
    pub(crate) fn started(&self, pid: u32) {
        if let Err(error) = record_child(&self.root, pid) {
            eprintln!(
                "amplihack: warning: the Gemini process was not recorded in its private home \
                 ({}); if this launcher is killed, the next launch may remove that home while \
                 Gemini still uses it.",
                error.kind()
            );
        }
    }
}

impl Drop for Applied {
    fn drop(&mut self) {
        finish(&self.root);
    }
}

/// What a Gemini launch does about amplihack's hooks.
pub(crate) enum Prepared {
    Applied(Applied),
    /// Not added. `Some(text)` is a warning for the user; `None` is a quiet
    /// skip, as for a Claude launch with no hooks binary.
    Skipped(Option<String>),
}

/// Makes the launch's private home; see the module documentation.
pub(crate) fn prepare(args: &[String]) -> Prepared {
    if let Some(reason) = not_wanted(args, std::env::var_os("GEMINI_SANDBOX").as_deref()) {
        return Prepared::Skipped(reason);
    }
    let Some(target) = hook_target() else {
        tracing::debug!("no hooks binary; Gemini launch has no amplihack hooks");
        return Prepared::Skipped(None);
    };
    let Ok(home) = super::contract_file::contract_home() else {
        return Prepared::Skipped(None);
    };
    let launch_file = home.join(LAUNCH_FILE);
    let Some(runtime) = launch_file.parent() else {
        return Prepared::Skipped(None);
    };
    if !home.is_absolute() || !home_is_private(&home) {
        return Prepared::Skipped(Some(format!(
            "{} must be a directory owned by you that others cannot write",
            home.display()
        )));
    }
    match private_runtime_dir(runtime) {
        Ok(()) => {}
        Err(WriteError::NotPrivate) => {
            return Prepared::Skipped(Some(format!("{} must be private", runtime.display())));
        }
        Err(WriteError::Io(why)) => return Prepared::Skipped(Some(why)),
    }
    let Some(user_home) = source_home(
        std::env::var_os(GEMINI_HOME_ENV),
        std::env::var_os(USER_HOME_ENV),
        std::env::var_os("HOME"),
    )
    .and_then(|path| std::path::absolute(path).ok()) else {
        return Prepared::Skipped(Some("HOME is not set".to_string()));
    };
    sweep(runtime);
    let made = tempfile::Builder::new()
        .prefix(&format!("{HOME_PREFIX}{}-", std::process::id()))
        .tempdir_in(runtime)
        .and_then(|dir| {
            fill(dir.path(), &user_home, &target.bin)?;
            Ok(dir.keep())
        });
    match made {
        Ok(root) => Prepared::Applied(Applied { root, user_home }),
        Err(error) => Prepared::Skipped(Some(format!(
            "the per-launch Gemini home was not made ({})",
            error.kind()
        ))),
    }
}

/// One line on stderr for a skip the user should know about.
pub(crate) fn report_skip(reason: &str) {
    eprintln!("amplihack: warning: amplihack hooks not added to this Gemini launch: {reason}.");
}

#[cfg(test)]
#[path = "tests_gemini_hooks.rs"]
mod tests;
