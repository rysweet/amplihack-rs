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
//! With the usage-limit wait off (`AMPLIHACK_USAGE_LIMIT_WAIT=0`, which the
//! runner sets for a turn that a stand-in can follow), a stop that is a usage
//! limit ends the step at once, however soon its reset (issue #4218). A server
//! capacity shortage that states no reset is no usage limit and is still
//! started again; one that states a reset is a usage limit.
//!
//! Each launch is a whole one, as each of the runner's attempts was. A stop
//! that is not started again fails the step with Gemini's exit code and, for
//! a quota, the limit line.
//!
//! Stdin does not turn the relaunch off, and no timer decides what a step
//! is given. The runner (recipe-runner-rs `430a09ed`,
//! `src/adapters/cli_subprocess.rs`) pipes stdin only to `claude`, `launch`
//! and RustyClawd steps, so a `gemini` step inherits the stdin of whoever
//! started `amplihack recipe run`: input the runner never meant for the step.
//! Gemini's `-p` reads stdin as well as its argument ("Appended to input on
//! stdin (if any)", `fixtures/gemini-help-0.74.0.txt`), so what each launch
//! gets is settled once, before the first launch ([`settle_stdin`]):
//!
//! - a terminal, `/dev/null` or an empty file is inherited;
//! - a non-empty regular file is reopened from the offset it had, for every
//!   launch, and is never read into memory;
//! - a pipe or a socket gives every launch no stdin, and a line on stderr
//!   says so, unless the operator sets [`STDIN_OPT_IN`] to `read`. Then it is
//!   read to its end before the first launch, at most [`CAPTURE_LIMIT`]
//!   bytes: a pipe that gives more stops the step before Gemini starts, with
//!   a message saying why. With the opt-in, a producer that never closes the
//!   pipe holds the step, as it would hold any `-p` reader of stdin.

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
    /// A previous launch actually started Gemini in this step.
    pub(super) started: bool,
    /// The short-lived stop the last launch ended on.
    pub(super) stopped: Option<Relaunchable>,
    /// What each launch is given as its stdin.
    pub(super) stdin: StepStdin,
}

/// A relaunched step's stdin, settled once for all its launches.
#[derive(Debug, Default)]
pub(crate) enum StepStdin {
    /// amplihack's own: a terminal, `/dev/null` or an empty file, none of
    /// which a launch can use up.
    #[default]
    Inherit,
    /// Each launch gets none.
    Null,
    /// A file each launch reads from offset `from`: the caller's own regular
    /// file, or an unnamed file holding what an opted-in pipe gave.
    Rewound { file: std::fs::File, from: u64 },
}

impl StepStdin {
    /// The stdin for the next launch, or `None` to inherit amplihack's.
    pub(super) fn for_launch(&self) -> std::io::Result<Option<std::process::Stdio>> {
        use std::io::{Seek, SeekFrom};
        match self {
            Self::Inherit => Ok(None),
            Self::Null => Ok(Some(std::process::Stdio::null())),
            Self::Rewound { file, from } => {
                let mut file = file.try_clone()?;
                file.seek(SeekFrom::Start(*from))?;
                Ok(Some(file.into()))
            }
        }
    }
}

/// The operator's switch for a pipe or socket on a relaunched step's stdin:
/// `read` reads it once for every launch; anything else, or unset, gives
/// every launch no stdin.
pub(super) const STDIN_OPT_IN: &str = "AMPLIHACK_GEMINI_STEP_STDIN";

/// The most an opted-in pipe may give: 8 MiB.
pub(super) const CAPTURE_LIMIT: u64 = 8 * 1024 * 1024;

/// `amplihack gemini`: one launch, or a launch and its relaunches when this
/// is a step of a run whose rate-limit retry amplihack turned off. Input on
/// stdin is read once and given to every launch.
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
    if !retries_are_amplihacks() {
        return launch(false, None);
    }
    let mut state = Relaunch::default();
    if super::caller_stdin_may_hold_input() {
        state.stdin = settle_stdin()?;
    }
    let (base, cap) = (seconds(BASE_DELAY), seconds(MAX_DELAY));
    let mut done = 0;
    loop {
        let result = launch(done > 0, Some(&mut state));
        let Some(Relaunchable { stop, limit_line }) = state.stopped.take() else {
            return result;
        };
        if limit_line.is_some() && !usage_limit_wait_is_on() {
            eprintln!("amplihack: gemini: the usage-limit wait is off; not starting again");
        } else if done < MAX_RELAUNCHES {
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

/// Whether a step of this folder waits at a usage limit.
fn usage_limit_wait_is_on() -> bool {
    let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
    crate::commands::profile::limit_wait::settings::resolve(&cwd).enabled
}

/// What every launch of a relaunched step gets on stdin, when amplihack's
/// stdin is a pipe, a socket or a non-empty file (see the module notes).
#[cfg(unix)]
fn settle_stdin() -> Result<StepStdin> {
    use std::io::Seek;
    use std::os::fd::AsFd;
    let mut file = std::fs::File::from(std::io::stdin().as_fd().try_clone_to_owned()?);
    if file.metadata()?.is_file() {
        let from = file.stream_position()?;
        return Ok(StepStdin::Rewound { file, from });
    }
    if pipe_read_opted_in(std::env::var(STDIN_OPT_IN).ok().as_deref()) {
        return capture_stdin(file, CAPTURE_LIMIT);
    }
    eprintln!(
        "amplihack: gemini: stdin is a pipe or socket; Gemini is started with no \
         stdin (set {STDIN_OPT_IN}=read to give it what arrives there)"
    );
    Ok(StepStdin::Null)
}

#[cfg(not(unix))]
fn settle_stdin() -> Result<StepStdin> {
    Ok(StepStdin::Inherit)
}

/// The operator asked for a pipe on stdin to be read.
fn pipe_read_opted_in(value: Option<&str>) -> bool {
    value.is_some_and(|v| v.trim() == "read")
}

/// Read `input` to its end, once for every launch: at most `limit` bytes,
/// or an error that stops the step before Gemini starts.
pub(super) fn capture_stdin<R: std::io::Read>(input: R, limit: u64) -> Result<StepStdin> {
    use std::io::{Read, Seek, SeekFrom, Write};
    let mut bytes = Vec::new();
    input
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| anyhow::anyhow!("amplihack: gemini: reading stdin failed: {e}"))?;
    if bytes.len() as u64 > limit {
        anyhow::bail!(
            "amplihack: gemini: more than {limit} bytes arrived on stdin with \
             {STDIN_OPT_IN}=read; the step is stopped before Gemini starts"
        );
    }
    if bytes.is_empty() {
        return Ok(StepStdin::Null);
    }
    let mut file = tempfile::tempfile()?;
    file.write_all(&bytes)?;
    file.seek(SeekFrom::Start(0))?;
    Ok(StepStdin::Rewound { file, from: 0 })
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

    fn read_all(stdin: &StepStdin) -> Vec<u8> {
        use std::io::Read;
        let Some(launch) = stdin.for_launch().unwrap() else {
            panic!("expected a file, got {stdin:?}");
        };
        let StepStdin::Rewound { file, .. } = stdin else {
            panic!("expected a file, got {stdin:?}");
        };
        drop(launch);
        // The launch's copy shares the offset `for_launch` set.
        let mut out = Vec::new();
        file.try_clone().unwrap().read_to_end(&mut out).unwrap();
        out
    }

    #[test]
    fn input_on_stdin_is_kept_for_every_launch() {
        let stdin = capture_stdin(&b"piped task"[..], CAPTURE_LIMIT).unwrap();
        assert_eq!(read_all(&stdin), b"piped task");
        // A launch that read it to the end leaves it whole for the next.
        assert_eq!(read_all(&stdin), b"piped task");
    }

    #[test]
    fn a_closed_empty_pipe_gives_no_stdin() {
        let stdin = capture_stdin(std::io::empty(), CAPTURE_LIMIT).unwrap();
        assert!(matches!(stdin, StepStdin::Null), "{stdin:?}");
    }

    #[test]
    fn input_at_the_limit_is_kept_and_more_stops_the_step() {
        let at = vec![b'x'; 16];
        assert_eq!(read_all(&capture_stdin(&at[..], 16).unwrap()), at);
        let over = [b'x'; 17];
        let err = capture_stdin(&over[..], 16).unwrap_err().to_string();
        assert!(err.contains("more than 16 bytes"), "{err}");
        assert!(err.contains(STDIN_OPT_IN), "{err}");
    }

    #[test]
    fn an_endless_producer_is_cut_off_at_the_limit() {
        // `std::io::repeat` never ends: the read stops one byte past the
        // limit rather than growing without bound.
        assert!(capture_stdin(std::io::repeat(b'y'), 1024).is_err());
    }

    #[test]
    fn a_regular_file_is_reread_from_its_offset_by_every_launch() {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"skip:task").unwrap();
        file.seek(SeekFrom::Start(5)).unwrap();
        let stdin = StepStdin::Rewound { file, from: 5 };
        assert_eq!(read_all(&stdin), b"task");
        assert_eq!(read_all(&stdin), b"task");
    }

    #[test]
    fn only_read_opts_a_pipe_in() {
        assert!(pipe_read_opted_in(Some("read")));
        assert!(pipe_read_opted_in(Some(" read\n")));
        for value in [None, Some(""), Some("1"), Some("null"), Some("READ")] {
            assert!(!pipe_read_opted_in(value), "{value:?}");
        }
    }

    #[test]
    fn a_signal_ends_the_wait() {
        let flag = AtomicBool::new(true);
        assert!(!sleep_unless(Duration::from_secs(3600), Some(&flag)));
        assert!(sleep_unless(Duration::ZERO, None));
    }
}
