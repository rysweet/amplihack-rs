//! One overflow attempt (issue #1621): the step run again from the start on
//! the overflow harness, through the supervisor's own attempt runner.

use super::record::{self, Event};
use super::{Reason, Step, Target, state};
use crate::commands::profile::attempt::{Attempt, Program, Signals, run_attempt_with_recovery};
use crate::commands::profile::auto_switch::fsx;
use crate::commands::profile::limit_wait::Waiter;
use crate::commands::profile::limit_wait::scratch::RerunStdin;
use anyhow::{Context, Result};
use std::path::Path;

/// What every attempt of one step shares.
pub(crate) struct Ctx<'a> {
    pub(crate) exe: &'a Path,
    pub(crate) rerun_dir: &'a Path,
    pub(crate) signals: &'a Signals,
}

/// How an overflow attempt ended (issue #1621).
pub(crate) enum Overflowed {
    /// Its result is the step's.
    Done(Finished),
    /// It met a usage limit or a rejected login of its own, so the step goes
    /// on as it would have without overflow.
    Spent,
    /// It was not run: the step's system prompt could not be read.
    NotRun,
}

/// An overflow attempt whose result is the step's (issue #1621).
pub(crate) struct Finished {
    pub(crate) attempt: Attempt,
    /// Its final message: the step's output.
    pub(crate) out: Vec<u8>,
    /// The exit code to report in place of the attempt's own: `Some(1)` for
    /// an attempt that exited 0 but left no final message ([`final_result`]).
    pub(crate) code: Option<i32>,
}

/// The largest final message an overflow attempt's result is read from.
const MAX_FINAL_MESSAGE: u64 = 64 * 1024 * 1024;

/// Runs attempt `n` of this step on `target`, from the start, with the same
/// prompt and tier (issue #1621).
///
/// `leave` is the run's overflow state to write first, as the primary's
/// wait would have planned it: `Some(until)`, the wait's deadline on the
/// wait's clock, when the step is leaving the primary now; `None` when an
/// earlier step left it and its state stands. The state is removed again
/// when the attempt meets a limit or a rejected login of its own, which is
/// [`Overflowed::Spent`]: the step then goes on as it would have without
/// overflow. Any other ending is the step's result.
#[allow(clippy::too_many_arguments)]
pub(crate) fn overflow_attempt(
    ctx: &Ctx<'_>,
    step: &Step,
    target: Target,
    reason: Reason,
    leave: Option<Option<i64>>,
    waiter: &Waiter,
    stdin: &mut RerunStdin,
    n: u32,
    recovery: &mut Option<recipe_runner_rs::recovery::ipc::Client>,
) -> Result<Overflowed> {
    let final_message = ctx
        .rerun_dir
        .join(format!("{}-{n}.final", std::process::id()));
    let launch = step
        .form()
        .and_then(|form| form.launch(target.harness, &final_message));
    let Some(launch) = launch else {
        record::emit(&Event::Skipped {
            harness: None,
            why: "launch_form",
        });
        return Ok(Overflowed::NotRun);
    };
    {
        use std::os::unix::fs::OpenOptionsExt;
        let _ = std::fs::remove_file(&final_message);
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&final_message)
            .context("cannot create the overflow attempt's final message file")?;
    }
    if let Some(until) = leave {
        let real_now = fsx::now();
        let wait_now = waiter.now();
        let saved = state::State::new(
            step.primary(),
            reason,
            until.map(|u| real_now.saturating_add(u.saturating_sub(wait_now))),
            waiter.login_digest(),
            real_now,
        );
        state::write(step.run_dir(), &saved);
    }
    record::emit(&Event::Overflow {
        from: step.primary(),
        to: target.harness,
        reason,
    });
    if n > 1
        && let Some(client) = recovery.as_ref()
    {
        *recovery = Some(client.renew()?);
    }
    let attempt = run_attempt_with_recovery(
        ctx.exe,
        Program::Overflow(&launch),
        ctx.rerun_dir,
        stdin,
        n,
        ctx.signals,
        recovery.as_ref(),
    );
    let attempt = match attempt {
        Ok(a) => a,
        Err(e) => {
            let _ = std::fs::remove_file(&final_message);
            return Err(e);
        }
    };
    let output = attempt.output();
    let spent = if output.usage_limited(waiter.now()).is_some() {
        Some("usage_limit")
    } else if output.login_rejected() {
        Some("login_rejected")
    } else if attempt.turned_away() {
        // Its own launcher found no program to run: no turn began.
        Some("program_unavailable")
    } else {
        None
    };
    if let Some(why) = spent.filter(|_| !attempt.signalled()) {
        state::remove(step.run_dir());
        record::emit(&Event::Ended {
            harness: target.harness,
            why,
        });
        attempt.discard();
        let _ = std::fs::remove_file(&final_message);
        return Ok(Overflowed::Spent);
    }
    let read = fsx::read_bounded_nofollow(&final_message, MAX_FINAL_MESSAGE);
    let _ = std::fs::remove_file(&final_message);
    let (out, missing) = final_result(read, attempt.succeeded());
    let code = missing.and_then(|why| {
        record::emit(&Event::NoFinalMessage {
            harness: target.harness,
            why,
        });
        attempt.succeeded().then_some(1)
    });
    Ok(Overflowed::Done(Finished { attempt, out, code }))
}

/// The step's output from the read of an overflow attempt's final message,
/// and why there is none to report, when there is none (issue #1621).
///
/// The file is created empty before the attempt starts, so an attempt that
/// never wrote its final message leaves it empty. An empty message is no
/// result only for an attempt that exited 0: a failed attempt's exit code is
/// already its result, and Codex writes no final message when it fails. A
/// file that is gone or cannot be read (a symlink in its place, over
/// [`MAX_FINAL_MESSAGE`], an I/O error) is reported whatever the exit code,
/// so the error is never dropped. A success with no final message is not
/// shown to be one, so the caller reports it as a failure.
pub(crate) fn final_result(
    read: std::io::Result<Option<(Vec<u8>, std::fs::Metadata)>>,
    succeeded: bool,
) -> (Vec<u8>, Option<&'static str>) {
    match read {
        Ok(Some((bytes, _))) if !bytes.is_empty() => (bytes, None),
        Ok(Some(_)) => (Vec::new(), succeeded.then_some("empty")),
        Ok(None) => (Vec::new(), Some("missing")),
        Err(_) => (Vec::new(), Some("unreadable")),
    }
}
