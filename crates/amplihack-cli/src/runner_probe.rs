//! Bounded, read-only capability subprocess with owned process-group cleanup.
use anyhow::{Context, Result, ensure};
use std::{
    io::{self, Read},
    path::Path,
    process::{Child, Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
const LIMIT: usize = 65_536;

struct Probe {
    child: Child,
    stopped: bool,
}
impl Probe {
    fn stop(&mut self) -> Result<()> {
        if self.stopped {
            return Ok(());
        }
        // One cleanup budget, including the destructor safety path. Never retry a
        // failed reap with another deadline after reporting it to the caller.
        self.stopped = true;
        let deadline = Instant::now() + Duration::from_secs(1);
        // Each entry is a step name written here, followed by the operating
        // system's error where there is one (issue #2931). Nothing the child
        // wrote and no path goes in: the text is shown to the caller.
        let mut failures: Vec<String> = Vec::new();
        #[cfg(unix)]
        {
            let signal = libc::SIGKILL;
            #[cfg(test)]
            let signal = testing::termination_signal(signal);
            let result = unsafe { libc::kill(-(self.child.id() as i32), signal) };
            if result != 0 {
                let error = io::Error::last_os_error();
                if error.raw_os_error() != Some(libc::ESRCH) {
                    failures.push(format!("probe group cleanup failed: {error}"));
                }
            }
        }
        match self.cleanup_wait() {
            Ok(Some(_)) => {}
            Ok(None) => {
                if let Err(error) = self.cleanup_kill() {
                    failures.push(format!("probe termination failed: {error}"));
                }
            }
            Err(error) => {
                failures.push(format!("probe status cleanup failed: {error}"));
                if let Err(error) = self.cleanup_kill() {
                    failures.push(format!("probe termination failed: {error}"));
                }
            }
        }
        loop {
            match self.cleanup_wait() {
                Ok(Some(_)) => break,
                Err(error) => {
                    failures.push(format!("probe reap failed: {error}"));
                    break;
                }
                Ok(None) if Instant::now() >= deadline => {
                    failures.push("probe cleanup exceeded deadline".to_string());
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(5)),
            }
        }
        ensure!(failures.is_empty(), "{}", failures.join("; "));
        #[cfg(test)]
        testing::check()?;
        Ok(())
    }
    fn cleanup_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        #[cfg(all(test, unix))]
        testing::reap(self.child.id())?;
        self.child.try_wait()
    }
    fn cleanup_kill(&mut self) -> io::Result<()> {
        #[cfg(all(test, unix))]
        if testing::fault(testing::Fault::Termination) {
            return testing::failed_signal(self.child.id());
        }
        self.child.kill()
    }
}
impl Drop for Probe {
    fn drop(&mut self) {
        if let Err(error) = self.stop() {
            tracing::warn!(%error, "capability probe cleanup failed");
        }
    }
}
#[cfg(unix)]
#[path = "runner_probe/unix_pipe.rs"]
mod pipe;
#[cfg(windows)]
#[path = "runner_probe/windows_pipe.rs"]
mod pipe;
#[cfg(any(unix, windows))]
use pipe::Pipe;
/// When a capture stops waiting for a probe that has not ended.
#[derive(Clone, Copy)]
pub(crate) enum Until<'a> {
    /// Ten seconds after the probe started. The start-up freshness check
    /// uses it, where a runner that never answers must not hold every command.
    Deadline,
    /// Only when `stopped` returns true, for a caller that is itself stopped
    /// by an event (a signal, its parent's exit). Elapsed time never ends
    /// this wait, so a slow host cannot fail the probe (#3914): a recipe run
    /// waits for the runner's answer as it waits for the runner itself.
    Stopped(&'a dyn Fn() -> bool),
}
#[cfg(any(unix, windows))]
pub(crate) fn capture_until(binary: &Path, until: Until<'_>) -> Result<Output> {
    let mut command = Command::new(binary);
    command
        .arg("--capabilities")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut probe = Probe {
        child: command.spawn().context("capability probe spawn failed")?,
        stopped: false,
    };
    #[cfg(all(test, unix))]
    testing::record_child(probe.child.id());
    let result = (|| {
        let mut stdout = Pipe::new(probe.child.stdout.take().context("probe stdout missing")?)?;
        let mut stderr = Pipe::new(probe.child.stderr.take().context("probe stderr missing")?)?;
        let started = Instant::now();
        loop {
            stdout.drain()?;
            stderr.drain()?;
            if let Some(status) = probe
                .child
                .try_wait()
                .context("capability probe status failed")?
                && stdout.eof
                && stderr.eof
            {
                ensure!(
                    stdout.bytes.len() <= LIMIT && stderr.bytes.len() <= LIMIT,
                    "capability output exceeds bound"
                );
                return Ok(Output {
                    status,
                    stdout: stdout.bytes,
                    stderr: stderr.bytes,
                });
            }
            match until {
                Until::Deadline => ensure!(
                    elapsed(started) < Duration::from_secs(10),
                    "capability probe exceeded deadline"
                ),
                Until::Stopped(stopped) => {
                    ensure!(!stopped(), "capability probe stopped with its caller")
                }
            }
            thread::sleep(Duration::from_millis(10));
        }
    })();
    match (result, probe.stop()) {
        (Ok(output), Ok(())) => Ok(output),
        (Err(error), Ok(())) => Err(error),
        (Ok(_), Err(cleanup)) => Err(cleanup),
        (Err(error), Err(cleanup)) => Err(anyhow::anyhow!(
            "{error:#}; capability cleanup failed: {cleanup:#}"
        )),
    }
}
/// Reject platforms without a bounded pipe mechanism before starting a child.
#[cfg(not(any(unix, windows)))]
pub(crate) fn capture_until(_binary: &Path, _until: Until<'_>) -> Result<Output> {
    anyhow::bail!("bounded capability capture is unsupported on this platform")
}
/// The time since `started`, as the deadline sees it. Tests may add to it
/// to show which waits read the clock: in-process through
/// [`testing::with_elapsed_skew`], and in the `test-support` build of the
/// binary through `AMPLIHACK_TEST_PROBE_CLOCK_SKEW_SECS`. Release builds
/// read neither.
#[cfg(any(unix, windows))]
fn elapsed(started: Instant) -> Duration {
    let elapsed = started.elapsed();
    #[cfg(test)]
    let elapsed = elapsed + testing::elapsed_skew();
    #[cfg(feature = "test-support")]
    let elapsed = elapsed
        + std::env::var(CLOCK_SKEW_ENV)
            .ok()
            .and_then(|secs| secs.parse().ok())
            .map_or(Duration::ZERO, Duration::from_secs);
    elapsed
}
/// Whole seconds the `test-support` build adds to every elapsed time the
/// probe's deadline reads (issue #3914).
#[cfg(all(any(unix, windows), feature = "test-support"))]
const CLOCK_SKEW_ENV: &str = "AMPLIHACK_TEST_PROBE_CLOCK_SKEW_SECS";

#[cfg(test)]
#[path = "runner_probe/testing.rs"]
pub(crate) mod testing;
