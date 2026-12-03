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
    /// Its result is the step's: the attempt, and its final message.
    Done(Attempt, Vec<u8>),
    /// It met a usage limit or a rejected login of its own, so the step goes
    /// on as it would have without overflow.
    Spent,
    /// It was not run: the step's system prompt could not be read.
    NotRun,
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
    let out = match fsx::read_bounded_nofollow(&final_message, MAX_FINAL_MESSAGE) {
        Ok(Some((bytes, _))) => bytes,
        _ => Vec::new(),
    };
    let _ = std::fs::remove_file(&final_message);
    Ok(Overflowed::Done(attempt, out))
}
