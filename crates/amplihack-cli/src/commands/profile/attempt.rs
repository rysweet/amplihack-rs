//! One supervised attempt of a nested `-p` launch, shared by the auto-switch
//! rerun supervisor (#1569) and the usage-limit wait (#1618).
//!
//! An attempt runs the same amplihack command line as a child with
//! `AMPLIHACK_AUTO_SWITCH_SUPERVISED=1` and the stdin `RerunStdin` gives it,
//! streams its stderr while keeping the last 64 KiB, and buffers its stdout
//! in a private file that is printed only for the final attempt.

use super::PROFILE_ENV;
use super::auto_switch::SUPERVISED_ENV;
use super::fsx;
use super::harness_overflow::form::Launch;
use super::limit_wait::plan::{self, WaitFor};
use super::limit_wait::scratch::RerunStdin;
use super::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::{self, LimitKind, LimitModel};
use crate::commands::recipe::run::{FailureClass, classify_failure_text};
use crate::commands::turned_away;
use anyhow::{Context, Result};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

const TAIL: usize = 64 * 1024;

/// Whether the client's last stderr line so far is unterminated.
static LINE_OPEN: AtomicBool = AtomicBool::new(false);

/// Ends that line, so a line written next starts a line of its own (issue
/// #4219). Called only where amplihack writes one: with nothing to write, the
/// client's bytes are passed on as they are.
pub(crate) fn end_client_line() {
    if LINE_OPEN.swap(false, Ordering::Relaxed) {
        eprintln!();
    }
}

pub(crate) struct Attempt {
    code: i32,
    signalled: bool,
    /// The attempt's own launcher confirmed that it turned the launch away.
    refused: bool,
    stderr_head: Vec<u8>,
    stderr_tail: Vec<u8>,
    stdout: fs::File,
    stdout_path: PathBuf,
}

impl Attempt {
    /// Prints the buffered stdout and returns the exit code, or `code` when
    /// given.
    pub(crate) fn finish(self, code: Option<i32>) -> Result<Option<i32>> {
        let mut out = self.stdout;
        out.seek(SeekFrom::Start(0))?;
        let mut stdout = std::io::stdout().lock();
        std::io::copy(&mut out, &mut stdout)?;
        stdout.flush()?;
        drop(out);
        let _ = fs::remove_file(&self.stdout_path);
        Ok(Some(code.unwrap_or(self.code)))
    }

    /// Prints `out` in place of the buffered stdout and returns the exit
    /// code, or `code` when given: an overflow attempt's result is its final
    /// message, as the recipe runner reads a Codex step's (issue #1621).
    pub(crate) fn finish_with(self, out: &[u8], code: Option<i32>) -> Result<Option<i32>> {
        let mut stdout = std::io::stdout().lock();
        stdout.write_all(out)?;
        stdout.flush()?;
        let own = self.code;
        self.discard();
        Ok(Some(code.unwrap_or(own)))
    }

    /// Whether the attempt was stopped by a signal.
    pub(crate) fn signalled(&self) -> bool {
        self.signalled
    }

    /// Whether the attempt exited 0 on its own.
    pub(crate) fn succeeded(&self) -> bool {
        !self.signalled && self.code == 0
    }

    /// Whether the attempt's own launcher ended it as turned away. A client
    /// that exits with that status by itself does not count.
    pub(crate) fn turned_away(&self) -> bool {
        self.refused && !self.signalled && self.code == turned_away::TURNED_AWAY_EXIT
    }

    /// The first and the last 64 KiB of the attempt's stderr.
    pub(crate) fn stderr(&self) -> (&[u8], &[u8]) {
        (&self.stderr_head, &self.stderr_tail)
    }

    /// Drops the buffered stdout of an attempt that is run again.
    pub(crate) fn discard(self) {
        drop(self.stdout);
        let _ = fs::remove_file(&self.stdout_path);
    }
}

/// Stop signals, caught once for the whole supervised run. signal-hook does
/// not restore the default action on unregister, so handlers registered per
/// attempt would leave the supervisor deaf between attempts.
pub(crate) struct Signals {
    term: Arc<AtomicBool>,
    hup: Arc<AtomicBool>,
    /// SIGINT reaches the attempt through the terminal; catching it here
    /// keeps the supervisor alive to pass the attempt's output back.
    int: Arc<AtomicBool>,
    /// The last stop signal seen, or 0.
    seen: AtomicI32,
    /// The read end of a socket each stop signal writes a byte to, so a
    /// usage-limit wait blocked on file events wakes on a stop signal at
    /// once (`limit_wait::wake`). Made here, with the flags, so that every
    /// wait has one: a supervisor that cannot make it cannot catch stop
    /// signals, and stands down as it does when the flags cannot be
    /// registered.
    interrupt: UnixStream,
    ids: Vec<signal_hook::SigId>,
}

impl Signals {
    pub(crate) fn register() -> std::io::Result<Self> {
        let (interrupt, write) = UnixStream::pair()?;
        interrupt.set_nonblocking(true)?;
        write.set_nonblocking(true)?;
        let mut s = Self {
            term: Arc::new(AtomicBool::new(false)),
            hup: Arc::new(AtomicBool::new(false)),
            int: Arc::new(AtomicBool::new(false)),
            seen: AtomicI32::new(0),
            interrupt,
            ids: Vec::new(),
        };
        // The flags are registered before the socket's writers, so that by
        // the time a wait woken by the byte checks its flags, the signal's
        // flag is set: signal-hook runs a signal's actions in the order they
        // were registered. A failure part way drops `s`, which unregisters
        // whatever was registered.
        for (sig, flag) in [
            (libc::SIGTERM, Arc::clone(&s.term)),
            (libc::SIGHUP, Arc::clone(&s.hup)),
            (libc::SIGINT, Arc::clone(&s.int)),
        ] {
            s.ids.push(signal_hook::flag::register(sig, flag)?);
        }
        for sig in [libc::SIGTERM, libc::SIGHUP, libc::SIGINT] {
            let w = write.try_clone()?;
            s.ids.push(signal_hook::low_level::pipe::register(sig, w)?);
        }
        Ok(s)
    }

    /// The socket a stop signal makes readable (see the field).
    pub(crate) fn interrupt(&self) -> &UnixStream {
        &self.interrupt
    }

    /// Passes SIGTERM and SIGHUP on to `pid` and remembers every stop signal.
    fn forward(&self, pid: libc::pid_t) {
        for (flag, sig) in [(&self.term, libc::SIGTERM), (&self.hup, libc::SIGHUP)] {
            if flag.swap(false, Ordering::Relaxed) {
                self.seen.store(sig, Ordering::Relaxed);
                // SAFETY: plain kill(2) on our own child's pid.
                unsafe { libc::kill(pid, sig) };
            }
        }
        if self.int.swap(false, Ordering::Relaxed) {
            self.seen.store(libc::SIGINT, Ordering::Relaxed);
        }
    }

    /// The last stop signal received so far, including any not yet forwarded.
    /// No attempt is running here, so nothing is forwarded.
    pub(crate) fn received(&self) -> Option<i32> {
        for (flag, sig) in [
            (&self.term, libc::SIGTERM),
            (&self.hup, libc::SIGHUP),
            (&self.int, libc::SIGINT),
        ] {
            if flag.swap(false, Ordering::Relaxed) {
                self.seen.store(sig, Ordering::Relaxed);
            }
        }
        match self.seen.load(Ordering::Relaxed) {
            0 => None,
            sig => Some(sig),
        }
    }
}

impl Drop for Signals {
    fn drop(&mut self) {
        for id in self.ids.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

/// Debug-only seam for issue #2816: `AMPLIHACK_TEST_FAIL_ATTEMPT=<n>` makes
/// attempt `n` fail to start, as a replaced binary, `EMFILE` or a refused
/// output buffer would. The supervisor's answer to a first attempt that
/// never started is to stand down and let a plain launch follow, and the
/// only way to exercise that from the outside is to make one fail on
/// demand.
///
/// Compiled out of release builds, as the usage-limit wait's test clock is,
/// so no installed binary reads this variable.
#[cfg(debug_assertions)]
fn forced_attempt_failure(n: u32) -> Option<std::io::Error> {
    let want: u32 = std::env::var("AMPLIHACK_TEST_FAIL_ATTEMPT")
        .ok()?
        .trim()
        .parse()
        .ok()?;
    (want == n)
        .then(|| std::io::Error::other(format!("AMPLIHACK_TEST_FAIL_ATTEMPT refused attempt {n}")))
}

#[cfg(not(debug_assertions))]
fn forced_attempt_failure(_n: u32) -> Option<std::io::Error> {
    None
}

/// What an attempt runs.
pub(crate) enum Program<'a> {
    /// The step's own command line. `env` is a profile to switch to and its
    /// directory; `None` keeps the inherited environment.
    Step {
        args: &'a [std::ffi::OsString],
        env: Option<(&'a ProfileName, &'a Path)>,
    },
    /// The step on an overflow harness (issue #1621): its own command line
    /// and a prefix to its prompt, under that harness's agent-binary
    /// setting and with no Claude profile.
    Overflow(&'a Launch),
    /// A Codex step under the account `home` (issue #2005). A `resumed` one
    /// goes on with its conversation, so it reads [`GO_ON`] and not the
    /// step's prompt, which the conversation holds.
    Codex {
        args: &'a [std::ffi::OsString],
        home: &'a Path,
        resumed: bool,
    },
}

/// What a resumed Codex step is told.
const GO_ON: &str =
    "The last turn was cut off. Go on with the task from where it stopped and finish it.\n";

/// Runs attempt `n` of `program`.
///
/// `stdin` is the step's stdin policy rather than a ready-made `Stdio`
/// because the two are not one step (issue #2816): this asks it for the
/// attempt's stdin, and tells it when the child that is to read it exists.
/// A captured prompt starts copying the caller's pipe only on that second
/// call, so an attempt that never starts leaves fd 0 untouched for the
/// plain launch that follows, and a write that fails on the attempt's end
/// of the pipe always means a step that stopped reading.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_attempt_with_recovery(
    exe: &Path,
    program: Program<'_>,
    rerun_dir: &Path,
    stdin: &mut RerunStdin,
    n: u32,
    signals: &Signals,
    recovery: Option<&recipe_runner_rs::recovery::ipc::Client>,
) -> Result<Attempt> {
    if let Some(e) = forced_attempt_failure(n) {
        // Before the output buffer is opened, which is where a real
        // refusal of this shape lands first.
        return Err(e).context("failed to start the supervised launch");
    }
    let stdout_path = rerun_dir.join(format!("{}-{n}.out", std::process::id()));
    let mut opts = fs::OpenOptions::new();
    opts.read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    let stdout = opts.open(&stdout_path)?;
    let record = rerun_dir.join(format!("{}-{n}.refused", std::process::id()));
    let _ = fs::remove_file(&record);
    let mut cmd = Command::new(exe);
    turned_away::name_record(&mut cmd, &record);
    // A later attempt can fail to find its program, but the step has
    // already run. Overflow also handles refusals itself, even on attempt 1.
    if n > 1 || matches!(program, Program::Overflow(_)) {
        turned_away::silence(&mut cmd);
    }
    if let Some(client) = recovery {
        cmd.env(
            recipe_runner_rs::recovery::ipc::ATTACHMENT_ENV,
            client.environment()?,
        );
    }
    let input = match &program {
        Program::Step { .. } => stdin.for_attempt(n),
        Program::Overflow(launch) => stdin.for_attempt_prefixed(n, launch.prefix.clone()),
        Program::Codex { resumed: true, .. } => go_on(),
        Program::Codex { .. } => stdin.for_attempt(n),
    };
    let spawned = input.and_then(|input| {
        cmd.env(SUPERVISED_ENV, "1")
            .stdin(input)
            .stdout(stdout.try_clone()?)
            .stderr(Stdio::piped());
        match program {
            Program::Step { args, env } => {
                cmd.args(args);
                if let Some((profile, dir)) = env {
                    cmd.env(PROFILE_ENV, profile.as_str())
                        .env("CLAUDE_CONFIG_DIR", dir);
                }
            }
            Program::Overflow(launch) => {
                use amplihack_utils::agent_binary::{BINARY_ENV, SOURCE_ENV, session_tag};
                let harness = launch.harness.as_str();
                cmd.args(&launch.args)
                    .env(BINARY_ENV, harness)
                    .env(SOURCE_ENV, session_tag(harness))
                    .env_remove(PROFILE_ENV)
                    .env_remove("CLAUDE_CONFIG_DIR");
            }
            Program::Codex { args, home, .. } => {
                cmd.args(args).env("CODEX_HOME", home);
            }
        }
        cmd.spawn()
    });
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            drop(stdout);
            let _ = fs::remove_file(&stdout_path);
            return Err(e).context("failed to start the supervised launch");
        }
    };
    // The child holds the far end of a captured prompt's pipe, so the copy
    // off this process's stdin may begin (issue #2816). Nothing before this
    // point has read a byte of it.
    stdin.attempt_started();
    let mut pipe = child.stderr.take().context("no stderr pipe")?;
    let reader = std::thread::spawn(move || {
        let (mut head, mut tail) = (Vec::new(), Vec::new());
        let mut buf = [0u8; 8192];
        let mut err = std::io::stderr();
        let mut first = true;
        while let Ok(k) = pipe.read(&mut buf) {
            if k == 0 {
                break;
            }
            // The attempt is an amplihack launch, which writes a line of its
            // own (the NODE_OPTIONS one) before its client starts, so the
            // first byte follows an open line as amplihack's (issue #4247).
            if std::mem::take(&mut first) {
                end_client_line();
            }
            let _ = err.write_all(&buf[..k]);
            head.extend_from_slice(&buf[..k.min(TAIL - head.len())]);
            tail.extend_from_slice(&buf[..k]);
            // Trim only once the buffer doubles, so each byte is moved at
            // most once instead of 64 KiB being shifted on every read.
            if tail.len() > 2 * TAIL {
                tail.drain(..tail.len() - TAIL);
            }
        }
        if tail.len() > TAIL {
            tail.drain(..tail.len() - TAIL);
        }
        (head, tail)
    });

    let status = loop {
        signals.forward(child.id() as libc::pid_t);
        if let Some(s) = child.try_wait()? {
            break s;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let (stderr_head, stderr_tail) = reader.join().unwrap_or_else(|_| {
        eprintln!("amplihack: this step's stderr reader thread panicked");
        (Vec::new(), Vec::new())
    });
    // An attempt that wrote nothing leaves the line as it was.
    if let Some(last) = stderr_tail.last() {
        LINE_OPEN.store(*last != b'\n', Ordering::Relaxed);
    }
    use std::os::unix::process::ExitStatusExt;
    let (code, signalled) = match (status.code(), status.signal()) {
        (Some(c), _) => (c, false),
        (None, Some(sig)) => (128 + sig, true),
        (None, None) => (1, true),
    };
    let refused = fs::remove_file(&record).is_ok();
    Ok(Attempt {
        code,
        signalled,
        refused,
        stderr_head,
        stderr_tail,
        stdout,
        stdout_path,
    })
}

/// A stdin that holds [`GO_ON`].
fn go_on() -> std::io::Result<Stdio> {
    let (read, mut write) = std::io::pipe()?;
    write.write_all(GO_ON.as_bytes())?;
    Ok(read.into())
}

/// What an attempt that hit its usage limit said about it.
pub(crate) struct Limited {
    /// For the auto-switch ledger: the stated reset or five hours from now.
    pub(crate) ledger_reset: i64,
    /// Whether, and until when, the usage-limit wait may wait, on any login
    /// (issue #3997: a credit login's spend limit takes the same wait).
    pub(crate) wait: WaitFor,
    /// What the limit says for the rotator (issues #2911, #2909, #3997):
    /// the kind of limit, and the reset the message stated, handed to
    /// `rotate::step_block::note_limit`. `None` only when the output
    /// carried no limit message at all.
    pub(crate) block: Option<(LimitKind, Option<i64>)>,
    /// Issue #3702: the usage window whose reset a spend-limit message
    /// states ([`limit_patterns::spend_window`]). On a plan login the event
    /// then names that window; on a credit login it stays a spend limit.
    pub(crate) window: Option<LimitKind>,
    /// Issue #3537: the one model whose limit the message states, such as the
    /// Fable limit. Such a limit is no event for the whole login.
    pub(crate) model: Option<LimitModel>,
}

/// A failed attempt's output, read once (issue #2857): the stderr tail it
/// streamed and the last 64 KiB of its buffered stdout.
///
/// Both limit readings ([`Output::usage_limited`] for the usage-limit
/// message, [`Output::rate_limited`] for the 429 envelope) are taken from
/// the same bytes, so the two can never answer about different output. Empty
/// for an attempt that succeeded or was signalled, which is how both keep
/// their "no need to read the output" shortcut. The bytes are matched and
/// dropped: never stored, logged or printed.
pub(crate) struct Output {
    /// The attempt failed on its own, so its output is worth reading.
    failed: bool,
    stderr: Vec<u8>,
    stdout: Vec<u8>,
}

impl Attempt {
    /// Whether a signal ended this attempt or its client. A launcher whose
    /// client died by a signal exits with `128` plus the signal.
    pub(crate) fn stopped_by_signal(&self) -> bool {
        self.signalled || self.code > 128
    }

    /// This attempt's output for the limit readings, read through its own
    /// file handle rather than by reopening its path.
    pub(crate) fn output(&self) -> Output {
        if self.signalled || self.code == 0 {
            return Output {
                failed: false,
                stderr: Vec::new(),
                stdout: Vec::new(),
            };
        }
        let stdout = tail(&self.stdout).unwrap_or_else(|e| {
            eprintln!("amplihack: could not read this step's buffered output: {e}");
            Vec::new()
        });
        Output {
            failed: true,
            stderr: self.stderr_tail.clone(),
            stdout,
        }
    }
}

impl Output {
    /// A failed attempt's output carrying `stderr`, for tests outside this
    /// module that read a limit from a harness message (issue #3755).
    #[cfg(test)]
    pub(crate) fn failed_with(stderr: &str) -> Output {
        Output {
            failed: true,
            stderr: stderr.as_bytes().to_vec(),
            stdout: Vec::new(),
        }
    }

    /// Whether this output carries a harness 429 envelope at the position
    /// [`limit_patterns::rate_limit`] reads one at (issue #2857). An attempt
    /// that succeeded or was signalled never does.
    pub(crate) fn rate_limited(&self) -> bool {
        self.failed && limit_patterns::rate_limit(&self.stderr, &self.stdout)
    }

    /// The runner's classifier on a failed attempt's output; `None` for an
    /// attempt that succeeded or was signalled. A work verdict stands whatever
    /// refusal is printed beside it (issue #4219).
    pub(crate) fn failure_class(&self) -> Option<FailureClass> {
        self.failed
            .then(|| classify_failure_text(&joined(&self.stderr, &self.stdout)).0)
    }

    /// Whether this output is the harness's own report that it rejected the
    /// login (issue #1621): a failed attempt with a [`login_line`] where a
    /// usage-limit message is read ([`limit_patterns::positioned`]), on a
    /// line of the stderr tail or as the last non-empty line of the stdout
    /// tail.
    ///
    /// The position and the shape are the guard. In `-p` mode stdout is the
    /// model's answer, and a step answered by a rejected login is run again
    /// from the start on another harness, repeating whatever it already did.
    /// So a step that works on login code, or quotes such an error part way
    /// through its answer, and then fails for its own reasons, is not read
    /// as a rejected login. The bytes are matched and dropped.
    pub(crate) fn login_rejected(&self) -> bool {
        if !self.failed {
            return false;
        }
        let err = String::from_utf8_lossy(&self.stderr);
        let out = String::from_utf8_lossy(&self.stdout);
        limit_patterns::positioned(&err, &out, login_line).is_some()
    }

    /// `Some` when this output is a usage limit. `now` is the wait's clock.
    pub(crate) fn usage_limited(&self, now: i64) -> Option<Limited> {
        if !self.failed {
            return None; // no need to read the output
        }
        let (err, out) = (&self.stderr, &self.stdout);
        let text = joined(err, out);
        let ledger_reset = classified_reset(&text, err, out, fsx::now())?;
        let message = limit_patterns::limit_message(err, out, now);
        let model = limit_patterns::limit_model(err, out);
        Some(Limited {
            ledger_reset,
            wait: plan::wait_for_message(message, now),
            block: message.map(|m| (m.kind, m.reset)),
            window: limit_patterns::spend_window(err, out),
            model,
        })
    }
}

/// Whether `line`, one trimmed line, has the shape of a harness's own report
/// of a rejected login (issue #1621). Matched without regard to case, in one
/// of two shapes:
///
/// - after at most one log-level prefix such as Codex's `ERROR: `, the line
///   opens with one of the [`NOT_LOGGED_IN`] phrases, and what follows the
///   phrase is nothing or punctuation: `Not logged in · Please run /login`,
///   `OAuth token has expired. Run /login to sign in again.`;
/// - the line carries Claude's middle dot and ends with `run /login`, as
///   Claude's API errors do: `Error: Invalid API key · Please run /login`,
///   `API Error: 401 {…"authentication_error"…} · Please run /login`.
///
/// A sentence with a phrase part way through it ("a user who is not logged
/// in is sent to the sign-in page") is neither, and nor is one that goes on
/// from the phrase in words ("Not logged in users are redirected").
///
/// [`NOT_LOGGED_IN`]: super::usage_parse::NOT_LOGGED_IN
fn login_line(line: &str) -> bool {
    let lower = limit_patterns::without_log_level(line).to_lowercase();
    let opens = super::usage_parse::NOT_LOGGED_IN.iter().any(|phrase| {
        lower.strip_prefix(phrase).is_some_and(|rest| {
            rest.trim_start()
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric())
        })
    });
    opens || (lower.contains('\u{b7}') && lower.trim_end().ends_with("run /login"))
}

/// Issue #1700: when a failed attempt ran on an API-key profile (`profile`,
/// else the inherited `AMPLIHACK_CLAUDE_PROFILE`, else `~/.claude` holding
/// a login without OAuth) and its output says the key is out of funds,
/// revoked or rate-limited, hands that to the next rotate cycle under
/// `root` (else the resolved profile root) as a one-time event on the
/// API-key profile, with one line (issue #3997). The output
/// is matched and dropped: never stored, logged or printed. A subscription
/// attempt is never read here, since `authentication_error` there means
/// "not logged in".
pub(crate) fn note_key_error(
    attempt: &Attempt,
    profile: Option<&ProfileName>,
    root: Option<&Path>,
) {
    use super::kind::{Ctx, Kind};
    use super::rotate::identify::{LoginKind, login_kind};
    if attempt.signalled || attempt.code == 0 {
        return;
    }
    let Some(root) = root
        .map(Path::to_path_buf)
        .or_else(amplihack_utils::rotator_status::resolve_root)
    else {
        return;
    };
    let store = super::store::ProfileStore::new(root);
    let home = super::usage_cmd::home_dir();
    let named = profile.cloned().or_else(|| {
        std::env::var(PROFILE_ENV)
            .ok()
            .and_then(|v| ProfileName::parse(&v).ok())
    });
    let platform = match &named {
        Some(p) => Ctx::load(&store, home.as_deref()).kind(&store, p) == Kind::Platform,
        None => home.as_deref().is_some_and(|h| {
            login_kind(&h.join(".claude").join(super::auto_switch::CREDS)) == LoginKind::NoOAuth
        }),
    };
    if !platform {
        return;
    }
    let found = super::usage_parse::classify_key_error(&key_error_text(attempt));
    let Some((reason, retry_after)) = found else {
        return;
    };
    let now = fsx::now();
    let until = retry_after.and_then(|s| now.checked_add(s));
    let note = super::rotate::step_block::note_key_limit;
    // It writes a line on every path.
    end_client_line();
    note(store.root(), named.as_ref(), now, until, reason);
}

/// An attempt hit its usage limit only when its launcher was not killed by a signal,
/// exited non-zero, and the recipe runner's classifier calls its stderr tail
/// followed by its stdout tail `UsageLimit`. Work and environmental markers
/// outrank a usage limit there, so a real failure that also mentions one is
/// not rerun. Returns the reset time to record. `usage_limited` is the
/// production path; this is its test entry point.
#[cfg(test)]
pub fn limit_reset(
    signalled: bool,
    code: i32,
    stderr: &[u8],
    stdout: &[u8],
    now: i64,
) -> Option<i64> {
    if signalled || code == 0 {
        return None;
    }
    classified_reset(&joined(stderr, stdout), stderr, stdout, now)
}

/// The text checked for an API-key error: the stderr tail, or the stdout
/// tail when stderr is empty. Claude reports API errors on stderr, while
/// stdout carries model output that may quote such an error, so stdout is
/// read only when stderr says nothing.
fn key_error_text(attempt: &Attempt) -> String {
    key_error_source(&attempt.stderr_tail, || {
        tail(&attempt.stdout).unwrap_or_else(|e| {
            end_client_line();
            eprintln!(
                "amplihack: could not read this step's buffered output: {}",
                e.kind()
            );
            Vec::new()
        })
    })
}

/// [`key_error_text`] without the process: `stderr`, or the output of
/// `stdout` (called only when `stderr` is blank).
pub(crate) fn key_error_source(stderr: &[u8], stdout: impl FnOnce() -> Vec<u8>) -> String {
    let err = String::from_utf8_lossy(stderr);
    if !err.trim().is_empty() {
        return err.into_owned();
    }
    String::from_utf8_lossy(&stdout()).into_owned()
}

/// The stderr tail followed by the stdout tail, as the classifier reads it.
fn joined(stderr: &[u8], stdout: &[u8]) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(stderr),
        String::from_utf8_lossy(stdout)
    )
}

/// The reset to record when `text`, built by `joined`, is a usage limit.
fn classified_reset(text: &str, stderr: &[u8], stdout: &[u8], now: i64) -> Option<i64> {
    (classify_failure_text(text).0 == FailureClass::UsageLimit)
        .then(|| super::auto_switch::reset_or_default(stderr, stdout, now))
}

/// The last 64 KiB of the buffered stdout, read through the attempt's own
/// handle rather than by reopening its path.
fn tail(file: &fs::File) -> std::io::Result<Vec<u8>> {
    let mut f = file.try_clone()?;
    let len = f.metadata()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAIL as u64)))?;
    fsx::read_bounded(f, TAIL as u64)
}

#[cfg(test)]
#[path = "tests_limited_spend_reset.rs"]
mod tests_limited_spend_reset;

#[cfg(test)]
#[path = "tests_login_rejected.rs"]
mod tests_login_rejected;
