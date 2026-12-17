//! Issue #3819: the two pipes of a headless Gemini child, read on threads
//! and, once Gemini has exited, waited on for a bounded time.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// The most stdout held to be read as JSON. Past it, the output is passed on
/// as it came and no usage is recorded.
pub(crate) const MAX_STDOUT: usize = 64 * 1024 * 1024;

/// The stderr tail kept to find Gemini's error report in.
const MAX_STDERR_TAIL: usize = 64 * 1024;

/// How long, after Gemini exits, its pipes are read before the launch goes
/// on without their end. A process Gemini started that inherited a pipe
/// (a backgrounded command, a stdio MCP server that outlives it) keeps the
/// write end open, so EOF may never come. Gemini writes its JSON result
/// before it exits, so what was read by then is the whole result.
pub(crate) const PIPE_GRACE: Duration = Duration::from_secs(5);

/// What one pipe's reader has gathered so far.
#[derive(Debug, Default)]
struct Gathered {
    /// Stdout held whole, or stderr's tail.
    bytes: Vec<u8>,
    /// Stdout outgrew [`MAX_STDOUT`] and is being passed on as it comes.
    overflowed: bool,
    /// The read failed before any byte arrived.
    failed: bool,
    /// The pipe reached EOF or an error.
    done: bool,
    /// The launch stopped waiting; later bytes are dropped.
    abandoned: bool,
}

/// One pipe's reader thread and what it has gathered.
struct Pipe {
    state: Arc<(Mutex<Gathered>, Condvar)>,
}

impl Pipe {
    fn start<R: Read + Send + 'static>(
        pipe: R,
        read: impl FnOnce(R, &(Mutex<Gathered>, Condvar)) + Send + 'static,
    ) -> Self {
        let state = Arc::new((Mutex::new(Gathered::default()), Condvar::new()));
        let shared = Arc::clone(&state);
        std::thread::spawn(move || {
            read(pipe, &shared);
            let (lock, ready) = &*shared;
            if let Ok(mut gathered) = lock.lock() {
                gathered.done = true;
            }
            ready.notify_all();
        });
        Self { state }
    }

    /// Wait until EOF or `deadline`, then take what was gathered. `false`
    /// in the second place means the pipe was still open at the deadline.
    fn take(&self, deadline: Instant) -> (Gathered, bool) {
        let (lock, ready) = &*self.state;
        let Ok(mut gathered) = lock.lock() else {
            return (Gathered::default(), false);
        };
        while !gathered.done {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            gathered = match ready.wait_timeout(gathered, left) {
                Ok((guard, _)) => guard,
                Err(_) => return (Gathered::default(), false),
            };
        }
        let closed = gathered.done;
        gathered.abandoned = true;
        let taken = Gathered {
            bytes: std::mem::take(&mut gathered.bytes),
            overflowed: gathered.overflowed,
            failed: gathered.failed,
            done: closed,
            abandoned: false,
        };
        (taken, closed)
    }
}

/// What a headless Gemini child's stdout came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stdout {
    /// The whole stdout, or all of it read before the grace ran out.
    Held(Vec<u8>),
    /// Stdout outgrew [`MAX_STDOUT`] and was passed on as it came.
    PassedOn,
    /// No stdout pipe, or it could not be read.
    Unread,
}

/// What [`Reader::gather`] collected once the child exited.
#[derive(Debug)]
pub(crate) struct Collected {
    pub(crate) stdout: Stdout,
    pub(crate) stderr_tail: Vec<u8>,
    /// The pipes still open when the grace ran out, by name.
    pub(crate) still_open: Vec<&'static str>,
}

/// The readers of a headless Gemini child's two pipes.
pub(crate) struct Reader {
    stdout: Option<Pipe>,
    stderr: Option<Pipe>,
}

impl Reader {
    /// Start reading the child's stdout (held whole, up to [`MAX_STDOUT`])
    /// and its stderr (passed on line by line, its tail kept).
    pub(crate) fn start(
        stdout: Option<std::process::ChildStdout>,
        stderr: Option<std::process::ChildStderr>,
    ) -> Self {
        Self {
            stdout: stdout.map(|pipe| Pipe::start(pipe, hold_stdout)),
            stderr: stderr.map(|pipe| Pipe::start(pipe, pass_stderr)),
        }
    }

    /// After the child has exited: wait up to `grace` for both pipes to
    /// close, and take what they gave.
    pub(crate) fn gather(self, grace: Duration) -> Collected {
        let deadline = Instant::now() + grace;
        let mut still_open = Vec::new();
        let stderr_tail = match &self.stderr {
            Some(pipe) => {
                let (gathered, closed) = pipe.take(deadline);
                if !closed {
                    still_open.push("stderr");
                }
                gathered.bytes
            }
            None => Vec::new(),
        };
        let stdout = match &self.stdout {
            Some(pipe) => {
                let (gathered, closed) = pipe.take(deadline);
                if !closed {
                    still_open.push("stdout");
                }
                if gathered.overflowed {
                    Stdout::PassedOn
                } else if gathered.failed {
                    Stdout::Unread
                } else {
                    Stdout::Held(gathered.bytes)
                }
            }
            None => Stdout::Unread,
        };
        Collected {
            stdout,
            stderr_tail,
            still_open,
        }
    }
}

/// Hold the whole stdout, or pass it on as it comes once it outgrows
/// [`MAX_STDOUT`].
fn hold_stdout(mut pipe: impl Read, state: &(Mutex<Gathered>, Condvar)) {
    let (lock, _) = state;
    let mut chunk = vec![0u8; 64 * 1024];
    loop {
        let n = match pipe.read(&mut chunk) {
            Ok(0) => return,
            Ok(n) => n,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                if let Ok(mut gathered) = lock.lock()
                    && gathered.bytes.is_empty()
                    && !gathered.overflowed
                {
                    gathered.failed = true;
                }
                return;
            }
        };
        let Ok(mut gathered) = lock.lock() else {
            return;
        };
        if gathered.abandoned {
            return;
        }
        if !gathered.overflowed && gathered.bytes.len() + n <= MAX_STDOUT {
            gathered.bytes.extend_from_slice(&chunk[..n]);
            continue;
        }
        let mut out = std::io::stdout().lock();
        if !gathered.overflowed {
            gathered.overflowed = true;
            let held = std::mem::take(&mut gathered.bytes);
            let _ = out.write_all(&held);
        }
        let _ = out.write_all(&chunk[..n]);
        let _ = out.flush();
    }
}

/// Pass every stderr line on as it arrives and keep the last
/// [`MAX_STDERR_TAIL`] bytes.
fn pass_stderr(pipe: impl Read, state: &(Mutex<Gathered>, Condvar)) {
    let (lock, _) = state;
    let mut reader = BufReader::new(pipe);
    let mut line = Vec::new();
    loop {
        line.clear();
        match reader.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                let mut err = std::io::stderr().lock();
                let _ = err.write_all(&line);
                let _ = err.flush();
                drop(err);
                let Ok(mut gathered) = lock.lock() else { break };
                if gathered.abandoned {
                    break;
                }
                let tail = &mut gathered.bytes;
                tail.extend_from_slice(&line);
                if tail.len() > MAX_STDERR_TAIL {
                    let cut = tail.len() - MAX_STDERR_TAIL;
                    tail.drain(..cut);
                }
            }
        }
    }
}
