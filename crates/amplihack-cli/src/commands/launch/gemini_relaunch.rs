//! Issue #3819: a Gemini step started again after a short-lived stop.
//!
//! A run on Gemini turns the recipe runner's own rate-limit retry off,
//! because the runner cannot tell a quota that lifts in hours from a 429
//! that lifts in seconds: both reports carry `"code": 429` (see
//! `recipe::run::gemini_runner_retries`). `amplihack gemini` reads the
//! report, so it takes that retry over for the stops
//! `limit_patterns::gemini_short_stop` names, and for no other: a server
//! capacity shortage, a stated reset of at most five minutes, and a
//! retryable 429 that states none.
//!
//! The bounds are the runner's: five more launches by default, the same
//! backoff, and the same two variables for its delays. A wait is never
//! shorter than the time left to a stated reset. Only one layer retries:
//! this one acts only while amplihack's own zero is in force, so an operator
//! who sets `AMPLIHACK_RATELIMIT_MAX_RETRIES` gets the runner's behaviour for
//! that count, and `0` stops every stop at once.
//!
//! Each launch is a whole one, as each of the runner's attempts was. A stop
//! that is not started again fails the step with Gemini's exit code and, for
//! a quota, the limit line.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;

use super::gemini_output::Relaunchable;
use crate::commands::recipe::run::gemini_runner_retries::retries_are_amplihacks;
use amplihack_utils::launch_target::OverrideOrigin;

/// How many times Gemini is started again, the runner's own default.
const MAX_RELAUNCHES: u32 = 5;

/// The runner's variables for its first and longest delay, with its defaults.
const BASE_DELAY: (&str, u64) = ("AMPLIHACK_RATELIMIT_BASE_DELAY_SECS", 60);
const MAX_DELAY: (&str, u64) = ("AMPLIHACK_RATELIMIT_MAX_DELAY_SECS", 600);

/// What one launch tells the next.
#[derive(Debug, Default)]
pub(crate) struct Relaunch {
    /// The flag the first launch's signal handlers set. They stay installed,
    /// so the waits and the later launches read the same one.
    pub(super) shutdown: Option<Arc<AtomicBool>>,
    /// The short-lived stop the last launch ended on.
    pub(super) stopped: Option<Relaunchable>,
}

/// `amplihack gemini`: one launch, or a launch and its relaunches when this
/// is a step of a run whose rate-limit retry amplihack turned off. A launch
/// with input on its stdin is never repeated: the first one has read it.
pub(crate) fn run_gemini_launch(
    docker: bool,
    no_reflection: bool,
    subprocess_safe: bool,
    args: Vec<String>,
) -> Result<()> {
    let launch = |skip_update_check: bool, relaunch: Option<&mut Relaunch>| {
        super::run_launch_core(
            "gemini",
            "gemini",
            docker,
            false,
            false,
            true,
            skip_update_check,
            no_reflection,
            subprocess_safe,
            None,
            args.clone(),
            // Issue #1276: not the rustyclawd path, so any override in the
            // environment is the user's instruction.
            OverrideOrigin::User,
            None,
            None,
            amplihack_utils::root_sandbox::detect,
            relaunch,
        )
    };
    if !retries_are_amplihacks() || super::caller_stdin_may_hold_input() {
        return launch(false, None);
    }
    let (base, cap) = (seconds(BASE_DELAY), seconds(MAX_DELAY));
    let mut state = Relaunch::default();
    let mut done = 0;
    loop {
        let result = launch(done > 0, Some(&mut state));
        let Some(Relaunchable { stop, limit_line }) = state.stopped.take() else {
            return result;
        };
        if done < MAX_RELAUNCHES {
            done += 1;
            let now = chrono::Utc::now().timestamp();
            let wait = wait_before(done, stop.reset, now, base, cap);
            eprintln!(
                "amplihack: gemini: a short-lived stop; starting Gemini again in {}s \
                 (relaunch {done} of {MAX_RELAUNCHES})",
                wait.as_secs()
            );
            if sleep_unless(wait, state.shutdown.as_deref()) {
                continue;
            }
            eprintln!("amplihack: gemini: stopped by a signal while waiting to start again");
        } else {
            eprintln!("amplihack: gemini: still stopped after {MAX_RELAUNCHES} relaunches");
        }
        if let Some(line) = limit_line {
            eprintln!("{line}");
        }
        return result;
    }
}

/// The wait before relaunch number `relaunch` (from 1): the runner's
/// doubling backoff, or the time left to the stated reset when that is longer.
fn wait_before(relaunch: u32, reset: Option<i64>, now: i64, base: u64, cap: u64) -> Duration {
    let factor = 1u64
        .checked_shl(relaunch.saturating_sub(1))
        .unwrap_or(u64::MAX);
    let backoff = base.saturating_mul(factor).min(cap.max(base));
    let left = reset
        .and_then(|at| u64::try_from(at.saturating_sub(now)).ok())
        .unwrap_or(0);
    Duration::from_secs(backoff.max(left))
}

/// A variable's whole seconds, or its default when unset or unparsable.
fn seconds((name, default): (&str, u64)) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(default)
}

/// Sleep for `wait`; `false` as soon as `shutdown` is set.
fn sleep_unless(wait: Duration, shutdown: Option<&AtomicBool>) -> bool {
    let started = Instant::now();
    loop {
        if shutdown.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
            return false;
        }
        let left = wait.saturating_sub(started.elapsed());
        if left.is_zero() {
            return true;
        }
        std::thread::sleep(left.min(Duration::from_millis(100)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_doubles_to_the_cap_and_covers_a_stated_reset() {
        let secs = |relaunch, reset| wait_before(relaunch, reset, 1_000, 60, 600).as_secs();
        assert_eq!(
            (1..=5).map(|n| secs(n, None)).collect::<Vec<_>>(),
            [60, 120, 240, 480, 600]
        );
        assert_eq!(secs(1, Some(1_035)), 60, "the backoff is the longer");
        assert_eq!(secs(1, Some(1_290)), 290, "never before the reset");
        assert_eq!(secs(1, Some(900)), 60, "a reset that has passed");
        assert_eq!(wait_before(1, Some(1_035), 1_000, 0, 0).as_secs(), 35);
    }

    #[test]
    fn a_signal_ends_the_wait() {
        let flag = AtomicBool::new(true);
        assert!(!sleep_unless(Duration::from_secs(3600), Some(&flag)));
        assert!(sleep_unless(Duration::ZERO, None));
    }
}
