//! The order in which one row is read (issue #1844): a fresh passive
//! reading, then the login's cached reading (issue #3726), then the direct
//! read, then the `claude` fallback, as
//! `AMPLIHACK_PROFILE_USAGE_PROBE` and the overflow marks decide. Shared by
//! `profile usage` and the rotator.
//!
//! | Mode / profile | Steps | Fallback mode |
//! |---|---|---|
//! | `auto` / `text` | fallback only | as named |
//! | overflow, not `direct` | fallback only | `text` |
//! | overflow, `direct` | none: error `direct read: overflow needs /usage` | - |
//! | unset | passive, direct, fallback | `auto`; `text` when credits are on and no window is read |
//! | `direct` | passive, direct; a failure is an error row, or a not-signed-in row | - |
//!
//! Issue #2271: in `unset` and `direct`, a direct read that finds no login
//! to use is final ([`not_signed_in`]): `no oauth token`, `no refresh token`,
//! and on Linux `no credentials file`. Issue #3854: so are `sign-in ended`
//! (an expired token whose refresh token is past its recorded
//! `refreshTokenExpiresAt`) and a refresh the token server rejected with 400
//! or 401 for an expired access token or one the endpoint refused, unless
//! the login file holds a different access token by then. A rejected
//! refresh of an access token that has not expired reads usage with it.
//!
//! Issue #3854: in every mode, no fallback runs for a login whose refresh
//! token is past that time while `claude` would have to refresh it
//! ([`ended_refresh_row`]). An expired access token gives
//! `not signed in (sign-in ended)`. One within `REFRESH_MARGIN_SECS` of
//! expiry (the window in which `claude` would refresh it), or one the usage
//! endpoint refused with `401`, still may work, so the row is a plain
//! direct error and not `not_logged_in`: the direct read's own failure, or
//! `sign-in ending` when no direct read ran. An access token with longer to
//! run reads as before in every mode, through the direct read or `claude`,
//! since neither refreshes it. The row is `not_logged_in` from the
//! direct read, shown as `not signed in (<reason>)`, and no `claude` is
//! looked up or started; `claude` would find the same empty login. An HTTP 429
//! skips `/usage`. Without a usable server deadline the ordered mode can
//! still try the `get_usage` control request once. A future deadline from
//! the server also suppresses that request for the same login, including in
//! explicit fallback modes.
//!
//! Issue #1856: a direct read with usage credits on and a readable window
//! is a `direct` row with the direct windows, the redacted `extra_usage`
//! shape and spend [`Spend::NotProbed`]. `profile usage --spend` then runs
//! a spend-only `/usage` probe for it under the normal per-probe timeout;
//! the default run and the rotator do not. The spend column:
//!
//! | Row | Spend |
//! |---|---|
//! | passive, direct with credits off, accepted `get_usage` answer, API key | `n/a` |
//! | `/usage` text with a usage reading | `ok`, or `limit_reached` on a spend limit |
//! | `/usage` text with no usage reading, a failed probe, an error row | `unknown` |
//! | direct with credits on, spend probe asked for but no `claude` found | `unknown` |
//! | direct with credits on, no spend probe asked for | `not_probed` |
//!
//! `claude` is looked up only when a fallback is about to run
//! ([`LazyBinary`]), and at most a fixed number run at once ([`ClaudeGate`]).

use super::name::ProfileName;
use super::probe_limits::{self, ProbeMode};
use super::usage_cmd::{ErrorReason, Probe};
#[cfg(unix)]
use super::usage_direct::{self, Endpoints};
use super::usage_parse::UsageState;
use crate::binary_finder::BinaryInfo;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::time::Duration;

/// The direct read's failure in `direct` mode for a profile marked as
/// overflow: only `/usage` reports its spend limit.
const OVERFLOW_NEEDS_TEXT: &str = "overflow needs /usage";

/// Which step gave a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Source {
    /// A fresh reading from `usage.json`.
    Passive,
    /// The OAuth usage endpoint.
    Direct,
    /// `claude`, by the `get_usage` request or `/usage`.
    Fallback,
    /// Issue #3726: the login's last reading from the usage endpoint, kept
    /// with the time of its request and still within the age bound.
    Cached,
}

impl Source {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Passive => "passive",
            Self::Direct => "direct",
            Self::Fallback => "fallback",
            Self::Cached => "cached",
        }
    }
}

/// What is known of a row's usage-credit spend limit (issue #1856). It is
/// shown only: it never changes a row's windows, state or order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Spend {
    /// The source has no spend limit to report: credits are off, or the
    /// row is passive or uses an API key.
    NotApplicable,
    /// `/usage` text gave a usage reading and no used-up spend limit.
    Ok,
    /// `/usage` text reported the spend limit as reached.
    LimitReached,
    /// A probe ran, or was asked for and could not start, and gave no
    /// usage reading.
    Unknown,
    /// Credits are on and no spend probe was asked for: `profile usage`
    /// without `--spend`, `AMPLIHACK_PROFILE_USAGE_PROBE=direct`, or the
    /// rotator.
    NotProbed,
}

impl Spend {
    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::NotApplicable => "n/a",
            Self::Ok => "ok",
            Self::LimitReached => "limit_reached",
            Self::Unknown => "unknown",
            Self::NotProbed => "not_probed",
        }
    }

    /// The spend that `/usage` text gave. `ok` only for a usage reading:
    /// an error, a timeout, a login prompt or text that did not parse is
    /// `unknown`.
    pub(super) fn of_text(p: &Probe) -> Self {
        if p.error.is_some() {
            return Self::Unknown;
        }
        match p.report.state {
            UsageState::SpendLimit => Self::LimitReached,
            UsageState::Ok | UsageState::SessionExhausted | UsageState::WeeklyExhausted => Self::Ok,
            UsageState::NotLoggedIn
            | UsageState::Timeout
            | UsageState::Unparsed
            | UsageState::Error => Self::Unknown,
        }
    }
}

/// The settings a read uses, resolved once per command or cycle.
#[derive(Debug, Clone)]
pub(super) struct SourceEnv {
    pub(super) mode: ProbeMode,
    pub(super) passive_max_age: u64,
    /// Issue #3726: a spend probe follows the readings (`profile usage
    /// --spend` in the default order). A kept reading of a credits-on login
    /// is then not served: it holds no `extra_usage` shape, and the spend
    /// probe runs only for a direct row that has one.
    pub(super) spend_probe: bool,
    #[cfg(unix)]
    pub(super) endpoints: Endpoints,
    /// The per-request and per-probe deadline.
    pub(super) timeout: Duration,
}

impl SourceEnv {
    /// The settings from the environment, printing each warning once on
    /// stderr.
    pub(super) fn from_env(mode: ProbeMode, timeout: Duration) -> Self {
        let (passive_max_age, warning) = probe_limits::passive_max_age_from_env();
        if let Some(w) = warning {
            eprintln!("{w}");
        }
        #[cfg(unix)]
        let endpoints = {
            let (endpoints, warnings) = Endpoints::from_env();
            for w in warnings {
                eprintln!("{w}");
            }
            endpoints
        };
        Self {
            mode,
            passive_max_age,
            spend_probe: false,
            #[cfg(unix)]
            endpoints,
            timeout,
        }
    }
}

/// How one row is read: the directory whose `.credentials.json` the direct
/// read uses, the profile whose stored reading may stand in (`None` for the
/// `~/.claude` row), whether the direct read may refresh the token, and
/// whether the profile is marked as overflow.
#[derive(Debug, Clone)]
pub(super) struct Plan {
    pub(super) creds_dir: PathBuf,
    pub(super) passive: Option<ProfileName>,
    pub(super) allow_refresh: bool,
    pub(super) overflow: bool,
}

/// The swap journals under `root`: a refresh never runs while one exists.
#[cfg(unix)]
fn journals(root: &Path) -> [PathBuf; 2] {
    let state = root.join(".auto-switch.d");
    [
        state.join("journal.json"),
        state.join("rotate").join("journal.json"),
    ]
}

/// Reads one row in the order the module documents. `fallback(mode)` runs
/// the `claude` probe; it is called at most once, and only when the order
/// needs it.
#[cfg(test)]
pub(super) fn read(
    env: &SourceEnv,
    plan: &Plan,
    root: &Path,
    now: i64,
    fallback: impl FnOnce(ProbeMode) -> Probe,
) -> Probe {
    read_from(env, plan, root, root, now, fallback)
}

pub(super) fn read_from(
    env: &SourceEnv,
    plan: &Plan,
    root: &Path,
    retry_parent: &Path,
    now: i64,
    fallback: impl FnOnce(ProbeMode) -> Probe,
) -> Probe {
    let fall = |mode: ProbeMode, failure: Option<&'static str>| {
        // Issue #3854: a `claude` started for a login whose refresh token
        // has passed its time limit tries a refresh of its own when its
        // access token is due for one, fails and empties the login file. No
        // `claude` is looked up or started for it then.
        if let Some(p) = ended_refresh_row(env, plan, failure) {
            return p;
        }
        let mut p = fallback(mode);
        p.source = Some(Source::Fallback);
        p.direct_failure = failure;
        if let Some(why) = failure
            && (p.report.state == UsageState::Unparsed
                || (mode == ProbeMode::ControlOnly
                    && matches!(p.report.state, UsageState::Error | UsageState::Timeout)))
            && p.report.session.is_none()
            && p.report.week_all.is_none()
            && p.report.week_models.is_empty()
        {
            p.report.state = UsageState::Error;
            p.error = Some(ErrorReason::Direct(why));
        }
        p
    };
    match env.mode {
        ProbeMode::Auto | ProbeMode::Text | ProbeMode::ControlOnly => {
            return declined(env, plan, root, retry_parent).unwrap_or_else(|| fall(env.mode, None));
        }
        ProbeMode::Ordered | ProbeMode::Direct => {}
    }
    let direct_only = env.mode == ProbeMode::Direct;
    if plan.overflow {
        if direct_only {
            return Probe::direct_error(OVERFLOW_NEEDS_TEXT);
        }
        return declined(env, plan, root, retry_parent)
            .unwrap_or_else(|| fall(ProbeMode::Text, None));
    }
    match read_without_claude(env, plan, root, retry_parent, now) {
        Ok(p) => p,
        Err((why, _, _)) if not_signed_in(why, plan) => Probe::not_signed_in(why),
        Err((why, until, held)) if direct_only || until.is_some() || retry_state_failed(why) => {
            let mut p = Probe::direct_error(why);
            p.retry_until_ms = until;
            p.retry_held = held;
            p
        }
        Err((why, _, _)) => {
            let mode = if rate_limited(why) {
                ProbeMode::ControlOnly
            } else if credits_on(why) {
                ProbeMode::Text
            } else {
                ProbeMode::Auto
            };
            fall(mode, Some(why))
        }
    }
}

#[cfg(unix)]
impl Plan {
    pub(super) fn retry_slot(&self, root: &Path) -> PathBuf {
        self.passive
            .as_ref()
            .map_or_else(|| self.creds_dir.clone(), |name| root.join(name.as_str()))
    }
}

#[cfg(unix)]
pub(super) fn declined(
    env: &SourceEnv,
    plan: &Plan,
    root: &Path,
    retry_parent: &Path,
) -> Option<Probe> {
    let location = super::usage_retry::Location {
        parent: retry_parent,
        slot: &plan.retry_slot(root),
    };
    match usage_direct::active_retry(&env.endpoints, &plan.creds_dir, location, || {
        env.endpoints.usage_now_ms()
    }) {
        Ok(None) => None,
        Ok(Some(until)) => {
            let mut p = Probe::direct_error(usage_direct::reason::HTTP_429);
            p.retry_until_ms = Some(until);
            // Issue #3728: declined under the saved deadline, with nothing sent.
            p.retry_held = true;
            Some(p)
        }
        Err(why) => Some(Probe::direct_error(why)),
    }
}

#[cfg(not(unix))]
pub(super) fn declined(_: &SourceEnv, _: &Plan, _: &Path, _: &Path) -> Option<Probe> {
    None
}

/// Issue #3854: the row given in place of a fallback for the login read for
/// `plan`, when its refresh token is past its recorded time limit (by the
/// usage clock) and a `claude` would have to refresh it:
///
/// - its access token has expired: `not signed in (sign-in ended)`;
/// - its access token is within `REFRESH_MARGIN_SECS` of expiry, or the
///   direct read failed with `http 401`: a direct error row with the direct
///   read's failure, or `sign-in ending` when there was none. The access
///   token may still work, so the login is not reported as not signed in.
///
/// `None` lets the fallback run: the refresh token has no recorded limit or
/// one still ahead, or the access token has longer to run and was not
/// refused.
#[cfg(unix)]
fn ended_refresh_row(env: &SourceEnv, plan: &Plan, failure: Option<&'static str>) -> Option<Probe> {
    use usage_direct::{EndedRefresh, reason};
    let ended = usage_direct::ended_refresh(&plan.creds_dir, env.endpoints.usage_now_ms())?;
    match ended {
        EndedRefresh::Ended => Some(Probe::not_signed_in(reason::SIGN_IN_ENDED)),
        EndedRefresh::Due => Some(Probe::direct_error(
            failure.unwrap_or(reason::SIGN_IN_ENDING),
        )),
        EndedRefresh::Later if failure == Some(reason::HTTP_401) => {
            Some(Probe::direct_error(reason::HTTP_401))
        }
        EndedRefresh::Later => None,
    }
}

#[cfg(not(unix))]
fn ended_refresh_row(_: &SourceEnv, _: &Plan, _: Option<&'static str>) -> Option<Probe> {
    None
}

#[cfg(unix)]
fn retry_state_failed(why: &str) -> bool {
    use usage_direct::reason::{RETRY_BUSY, RETRY_NOT_SAVED, RETRY_STATE};
    matches!(why, RETRY_BUSY | RETRY_NOT_SAVED | RETRY_STATE)
}

#[cfg(not(unix))]
fn retry_state_failed(_why: &str) -> bool {
    false
}

#[cfg(unix)]
fn rate_limited(why: &str) -> bool {
    why == usage_direct::reason::HTTP_429
}

#[cfg(not(unix))]
fn rate_limited(_why: &str) -> bool {
    false
}

/// SR-10: the direct read refreshed the token but could not save it; the
/// refresh token on disk may no longer work.
#[cfg(unix)]
pub(super) fn not_saved(why: &str) -> bool {
    why == usage_direct::reason::REFRESH_NOT_SAVED
}

#[cfg(not(unix))]
pub(super) fn not_saved(_why: &str) -> bool {
    false
}

#[cfg(unix)]
fn credits_on(why: &str) -> bool {
    why == usage_direct::reason::CREDITS_ON
}

#[cfg(not(unix))]
fn credits_on(_why: &str) -> bool {
    false
}

/// Issue #2271: a direct-read failure that `claude` could not do better on,
/// because the login has nothing to use: no token (`no oauth token`), or an
/// expired token and no refresh token (`no refresh token`). Issue #3854:
/// every reason [`usage_direct::reason::needs_sign_in`] names counts too: a
/// refresh token past its recorded time limit (`sign-in ended`) and a
/// refresh the token server rejected with 400 or 401. A `claude` started
/// for such a login would try the same refresh, fail and empty the login
/// file. On Linux a
/// missing credentials file (`no credentials file`) counts too, but only in
/// a directory that exists as one (not a symlink, and not the stand-in path
/// for a missing `$HOME`); elsewhere a keychain may hold the login, so it
/// still falls back. `credentials refused` never counts: it would hide a
/// foreign-owned, writable or symlinked file. The one check on disk reads the
/// directory's own metadata, never the credentials file or its listing.
#[cfg(unix)]
#[cfg_attr(not(target_os = "linux"), allow(unused_variables))]
fn not_signed_in(why: &'static str, plan: &Plan) -> bool {
    use usage_direct::reason;
    match why {
        _ if reason::needs_sign_in(why) => true,
        #[cfg(target_os = "linux")]
        reason::NO_FILE => std::fs::symlink_metadata(&plan.creds_dir).is_ok_and(|m| m.is_dir()),
        _ => false,
    }
}

#[cfg(not(unix))]
fn not_signed_in(_why: &'static str, _plan: &Plan) -> bool {
    false
}

/// The passive step, then the cached reading, then the direct read; the
/// direct read's reason when none gives a row.
#[cfg(unix)]
fn read_without_claude(
    env: &SourceEnv,
    plan: &Plan,
    root: &Path,
    retry_parent: &Path,
    now: i64,
) -> Result<Probe, (&'static str, Option<i64>, bool)> {
    if let Some(name) = &plan.passive
        && let Some(report) = super::usage_passive::fresh(root, name, env.passive_max_age, now)
    {
        if let Some(declined) = declined(env, plan, root, retry_parent) {
            return Ok(declined);
        }
        return Ok(Probe::read(report, Source::Passive));
    }
    let location = super::usage_retry::Location {
        parent: retry_parent,
        slot: &plan.retry_slot(root),
    };
    if let Some(hit) = cached(env, plan, location) {
        if let Some(declined) = declined(env, plan, root, retry_parent) {
            return Ok(declined);
        }
        return Ok(hit);
    }
    let journals = journals(root);
    let req = usage_direct::Request {
        creds_dir: &plan.creds_dir,
        journals: &journals,
        allow_refresh: plan.allow_refresh,
        cancel: &super::usage_cmd::PROBE_CANCEL,
        timeout: env.timeout,
        now_ms: env.endpoints.usage_now_ms(),
    };
    usage_direct::read(&env.endpoints, &req, location)
        .map(Probe::direct)
        .map_err(|failure| (failure.why, failure.retry_until_ms, failure.held))
}

/// Issue #3726: the login's last reading from the usage endpoint, when one
/// is kept for its current token, its request was at most
/// `env.passive_max_age` seconds ago, and none of its windows has reset since.
/// A `passive_max_age` of 0 asks for a fresh read, so nothing is served. The
/// report keeps the time of the request in `observed_at`.
///
/// The record keeps only whether usage credits were on, not the redacted
/// `extra_usage` shape, which is never written to disk. So a credits-on
/// reading is not served when `env.spend_probe` is set: the direct read
/// gives the shape, and `--spend` probes that row as it asked to. Without a
/// spend probe the served row's spend is `not_probed`, as a direct row's is.
#[cfg(unix)]
fn cached(
    env: &SourceEnv,
    plan: &Plan,
    location: super::usage_retry::Location<'_>,
) -> Option<Probe> {
    if env.passive_max_age == 0 {
        return None;
    }
    let (report, credits) =
        usage_direct::cached_reading(&env.endpoints, &plan.creds_dir, location)?;
    if credits && env.spend_probe {
        return None;
    }
    let now_s = env.endpoints.usage_now_ms().div_euclid(1000);
    let age = now_s.checked_sub(report.observed_at?)?;
    let max_age = i64::try_from(env.passive_max_age).unwrap_or(i64::MAX);
    if !(0..=max_age).contains(&age) {
        return None;
    }
    let reset = [&report.session, &report.week_all]
        .into_iter()
        .flatten()
        .chain(&report.week_models)
        .filter_map(|w| w.resets_at)
        .any(|at| at <= now_s);
    if reset {
        return None;
    }
    let mut p = Probe::read(report, Source::Cached);
    if credits {
        p.spend = Spend::NotProbed;
    }
    Some(p)
}

/// No direct read off Unix: the credentials checks it needs are Unix-only.
#[cfg(not(unix))]
fn read_without_claude(
    _env: &SourceEnv,
    _plan: &Plan,
    _root: &Path,
    _retry_parent: &Path,
    _now: i64,
) -> Result<Probe, (&'static str, Option<i64>, bool)> {
    Err(("unsupported platform", None, false))
}

// ---------------------------------------------------------------------------
// The lazy `claude` lookup
// ---------------------------------------------------------------------------

type Resolve = dyn Fn() -> Option<BinaryInfo> + Send + Sync;

/// The `claude` binary, looked up on the first [`LazyBinary::get`] and kept
/// for the rest of the command or cycle. Clones share one lookup.
#[derive(Clone)]
pub(super) struct LazyBinary {
    cell: Arc<OnceLock<Option<BinaryInfo>>>,
    resolve: Arc<Resolve>,
}

impl LazyBinary {
    pub(super) fn new(resolve: impl Fn() -> Option<BinaryInfo> + Send + Sync + 'static) -> Self {
        Self {
            cell: Arc::default(),
            resolve: Arc::new(resolve),
        }
    }

    /// The real lookup, `run::resolve_claude_binary`. A failure is `None`
    /// and its cause, a path or an I/O message, is logged once: the lookup
    /// runs at most once per reader. The row text stays `claude not found`.
    pub(super) fn claude() -> Self {
        Self::new(|| match super::run::resolve_claude_binary() {
            Ok(bin) => Some(bin),
            Err(e) => {
                tracing::warn!("profile usage: claude lookup failed: {e:#}");
                None
            }
        })
    }

    pub(super) fn get(&self) -> Option<&BinaryInfo> {
        self.cell.get_or_init(|| (self.resolve)()).as_ref()
    }
}

/// Runs `run` with the binary, or gives the row `claude not found` when
/// there is none. Only that row fails.
pub(super) fn fallback_with(lazy: &LazyBinary, run: impl FnOnce(&BinaryInfo) -> Probe) -> Probe {
    match lazy.get() {
        Some(binary) => run(binary),
        None => {
            let mut p = Probe::failed(ErrorReason::NoClaude, None);
            p.source = Some(Source::Fallback);
            p
        }
    }
}

// ---------------------------------------------------------------------------
// The `claude` bound
// ---------------------------------------------------------------------------

/// At most `limit` `claude` fallbacks at once, however many reads run: the
/// direct reads have their own, larger bound.
#[derive(Clone)]
pub(super) struct ClaudeGate {
    inner: Arc<(Mutex<usize>, Condvar)>,
    limit: usize,
}

impl ClaudeGate {
    pub(super) fn new(limit: usize) -> Self {
        Self {
            inner: Arc::new((Mutex::new(0), Condvar::new())),
            limit: limit.max(1),
        }
    }

    /// Runs `job` once a slot is free. The time spent waiting for the slot
    /// does not count towards the read's age ([`job_clock`]).
    pub(super) fn run<T>(&self, job: impl FnOnce() -> T) -> T {
        let (count, freed) = &*self.inner;
        job_clock::waiting();
        {
            let mut running = count.lock().unwrap_or_else(PoisonError::into_inner);
            while *running >= self.limit {
                running = freed.wait(running).unwrap_or_else(PoisonError::into_inner);
            }
            *running += 1;
        }
        job_clock::restart();
        struct Slot<'a>(&'a (Mutex<usize>, Condvar));
        impl Drop for Slot<'_> {
            fn drop(&mut self) {
                let mut running = self.0.0.lock().unwrap_or_else(PoisonError::into_inner);
                *running -= 1;
                self.0.1.notify_one();
            }
        }
        let _slot = Slot(&self.inner);
        job()
    }
}

// ---------------------------------------------------------------------------
// The age of a read in the rotator's pool
// ---------------------------------------------------------------------------

/// How long a read on this thread has been working, for the rotator's pool
/// of reads that outlast a cycle (issue #1844). The pool gives each job a
/// clock while it runs; [`ClaudeGate::run`] stops it while the read waits
/// for a `claude` slot and starts it again once the slot is taken. Outside
/// the pool no clock is set and these calls do nothing.
pub(super) mod job_clock {
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::Instant;

    /// Where a read is.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::commands::profile) enum Phase {
        /// Not yet started: never too old.
        Queued,
        /// Waiting for a `claude` slot: never too old.
        Waiting,
        /// Working since this instant.
        Running(Instant),
    }

    pub(in crate::commands::profile) type Clock = Arc<Mutex<Phase>>;

    thread_local! {
        static CLOCK: RefCell<Option<Clock>> = const { RefCell::new(None) };
    }

    pub(in crate::commands::profile) fn new() -> Clock {
        Arc::new(Mutex::new(Phase::Queued))
    }

    pub(in crate::commands::profile) fn read(clock: &Clock) -> Phase {
        *clock.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set(phase: Phase) {
        CLOCK.with(|c| {
            if let Some(clock) = c.borrow().as_ref() {
                *clock.lock().unwrap_or_else(PoisonError::into_inner) = phase;
            }
        });
    }

    /// Runs `job` on this thread with `clock` started now.
    pub(in crate::commands::profile) fn run<T>(clock: &Clock, job: impl FnOnce() -> T) -> T {
        *clock.lock().unwrap_or_else(PoisonError::into_inner) = Phase::Running(Instant::now());
        CLOCK.with(|c| *c.borrow_mut() = Some(Arc::clone(clock)));
        struct Unset;
        impl Drop for Unset {
            fn drop(&mut self) {
                CLOCK.with(|c| *c.borrow_mut() = None);
            }
        }
        let _unset = Unset;
        job()
    }

    pub(super) fn waiting() {
        set(Phase::Waiting);
    }

    pub(super) fn restart() {
        set(Phase::Running(Instant::now()));
    }
}
