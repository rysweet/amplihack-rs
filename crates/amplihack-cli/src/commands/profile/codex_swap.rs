//! A recipe's Codex step goes on under another account (issue #2005).
//!
//! When the step's account is at a usage limit or out of credits, the other
//! accounts under the Codex profiles root are read live and the step goes on
//! under the one `codex-pick`'s rule marks. Its conversation goes with it:
//! the conversation's own file is copied to the same place there. No other
//! file of an account is opened, and a login is never read or changed.
//!
//! Each run of the step is a child amplihack (`profile::attempt`), as a
//! supervised Claude step's is.

use super::attempt::{Attempt, Program, Signals, run_attempt_with_recovery};
use super::auto_switch::rerun::{NOT_RUN_WITHOUT_A_COPY, finish};
use super::auto_switch::{SUPERVISED_ENV, sweep_rerun};
use super::limit_wait::scratch::{self, RerunStdin};
use super::usage_cmd::home_dir;
use crate::commands::launch::codex_exec_args::{Scope, parse_exec_line};
use crate::commands::launch::hook_settings::append_launch_notice;
use crate::commands::launch::model_tiers::recipe_agent_step;
use crate::commands::recipe::run::limit_patterns::{LimitKind, codex_limit};
use amplihack_utils::codex_capacity::{self, Account, AccountResult};
use anyhow::{Context, Result, anyhow, ensure};
use recipe_runner_rs::recovery::{ipc::Client, model::Outcome};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Read, Seek};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The longest first line of a conversation file that is read.
const META_MAX: u64 = 1024 * 1024;

/// Runs the step `amplihack codex -- <args>` and moves it to another account
/// at each limit. Returns the exit code to use, or `None` when the step does
/// not take part and is launched as before.
pub(crate) fn run_step(args: &[String]) -> Result<Option<i32>> {
    let Some((mut current, mut others)) = taking_part(args) else {
        return Ok(None);
    };
    let (rerun_dir, exe, signals) = match setup() {
        Ok(s) => s,
        Err(e) => return Ok(run_once(&e)),
    };
    let mut stdin = RerunStdin::capture();
    if matches!(stdin, RerunStdin::Pipe) {
        stdin =
            scratch::capture_own_prompt().map_err(|e| anyhow!("{NOT_RUN_WITHOUT_A_COPY} ({e})"))?;
    }
    let mut recovery = Client::from_environment()?;
    let mut resume: Option<String> = None;
    let mut n = 0;
    loop {
        n += 1;
        if n > 1
            && let Some(client) = &recovery
        {
            recovery = Some(client.renew()?);
        }
        let attempt = match run_attempt_with_recovery(
            &exe,
            Program::Codex {
                args: &step_args(resume.as_deref()),
                home: &current.path,
                resumed: resume.is_some(),
            },
            &rerun_dir,
            &mut stdin,
            n,
            &signals,
            recovery.as_ref(),
        ) {
            Ok(a) => a,
            Err(e) if n == 1 => {
                stdin.stand_down()?;
                return Ok(run_once(&e));
            }
            Err(e) => return Err(e),
        };
        // A client ran on the previous account, even if a signal ended it.
        // A missing program cannot have rejected the conversation.
        if n > 1 && attempt.turned_away() {
            return finish(attempt, Some(1), &mut stdin);
        }
        if stdin.prompt_cut_short() {
            return finish(attempt, None, &mut stdin);
        }
        let Some(kind) = closing_error(&attempt).and_then(|e| codex_limit(&e)) else {
            if resume.is_some() && not_resumed(&attempt) && signals.received().is_none() {
                append_launch_notice(&format!(
                    "amplihack: Codex did not go on with the conversation under account {:?}; \
                     this step starts again there",
                    current.label
                ));
                attempt.discard();
                resume = None;
                continue;
            }
            return finish(attempt, None, &mut stdin);
        };
        let reason = match kind {
            LimitKind::Credits => "out of credits",
            _ => "at its usage limit",
        };
        let (secs, _) = codex_capacity::timeout_from_env();
        let rows = codex_capacity::read_all(
            &codex_capacity::codex_bin(),
            &others,
            Duration::from_secs(secs),
        );
        if let Some(sig) = signals.received() {
            return finish(attempt, Some(128 + sig), &mut stdin);
        }
        let Some(choice) = codex_capacity::next_choice(&rows, codex_capacity::DEFAULT_FLOOR) else {
            append_launch_notice(&format!(
                "amplihack: Codex account {:?} is {reason} and no other account {}",
                current.label,
                none_has_room(&rows)
            ));
            // Only a step that ends at a limit is reported as one.
            if let Some(client) = &recovery {
                client.outcome(Outcome::UsageLimit)?;
            }
            return finish(attempt, None, &mut stdin);
        };
        let next = others.remove(choice);
        let carried = carry(&attempt, &current.path, &next.path);
        let how = match &carried {
            Ok(_) => "goes on with its conversation".to_string(),
            Err(e) => format!("starts again ({e})"),
        };
        append_launch_notice(&format!(
            "amplihack: Codex account {:?} is {reason}; this step {how} under account {:?}",
            current.label, next.label
        ));
        attempt.discard();
        resume = carried.ok();
        current = next;
    }
}

/// The step's own account and the others it may move to; `None` for a launch
/// that is not a recipe's Codex step in the form the recipe runner starts, or
/// whose home is not an account under the profiles root.
fn taking_part(args: &[String]) -> Option<(Account, Vec<Account>)> {
    let supervised = std::env::var_os(SUPERVISED_ENV).is_some_and(|v| !v.is_empty());
    let prompt = args.len().checked_sub(1)?;
    if !recipe_agent_step() || supervised || args[prompt] != "-" || args.iter().any(|a| a == "--") {
        return None;
    }
    // The launch itself reports a command line that cannot be read.
    let line = parse_exec_line(args).ok()??;
    if line.scope != Scope::Exec || line.positionals != [prompt] {
        return None;
    }
    let (mut accounts, own) = codex_capacity::own_account()?;
    let own = accounts.remove(own);
    (!accounts.is_empty()).then_some((own, accounts))
}

fn setup() -> Result<(PathBuf, PathBuf, Signals)> {
    let home = home_dir().context("HOME is not set")?;
    let rerun_dir = scratch::home_rerun_dir(&home).context("no private scratch directory")?;
    sweep_rerun(&rerun_dir);
    let exe = std::env::current_exe().context("cannot find the amplihack binary")?;
    Ok((rerun_dir, exe, Signals::register()?))
}

fn run_once(why: &anyhow::Error) -> Option<i32> {
    eprintln!("warning: this Codex step cannot move to another account ({why}); running it once");
    None
}

/// This process's own arguments, with the closing `-` turned into
/// `resume <id> -` when there is a conversation to go on with.
fn step_args(resume: Option<&str>) -> Vec<OsString> {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if let Some(id) = resume {
        args.pop();
        args.extend(["resume", id, "-"].map(OsString::from));
    }
    args
}

/// Whether a resumed run failed because Codex would not go on with the
/// conversation: it opened no session, or the service refused the reasoning
/// another account's session had encrypted.
fn not_resumed(attempt: &Attempt) -> bool {
    !attempt.succeeded()
        && !attempt.signalled()
        && (session_id(attempt.stderr().0).is_none()
            || closing_error(attempt).is_some_and(|e| e.contains("invalid_encrypted_content")))
}

/// The error a failed `codex exec` ends with. Codex 0.140.0 and 0.166.0 print
/// it as the last `ERROR: ` line of stderr, with only the token count after
/// it. Whatever precedes it is the transcript, where a limit may be text that
/// a command printed.
fn closing_error(attempt: &Attempt) -> Option<String> {
    if attempt.succeeded() || attempt.signalled() {
        return None;
    }
    let stderr = String::from_utf8_lossy(attempt.stderr().1);
    let end = stderr.trim_end();
    let end = match end.rsplit_once("\ntokens used\n") {
        Some((end, count)) if count.starts_with(|c: char| c.is_ascii_digit()) => end,
        _ => end,
    };
    end.rsplit_once("\nERROR: ").map(|(_, e)| e.to_string())
}

/// What the notice says of the other accounts when none can be taken: that
/// they are full, or which of them gave no reading and why.
fn none_has_room(rows: &[AccountResult]) -> String {
    use codex_capacity::Outcome;
    let unread: Vec<_> = rows
        .iter()
        .filter_map(|r| {
            let why = match &r.outcome {
                Outcome::Ok(_) => return None,
                Outcome::NotSignedIn => "not signed in",
                Outcome::Timeout => "timed out",
                Outcome::Error(why) => why,
                _ => "unknown answer",
            };
            Some(format!("{:?} ({why})", r.label))
        })
        .collect();
    if unread.is_empty() {
        return "has room".to_string();
    }
    format!("is known to have room; not read: {}", unread.join(", "))
}

/// The id on the `session id:` line that `codex exec` opens with.
fn session_id(stderr: &[u8]) -> Option<String> {
    String::from_utf8_lossy(stderr)
        .lines()
        .find_map(|l| uuid::Uuid::parse_str(l.trim().strip_prefix("session id: ")?).ok())
        .map(|id| id.to_string())
}

/// Copies the conversation `attempt` held under `from` to the same place
/// under `to`, and returns its id.
fn carry(attempt: &Attempt, from: &Path, to: &Path) -> Result<String> {
    let id = session_id(attempt.stderr().0).context("Codex named no conversation")?;
    let file = find(&from.join("sessions"), &format!("-{id}.jsonl"), 3)
        .context("its conversation has no file")?;
    let mut source = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(&file)?;
    ensure!(
        source.metadata()?.is_file() && opens_with(&source, &id)?,
        "its conversation has an unknown format"
    );
    source.rewind()?;
    let target = to.join(file.strip_prefix(from)?);
    if let Some(day) = target.parent() {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(day)?;
    }
    let opened = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_CLOEXEC)
        .open(&target);
    let mut copy = match opened {
        Ok(f) => f,
        // The two accounts share their `sessions` folder.
        Err(_) if fs::canonicalize(&target).ok() == Some(fs::canonicalize(&file)?) => {
            return Ok(id);
        }
        Err(e) => return Err(e.into()),
    };
    if let Err(e) = std::io::copy(&mut source, &mut copy) {
        let _ = fs::remove_file(&target);
        return Err(e.into());
    }
    Ok(id)
}

/// The newest `rollout-…<end>` file `depth` folders below `dir`.
fn find(dir: &Path, end: &str, depth: u32) -> Option<PathBuf> {
    let mut entries: Vec<_> = fs::read_dir(dir).ok()?.flatten().collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.file_name()));
    entries.iter().find_map(|e| {
        if depth > 0 {
            return find(&e.path(), end, depth - 1);
        }
        let name = e.file_name();
        let name = name.to_str()?;
        (name.starts_with("rollout-") && name.ends_with(end)).then(|| e.path())
    })
}

/// Whether the first line of `file` is the `session_meta` record of `id`.
fn opens_with(file: &fs::File, id: &str) -> Result<bool> {
    let mut first = String::new();
    BufReader::new(file.take(META_MAX)).read_line(&mut first)?;
    let meta: serde_json::Value = serde_json::from_str(&first).unwrap_or_default();
    Ok(meta["type"] == "session_meta" && meta["payload"]["id"] == id)
}
