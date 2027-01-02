//! `amplihack profile usage` (issue #1578): asks `claude` for its usage under
//! each profile in parallel (the `get_usage` request, else `claude -p
//! /usage`; issue #1698), prints the session and weekly usage in the order
//! the rotator ranks headroom (issue #1813; the bar view is in
//! `usage_view`), and records what it read as auto-switch readings.
//!
//! Issue #1844: each row is read in order, a fresh passive reading, then
//! the OAuth usage endpoint, then `claude` (see `usage_source`), and says
//! which gave it. `claude` is looked up only when a row needs it.
//!
//! Claude's text is kept only with `--raw`; error rows carry a fixed
//! reason. The parent environment is never changed: each child gets
//! `CLAUDE_CONFIG_DIR` on its own `Command`, or, for the profile whose login
//! is live in `~/.claude` (see `default_live`), has it removed.
//!
//! Issue #2001: with no names given, every Codex account is also read live
//! (`amplihack_utils::codex_capacity`) on a thread started before the Claude
//! probes (`usage_codex`). Codex rows never reach the recording, the
//! history, the summary or the exit status. `--json` stays the bare array of
//! Claude rows it has always been, and does not read Codex at all: scripts on
//! the owner's host index it with `.[]` and `.[0]`. The Codex rows are in
//! `--summary-json`, which was already an object, under `codex`, so that
//! output waits for the Codex read before it prints.
//!
//! Issue #2271: the bar view and the table do not wait for Codex. They print
//! the Claude rows and the capacity summary and flush stdout, then print the
//! Claude warnings on stderr and write the recording and the history. Only
//! then is the Codex read joined, and its block printed last.

use super::auto_switch::{self, Observation, RecordOutcome, Taken};
use super::capacity_summary::{self, Summary};
use super::capacity_weight;
use super::name::ProfileName;
use super::probe_limits::ProbeMode;
use super::probe_sandbox::{self, NO_PERSIST, Notice, ProbeSandbox};
use super::probe_tmp::ProbeTmp;
#[cfg(unix)]
use super::rotate::decide::Probed;
use super::rotate::decide::Reading;
use super::rotate::settings::HostModels;
use super::store::ProfileStore;
use super::usage_codex::{self, CodexJsonRow, CodexView};
use super::usage_older;
use super::usage_parse::{UsageReport, UsageState, UsageWindow, parse_usage};
use super::usage_request::ExtraUsageShape;
use super::usage_source::{self, ClaudeGate, LazyBinary, Plan, Source, SourceEnv, Spend};
use super::usage_view::{self, TimeView};
use super::{ProfileError, default_live, pointer, probe_limits, run, usage_history, usage_request};
use crate::binary_finder::BinaryInfo;
use amplihack_utils::codex_capacity;
use amplihack_utils::limit_model::LimitModel;
use anyhow::Result;
use serde::Serialize;
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Bytes kept from each of stdout and stderr; the rest is read and dropped.
const STREAM_CAP: usize = 64 * 1024;
/// How long to wait for the pipes to close after the child exits. Only a
/// process that left the child's group can still hold them open; it is not
/// waited for, and the probe fails with [`ErrorReason::ReadFailed`].
///
/// Fixed: the group is killed before this wait, so otherwise only the two
/// reader threads have to run. A host too slow for that has a failed read: a
/// `/usage` row then says the output could not be read, and a usage request
/// takes a complete answer from what was read, or times out. Otherwise it falls
/// back to `/usage` under automatic probing, while a request that may use the
/// usage request alone gives no reading and starts no `/usage`. No figure comes
/// from cut-short `/usage` output, and no test needs another value.
const READ_GRACE: Duration = Duration::from_secs(2);
const POLL: Duration = Duration::from_millis(25);
/// Reset text and labels are cut to this many characters in the table.
const MAX_TEXT: usize = 64;
/// Set by `profile rotate watch` on SIGTERM or SIGINT: running probes stop.
pub(super) static PROBE_CANCEL: std::sync::LazyLock<Arc<AtomicBool>> =
    std::sync::LazyLock::new(Arc::default);
/// Parallel probes share one recorder in this process. Serialize its writes
/// before the bounded inter-process lock so sibling probes do not discard
/// each other's readings as busy. Probe requests remain concurrent.
static USAGE_RECORD: Mutex<()> = Mutex::new(());
/// With one of these set, `claude` may report that credential's usage rather
/// than the profile login's, so nothing is recorded.
pub(super) const ENV_CREDENTIAL_VARS: [&str; 3] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
];

/// Why a probe could not run. Fixed text: never an I/O error or a path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ErrorReason {
    ProfileRefused,
    StartFailed,
    ReadFailed,
    WaitFailed,
    /// A direct read failed with this fixed reason and no fallback read the login.
    Direct(&'static str),
    /// Issue #1844: a row needed `claude` and none was found.
    NoClaude,
    /// Issue #2271: the direct read found no usable login (no credentials
    /// file, no token, or an expired token with no refresh token), so no
    /// `claude` was started. Holds a fixed reason only.
    NotSignedIn(&'static str),
    /// Issue #2218: the profile is in the auto-switch `exclude` list, so it
    /// is never read: no credential read, no request and no refresh. Not an
    /// error: [`error_warnings`] and `--json`'s `error` leave it out.
    Excluded,
    /// Issue #3813: an excluded login whose stored token is expired or
    /// absent, so nothing was requested. Holds the fixed cause. Not an
    /// error either; `--json` gives the cause in `not_refreshed`.
    NotRefreshed(&'static str),
}

impl ErrorReason {
    pub(super) fn as_str(self) -> std::borrow::Cow<'static, str> {
        match self {
            Self::ProfileRefused => "profile directory refused".into(),
            Self::StartFailed => "could not start claude".into(),
            Self::ReadFailed => "could not read claude output".into(),
            Self::WaitFailed => "could not wait for claude".into(),
            Self::NoClaude => "claude not found".into(),
            Self::Direct(why) => format!("direct read: {why}").into(),
            Self::NotSignedIn(why) => format!("not signed in ({why})").into(),
            Self::Excluded => EXCLUDED_CELL.into(),
            // Issue #3849: no view shows this row's reason through here;
            // its cell is `usage_excluded::sign_in_cell`.
            Self::NotRefreshed(why) => why.into(),
        }
    }

    /// The `error` value in `--json` and `--summary-json`. Issue #2271
    /// (D6): a not-signed-in row is not an error row, so its `error` is
    /// `null`, as it was when `claude` reported the same login; its state
    /// is `not_logged_in`. Issue #2218: an excluded row is not an error
    /// either, nor (issue #3813) a not-refreshed one. Every other reason is
    /// [`Self::as_str`].
    pub(super) fn json_error(self) -> Option<std::borrow::Cow<'static, str>> {
        match self {
            Self::NotSignedIn(_) | Self::Excluded | Self::NotRefreshed(_) => None,
            other => Some(other.as_str()),
        }
    }
}

impl std::fmt::Display for ErrorReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.as_str())
    }
}

/// What `claude` printed, kept only with `--raw`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct Raw {
    pub(super) stdout: String,
    pub(super) stderr: String,
}

/// The outcome of one probe.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Probe {
    pub(super) report: UsageReport,
    pub(super) error: Option<ErrorReason>,
    pub(super) raw: Option<Raw>,
    /// Issue #1844: the step that gave the row; `None` when it was never
    /// read through `usage_source`.
    pub(super) source: Option<Source>,
    /// Issue #1844: the direct read's reason when it led to a fallback.
    pub(super) direct_failure: Option<&'static str>,
    /// The server's next eligible time for a direct usage read.
    pub(super) retry_until_ms: Option<i64>,
    /// Issue #3728: the direct read was declined under a retry deadline
    /// saved before it, so no request was sent. A 429 the server sent in
    /// this read leaves it `false`.
    pub(super) retry_held: bool,
    /// Issue #1856: what is known of the usage-credit spend limit.
    pub(super) spend: Spend,
    /// Issue #1856: the redacted `extra_usage` shape of a credits-on direct
    /// row, for the `--raw` note only. Never serialised.
    pub(super) extra_shape: Option<ExtraUsageShape>,
    /// The identity observed around the model usage read, for persistence.
    pub(super) model_login: Option<[u8; 32]>,
}

impl Probe {
    /// Issue #4155: the fallback answered after the endpoint refused the read.
    pub(super) fn fallback_after_429(&self) -> bool {
        #[cfg(unix)]
        {
            self.source == Some(Source::Fallback)
                && self.direct_failure == Some(super::usage_direct::reason::HTTP_429)
        }
        #[cfg(not(unix))]
        false
    }

    pub(super) fn failed(reason: ErrorReason, raw: Option<Raw>) -> Self {
        Self {
            report: UsageReport::empty(UsageState::Error),
            error: Some(reason),
            raw,
            source: None,
            direct_failure: None,
            retry_until_ms: None,
            retry_held: false,
            spend: Spend::Unknown,
            extra_shape: None,
            model_login: None,
        }
    }

    /// A row read without `claude`, from a source that has no spend limit
    /// to report.
    pub(super) fn read(report: UsageReport, source: Source) -> Self {
        Self {
            report,
            error: None,
            raw: None,
            source: Some(source),
            direct_failure: None,
            retry_until_ms: None,
            retry_held: false,
            spend: Spend::NotApplicable,
            extra_shape: None,
            model_login: None,
        }
    }

    /// A successful direct read (issue #1856). With credits on, the spend
    /// is [`Spend::NotProbed`] until a spend probe says otherwise.
    #[cfg(unix)]
    pub(super) fn direct(d: super::usage_direct::Direct) -> Self {
        let mut p = Self::read(d.report, Source::Direct);
        if d.credits_on.is_some() {
            p.spend = Spend::NotProbed;
        }
        p.extra_shape = d.credits_on;
        p
    }

    /// Issue #2218: a profile in the auto-switch `exclude` list, which is
    /// never read. No windows, no source and no spend.
    pub(super) fn excluded() -> Self {
        let mut p = Self::failed(ErrorReason::Excluded, None);
        p.spend = Spend::NotApplicable;
        p
    }

    /// A direct read that failed in a mode that starts no `claude`.
    pub(super) fn direct_error(why: &'static str) -> Self {
        let mut p = Self::failed(ErrorReason::Direct(why), None);
        p.source = Some(Source::Direct);
        p.direct_failure = Some(why);
        p
    }

    /// Issue #2271: a login the direct read found signed out. The row is
    /// final: `not_logged_in`, from the direct read, with no `claude`.
    pub(super) fn not_signed_in(why: &'static str) -> Self {
        let mut p = Self::direct_error(why);
        p.error = Some(ErrorReason::NotSignedIn(why));
        p.report = UsageReport::empty(UsageState::NotLoggedIn);
        p
    }
}

/// One output row.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Row {
    pub(super) profile: String,
    /// The account live in the profile's directory.
    pub(super) account: String,
    pub(super) default: bool,
    /// The directory this profile's login is lent to.
    pub(super) leased_to: Option<String>,
    /// The login is live in `~/.claude` and the numbers were read there.
    pub(super) live_in: bool,
    /// Marked as credit-backed overflow in `<root>/.auto-switch`.
    pub(super) overflow: bool,
    /// An API-key profile (issue #1700): not probed, billed per token.
    pub(super) api_key: bool,
    pub(super) report: UsageReport,
    /// The original reading was below the rotator's high-water mark.
    pub(super) stale: bool,
    pub(super) error: Option<ErrorReason>,
    pub(super) raw: Option<Raw>,
    /// Issue #1844: the step that gave the row; `None` for a row never read.
    pub(super) source: Option<Source>,
    /// Issue #1844: the direct read's reason when the row fell back.
    pub(super) direct_failure: Option<&'static str>,
    pub(super) retry_until_ms: Option<i64>,
    /// Display-only windows and age from a prior observation.
    pub(super) cached: Option<(UsageReport, u64)>,
    /// Issue #1856: what is known of the usage-credit spend limit. Shown
    /// only; it plays no part in ordering or recording.
    pub(super) spend: Spend,
    /// Issue #1856: the redacted `extra_usage` shape of a credits-on direct
    /// row, for the `--raw` note only.
    pub(super) extra_shape: Option<ExtraUsageShape>,
    /// The probe's model identity, retained until the batch is recorded.
    pub(super) model_login: Option<[u8; 32]>,
    /// Issue #3750: the login's sign-in end time, epoch seconds; `None`
    /// when it could not be read.
    pub(super) sign_in_ends: Option<i64>,
    /// Issue #3750: why `sign_in_ends` is `None`, when a run said: the
    /// cause kept in the cache, shown beside `unknown`.
    pub(super) sign_in_end_cause: Option<&'static str>,
    /// Display evidence from an elapsed end or the affected login file.
    /// This never authorizes recovery or changes the recorded usage report.
    pub(super) sign_in_ended: bool,
    /// Issue #3813: the profile is in the auto-switch `exclude` list. Its
    /// usage may have been read with its stored token; see [`Self::is_excluded`].
    pub(super) excluded: bool,
    /// Issue #3867: the rotator's credit fallback (`--credit-fallback`).
    pub(super) credit_fallback: bool,
}

impl Row {
    pub(super) fn displayed_report(&self) -> &UsageReport {
        self.cached
            .as_ref()
            .map_or(&self.report, |(report, _)| report)
    }

    fn failure_label(&self) -> Option<&'static str> {
        #[cfg(unix)]
        {
            super::rotate::measure::label_for(self.report.state, self.error, self.direct_failure)
                .map(|label| label.as_str())
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    fn displayed_failure_label(&self) -> Option<&'static str> {
        if self.direct_failure.is_some() || self.cached.is_some() {
            self.failure_label()
        } else {
            None
        }
    }

    /// Issue #2218: the profile is in the auto-switch `exclude` list. Issue
    /// #3813: whether or not its stored token was read, it is never recorded,
    /// counted or floored. Its `STATE` is `excluded`, unless (issue #3849)
    /// its stored sign-in is expired or absent; see [`state_label`].
    pub(super) fn is_excluded(&self) -> bool {
        self.excluded || self.error == Some(ErrorReason::Excluded)
    }

    /// A subscription login that was (or could have been) read: neither an
    /// API-key profile nor an excluded one. Only these are recorded, kept
    /// in the history and counted in the capacity summary.
    pub(super) fn is_login(&self) -> bool {
        !self.api_key && !self.is_excluded()
    }
}

/// How `profile usage` prints its rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    /// The bar view (issue #1813), then the capacity summary (issue #1797).
    Bars,
    /// The `--table` text table, then the capacity summary.
    Table,
    /// The `--json` array of Claude rows. It never holds Codex rows (#2001).
    Json,
    /// One object: the Claude rows, the capacity summary and the Codex rows.
    SummaryJson,
}

/// The options of `profile usage`.
#[derive(Debug, Clone)]
pub(super) struct UsageOpts {
    pub(super) output: Output,
    /// The zone the bar view shows reset times in.
    pub(super) time: TimeView,
    pub(super) raw: bool,
    pub(super) timeout_secs: Option<u64>,
    pub(super) usable_session_pct: Option<u8>,
    /// Issue #1856: run a spend probe for each credits-on direct row.
    pub(super) spend: bool,
    /// Issue #3750: run `claude auth status` for each login whose sign-in
    /// end time has no cache entry for its login file.
    pub(super) sign_in_ends: bool,
}

pub(super) fn run(store: &ProfileStore, names: &[String], opts: UsageOpts) -> Result<()> {
    let UsageOpts {
        output,
        time,
        raw,
        timeout_secs: timeout_flag,
        usable_session_pct,
        spend,
        sign_in_ends,
    } = opts;
    let json = matches!(output, Output::Json | Output::SummaryJson);
    super::reject_docker_env()?;
    let (mode, warning) = probe_limits::probe_mode_from_env();
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let (secs, warning) = probe_limits::timeout_from_env(timeout_flag);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    // Shown whether or not auto-switch is set up: every row may hold that
    // credential's numbers.
    if let Some(var) = env_credential_var(|k| std::env::var_os(k)) {
        eprintln!("{}", env_credential_warning(var));
    }
    let profiles = selected_profiles(store, names)?;
    // Issue #3813: an excluded profile, named or not, is read with its
    // stored token only (`usage_excluded`), and only when `.auto-switch`
    // could be read: otherwise which logins are excluded is unknown and none
    // is read (#2218). An unknown name has already failed above.
    let (excluded, readable) = exclude_list_read(store.root(), |w| eprintln!("{w}"))?;
    // Issue #2001: names select Claude profiles only; with none, every
    // Codex account is read alongside the Claude probes. `--json` keeps its
    // array of Claude rows, so it has no place for Codex rows and skips the
    // read.
    let mut codex = (names.is_empty() && output != Output::Json).then(CodexRead::start);
    if profiles.is_empty() {
        print_empty(output, &time, codex);
        return Ok(());
    }
    let home = home_dir();
    let live = detect_live(store, home.as_deref(), &profiles);
    // Issue #2218: when `~/.claude` holds an excluded profile's login, by
    // the rotator's local proof, no other profile is read against it.
    let excluded_live = excluded_live(store, home.as_deref())?;
    let live = live.filter(|l| excluded_live.as_ref().is_none_or(|b| b == &l.name));
    // Issue #1700: API-key profiles are never probed; a probe costs tokens
    // or times out, and there are no plan limits to read. Issue #2218: an
    // excluded API-key profile shows as excluded, so it is not loaded here.
    let keyable: Vec<ProfileName> = profiles
        .iter()
        .filter(|p| !excluded.contains(p))
        .cloned()
        .collect();
    let keys = ApiKeys::load(store, home.as_deref(), &keyable);
    let (keyed, profiles): (Vec<ProfileName>, Vec<ProfileName>) =
        profiles.into_iter().partition(|p| keys.names.contains(p));
    let live_name = live.as_ref().map(|l| l.name.clone());
    // Read before probing: the account each row is recorded under must be
    // the one live when its probe started, so that a swap during the probe
    // shows up in the check under the lock as a moved account.
    let marks = read_marks(store);

    let (claude_bound, warning) = probe_limits::parallel_from_host(profiles.len());
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let (direct_bound, warning) = probe_limits::direct_parallel_from_env(profiles.len());
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    let now = now_secs();
    let mut env = SourceEnv::from_env(mode, Duration::from_secs(secs));
    // Issue #3726: the spend pass below runs only for direct rows, so a
    // credits-on login is read directly rather than served its kept reading.
    env.spend_probe = spend && mode == ProbeMode::Ordered;
    // Issue #1844: found only when a row falls back to `claude`.
    let reader = RowReader {
        store: store.clone(),
        env,
        binary: LazyBinary::claude(),
        gate: ClaudeGate::new(claude_bound),
        home: home.clone(),
        no_refresh: no_refresh_dirs(store),
        overflow: super::overflow::overflow_names(store.root()),
        excluded: Some(excluded),
        once: None,
        now,
        clock: now_secs,
        keep_raw: raw,
        record_usage: false, // The command records its rows together after output.
        live_unstored: false,
        model_weeks: None,
    };
    let pool = match mode {
        ProbeMode::Auto | ProbeMode::Text | ProbeMode::ControlOnly => claude_bound,
        ProbeMode::Ordered | ProbeMode::Direct => direct_bound,
    };
    let mut probes = pooled(profiles.len(), pool, |i| {
        let name = &profiles[i];
        let live = live_name.as_ref() == Some(name);
        if readable && reader.is_excluded(name) {
            reader.stored_only(name, live)
        } else {
            reader.profile(name, live)
        }
    });
    // The login in `~/.claude` may have been swapped during the probe; its
    // numbers are shown but not recorded against the profile. Checked
    // before any spend probe, so that a long `--spend` pass cannot widen
    // the window in which a swap discards windows that were read correctly.
    let swapped = swapped_live(store, home.as_deref(), live.clone());
    // Taken once the window readings are in and before any spend probe:
    // the summary, `--summary-json`'s `at`, the ordering and the history
    // line are all as of when the windows were read, however long
    // `--spend` then takes. A passive reading's age is still judged at
    // `now`, the time it was accepted at.
    let at = now_secs();
    // Issue #1856: the spend of credits-on direct rows, read only when
    // `--spend` asks for it, only in the default order and only once every
    // row has its windows. `/usage` can take tens of seconds per profile on
    // a loaded host, so the default run starts no `claude` for these rows.
    if spend && mode == ProbeMode::Ordered {
        // The live row's spend probe reads `~/.claude`, so its result is
        // kept only while that login is still the one the windows were
        // read from: not swapped before the pass, nor during its probe.
        let still_live = || {
            swapped.is_none()
                && live
                    .as_ref()
                    .is_some_and(|l| default_live::still_live(store, home.as_deref(), l))
        };
        spend_pass(
            &reader,
            &profiles,
            live_name.as_ref(),
            &still_live,
            &mut probes,
            claude_bound,
        );
    }
    // Issue #2218: an excluded live login proven from local files only is
    // marked live, though nothing was read from `~/.claude` for it (issue
    // #3813: its stored-token read used its own directory).
    let live_mark = live_name.as_ref().or(excluded_live.as_ref());
    let mut rows = build_rows(&marks, &profiles, probes, live_mark, &|n| {
        reader.is_excluded(n)
    });
    rows.extend(keys.rows(&marks, &keyed));
    // Issue #3750: the sign-in end times in the cache. Without
    // `--sign-in-ends` no `claude` starts for them, so a run with every row
    // passive or direct still starts none: a login file changes at each
    // token refresh, and a read on every miss would start one for each
    // profile after it. With the flag, each miss is read, at most
    // `claude_bound` at once, as the spend probes are bounded.
    #[cfg(unix)]
    let claude = if sign_in_ends {
        super::sign_in_end::Claude::Host
    } else {
        super::sign_in_end::Claude::CacheOnly
    };
    #[cfg(unix)]
    read_sign_in_ends(store, home.as_deref(), &mut rows, claude_bound, &claude);
    #[cfg(not(unix))]
    let _ = sign_in_ends;
    order(&mut rows, at);
    // Issue #1797: the capacity summary, from these rows only; no probe.
    // `--raw` is diagnostic output and gets neither summary nor history.
    // `None` when no row is a subscription login: no summary, no history.
    let current = usage_history::from_rows(now, at, &rows, swapped.as_ref());
    let summary = current
        .as_ref()
        .filter(|_| !raw && output != Output::Json)
        .map(|c| capacity_of(store, c, usable_session_pct, at));
    // Issue #2271: only `--summary-json` waits for Codex before printing,
    // because its one document holds both. The text outputs print the
    // Claude block first and the Codex block last, below.
    let summary_codex = match output {
        Output::SummaryJson => codex.take().map(CodexRead::finish),
        Output::Bars | Output::Table | Output::Json => None,
    };
    // Issue #3181: shown at no less than the rotator's highest readings.
    let shown = shown_rows(store, &rows, at);
    #[cfg(unix)]
    let shown = {
        let mut shown = shown;
        reader.show_cached_usage(&mut shown, at, swapped.as_ref());
        shown
    };
    print_output(
        &shown,
        output,
        &time,
        summary.as_ref(),
        at,
        swapped.as_ref(),
        &codex_json(summary_codex.as_ref()),
    );
    // SR-10: in every mode, with or without `--raw`.
    for warning in not_saved_warnings(&rows) {
        eprintln!("{warning}");
    }
    // Issue #1844: why a row fell back, for the detailed mode only.
    if raw {
        for note in source_notes(&rows) {
            eprintln!("{note}");
        }
    }
    #[cfg(unix)]
    {
        let st = super::auto_switch::kit::State::new(store.root()).ok();
        let list = super::duplicates::accounts(store, home.as_deref());
        let mut ws = super::duplicates::warnings(st.as_ref(), &list);
        ws.extend(super::duplicates::record_warnings(st.as_ref(), &list));
        for w in ws {
            eprintln!("warning: {w}");
        }
    }
    record(store, &rows, swapped.as_ref(), at, json);
    if let Some(c) = current.as_ref().filter(|_| !raw && names.is_empty()) {
        record_history(store, c, at);
    }
    // Issue #2271: the Claude output is complete; only now wait for Codex.
    print_codex_last(output, codex, &time);
    Ok(())
}

/// Issue #3181: the rows as shown. Each login's session and week figures are
/// at no less than the highest the rotator read of it in the same window,
/// from the rotate ledger, until the rotator sees its allowance reset (issue
/// #4031, `rotate::ledger::high_water`). The stale
/// mark comes from the original reading. The original rows are unchanged.
#[cfg(unix)]
pub(super) fn shown_rows(store: &ProfileStore, rows: &[Row], at: i64) -> Vec<Row> {
    let mut shown = rows.to_vec();
    let ledger = super::rotate::ledger::RotateState::new(store.root()).load_ledger();
    let high = match ledger {
        Ok(Some(l)) => l.high_water,
        Ok(None) => return shown,
        Err(e) => {
            eprintln!("warning: could not read the rotate ledger ({e}); usage shown as read");
            return shown;
        }
    };
    for r in shown.iter_mut().filter(|r| r.is_login()) {
        r.stale = high.below(&r.profile, &Probed::from_report(&r.report), at);
        high.floor_report(&r.profile, &mut r.report, at);
    }
    order(&mut shown, at);
    shown
}

#[cfg(not(unix))]
pub(super) fn shown_rows(_store: &ProfileStore, rows: &[Row], _at: i64) -> Vec<Row> {
    rows.to_vec()
}

/// The warning printed when `<root>/.auto-switch` exists but cannot be
/// read or parsed, or is owned by another user or writable by group or
/// others (issue #2218): which logins are excluded is unknown, so every
/// profile is treated as excluded and none is probed or refreshed.
pub(super) const EXCLUDE_UNREADABLE: &str = "warning: auto-switch config unreadable or unsafe; \
     every profile treated as excluded, none probed or refreshed";

/// The warning printed when `<root>/.auto-switch` is a private file of
/// yours that parses but is invalid for its other settings (an unknown
/// kind, say): its exclude list still applies. An unsafe file never gets
/// this warning; it gets [`EXCLUDE_UNREADABLE`].
pub(super) const EXCLUDE_UNTRUSTED: &str = "warning: auto-switch config invalid; \
     exclude list applied, other settings ignored";

/// Issue #3695: the warning printed when the shared exclude file named by
/// `AMPLIHACK_CLAUDE_EXCLUDE_FILE` or `exclude_file=` cannot be read or is
/// unsafe: the local `exclude` list alone applies.
pub(super) const SHARED_EXCLUDE_UNREADABLE: &str = "warning: shared exclude file unreadable or \
     unsafe; only the auto-switch exclude list applied";

/// Issue #2218: the profiles to exclude under `root`, or `None` when
/// `.auto-switch` exists but cannot be read or parsed. Issue #3695: with the
/// names in the shared exclude file. `warn` gets [`EXCLUDE_UNREADABLE`] or
/// [`EXCLUDE_UNTRUSTED`] at most once, and [`SHARED_EXCLUDE_UNREADABLE`]
/// when the shared file is named but unreadable.
#[cfg(unix)]
pub(super) fn read_exclude(
    root: &std::path::Path,
    mut warn: impl FnMut(&str),
) -> Option<Vec<ProfileName>> {
    use super::auto_switch::config::{ExcludeFile, excluded_with, read_exclude, shared_for};
    let file = warned(read_exclude(root), &mut warn);
    let shared = shared_warned(shared_for(&file, root), &mut warn);
    match file {
        ExcludeFile::Unreadable => None,
        // A readable `.auto-switch` never needs the store listed.
        read => excluded_with(read, shared, root).ok(),
    }
}

/// Passes `file` through after giving `warn` the line it calls for, if any.
#[cfg(unix)]
fn warned(
    file: super::auto_switch::config::ExcludeFile,
    warn: &mut impl FnMut(&str),
) -> super::auto_switch::config::ExcludeFile {
    use super::auto_switch::config::ExcludeFile;
    match &file {
        ExcludeFile::Read { trusted: false, .. } => warn(EXCLUDE_UNTRUSTED),
        ExcludeFile::Unreadable => warn(EXCLUDE_UNREADABLE),
        ExcludeFile::Read { .. } => {}
    }
    file
}

/// Passes `shared` through after giving `warn` [`SHARED_EXCLUDE_UNREADABLE`]
/// when it is unreadable.
#[cfg(unix)]
fn shared_warned(
    shared: super::auto_switch::config::SharedExclude,
    warn: &mut impl FnMut(&str),
) -> super::auto_switch::config::SharedExclude {
    if shared == super::auto_switch::config::SharedExclude::Unreadable {
        warn(SHARED_EXCLUDE_UNREADABLE);
    }
    shared
}

/// Issue #2218: the profiles to treat as excluded under `root`, read once
/// per command or rotate cycle: the `exclude` list, or every profile in
/// the store when the file cannot be read (fails closed: a refresh of an
/// excluded login signs out the other hosts that share it). The rule is
/// `config::excluded_from`, the body of `config::excluded_profiles`, which
/// `config::effective` follows too; this only adds the warnings. A store
/// that cannot be listed is an error, never an empty list. Issue #3695: the
/// names in the shared exclude file are added through the same reader, and
/// an unreadable shared file leaves the local list in force.
pub(super) fn exclude_list(
    root: &std::path::Path,
    warn: impl FnMut(&str),
) -> Result<Vec<ProfileName>, ProfileError> {
    exclude_list_read(root, warn).map(|(list, _)| list)
}

/// Issue #3813: [`exclude_list`], and whether `.auto-switch` could be read
/// for its list. When it could not, every profile is excluded and none may
/// be read, not even with its stored token. An invalid private file whose
/// list applies ([`EXCLUDE_UNTRUSTED`]) counts as read.
#[cfg(unix)]
pub(super) fn exclude_list_read(
    root: &std::path::Path,
    mut warn: impl FnMut(&str),
) -> Result<(Vec<ProfileName>, bool), ProfileError> {
    use super::auto_switch::config::{ExcludeFile, excluded_with, read_exclude, shared_for};
    // One read of each file: warn about it, then apply the shared rule to it.
    let file = warned(read_exclude(root), &mut warn);
    let readable = !matches!(file, ExcludeFile::Unreadable);
    let shared = shared_warned(shared_for(&file, root), &mut warn);
    excluded_with(file, shared, root).map(|list| (list, readable))
}

/// Auto-switch has no config on this platform, so nothing is excluded.
#[cfg(not(unix))]
pub(super) fn exclude_list_read(
    _: &std::path::Path,
    _: impl FnMut(&str),
) -> Result<(Vec<ProfileName>, bool), ProfileError> {
    Ok((Vec::new(), true))
}

/// Issue #2218: the excluded profile a rule of the local proof names as
/// the login in `<home>/.claude`; read from local files only.
#[cfg(unix)]
fn excluded_live(
    store: &ProfileStore,
    home: Option<&std::path::Path>,
) -> Result<Option<ProfileName>, ProfileError> {
    let rs = super::rotate::ledger::RotateState::new(store.root());
    let Some(home) = home else { return Ok(None) };
    Ok(super::rotate::live_excluded_offline(store, &rs, home)?.map(|(b, _)| b))
}

#[cfg(not(unix))]
fn excluded_live(
    _: &ProfileStore,
    _: Option<&std::path::Path>,
) -> Result<Option<ProfileName>, ProfileError> {
    Ok(None)
}

/// Which login a spend probe reads: a profile, against `~/.claude` when
/// the flag is set.
#[derive(Debug, Clone, Copy)]
struct SpendTarget<'a>(&'a ProfileName, bool);

/// Issue #1856: with `--spend`, one spend-only `/usage` probe per
/// credits-on direct row, at most `bound` at once, each under the normal
/// per-probe timeout. Only each row's
/// `spend` changes: its windows, state, error and source stay as the
/// direct read gave them.
///
/// The live profile's probe reads `~/.claude`. It is started only while
/// `still_live` holds, and its result is dropped for `Unknown` unless it
/// holds again once it has finished, so a swap before or during the pass
/// never shows another login's spend on that row.
fn spend_pass(
    reader: &RowReader,
    profiles: &[ProfileName],
    live: Option<&ProfileName>,
    still_live: &(dyn Fn() -> bool + Sync),
    probes: &mut [Probe],
    bound: usize,
) {
    let needs = |p: &Probe| p.source == Some(Source::Direct) && p.extra_shape.is_some();
    // Issue #3813: an excluded row read with its stored token keeps its
    // `not_probed`: no spend probe runs for it.
    let slots: Vec<usize> = (0..probes.len())
        .filter(|&i| needs(&probes[i]) && !reader.is_excluded(&profiles[i]))
        .collect();
    if slots.is_empty() {
        return;
    }
    let spends = pooled(slots.len(), bound, |j| {
        let i = slots[j];
        if live == Some(&profiles[i]) {
            guarded_spend(reader, SpendTarget(&profiles[i], true), still_live, || {
                spend_swap_note(&profiles[i])
            })
        } else {
            reader.spend(SpendTarget(&profiles[i], false))
        }
    });
    for (i, spend) in slots.into_iter().zip(spends) {
        probes[i].spend = spend;
    }
}

/// A spend read in `~/.claude`, kept only while `still()` holds before and
/// after the probe; `Unknown`, with one `note()` on stderr, otherwise.
fn guarded_spend(
    reader: &RowReader,
    target: SpendTarget<'_>,
    still: &(dyn Fn() -> bool + Sync),
    note: impl FnOnce() -> String,
) -> Spend {
    if still() {
        let spend = reader.spend(target);
        if still() {
            return spend;
        }
    }
    eprintln!("{}", note());
    Spend::Unknown
}

/// The capacity summary of `current`, printing the threshold, weights and
/// history warnings.
fn capacity_of(
    store: &ProfileStore,
    current: &usage_history::Snapshot,
    flag: Option<u8>,
    now: i64,
) -> Summary {
    let env = std::env::var_os(capacity_weight::ENV);
    let (threshold, warning) = capacity_weight::usable_threshold(flag, env.as_deref());
    let (weights, warnings) = capacity_weight::load(store.root());
    let (history, refused) =
        usage_history::read_recent(store.root(), now, capacity_summary::RATE_WINDOW);
    for w in warning.iter().chain(&warnings).chain(&refused) {
        eprintln!("{w}");
    }
    capacity_summary::compute(&capacity_summary::Inputs {
        current,
        weights: &weights,
        line: threshold.into(),
        history: &history,
        now,
    })
}

/// Appends this run to the usage history (issue #1797). `append` applies
/// the recording rules: a trusted root, a private `.auto-switch.d` and no
/// credential variable. Called only for unfiltered runs without `--raw`
/// that have a subscription login. A failure is one stderr line and never
/// changes the exit status.
fn record_history(store: &ProfileStore, current: &usage_history::Snapshot, now: i64) {
    if let Err(e) = usage_history::append(
        store.root(),
        &current.entry(usage_history::Writer::Usage),
        now,
    ) && let Some(w) = e.warning()
    {
        eprintln!("{w}");
    }
}

/// `$HOME` as an absolute path; `None` when it is unset, empty or relative.
pub(super) fn home_dir() -> Option<std::path::PathBuf> {
    std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .filter(|h| h.is_absolute())
}

/// The process's own values of `names`, in that order, for a child that is
/// started with nothing else (the Keychain lookup, issue #2885). A name that
/// is unset or empty is left out, so the child never sees an empty value.
#[cfg(unix)]
pub(super) fn child_vars(names: &[&'static str]) -> Vec<(&'static str, std::ffi::OsString)> {
    names
        .iter()
        .filter_map(|name| Some((*name, std::env::var_os(name)?)))
        .filter(|(_, value)| !value.is_empty())
        .collect()
}

/// The Codex read of one `profile usage` run (issue #2001), running on its
/// own thread from before the Claude probes until [`CodexRead::finish`].
struct CodexRead {
    root: std::path::PathBuf,
    timeout_secs: u64,
    handle: std::thread::JoinHandle<std::io::Result<Vec<codex_capacity::AccountResult>>>,
}

impl CodexRead {
    /// Prints the deadline warning, if any, and starts reading every Codex
    /// account under the profiles root, and `~/.codex`.
    fn start() -> Self {
        let (timeout_secs, warning) = codex_capacity::timeout_from_env();
        if let Some(w) = warning {
            eprintln!("{w}");
        }
        let home = home_dir();
        let root = codex_capacity::profiles_root(home.as_deref());
        let shown = root
            .clone()
            .unwrap_or_else(|| std::path::PathBuf::from("~/.codex-profiles"));
        let bin = codex_capacity::codex_bin();
        let handle = std::thread::spawn(move || {
            let accounts = match root.as_deref() {
                Some(r) => codex_capacity::list_accounts(r, home.as_deref())?,
                None => Vec::new(),
            };
            Ok(codex_capacity::read_all(
                &bin,
                &accounts,
                Duration::from_secs(timeout_secs),
            ))
        });
        Self {
            root: shown,
            timeout_secs,
            handle,
        }
    }

    /// Waits for the read. A root that could not be listed, or a read
    /// thread that panicked, gives no rows and one warning.
    fn finish(self) -> CodexView {
        let rows = match self.handle.join() {
            Ok(Ok(rows)) => rows,
            Ok(Err(e)) => {
                eprintln!(
                    "warning: cannot list Codex accounts under {}: {}",
                    sanitize_display(&self.root.to_string_lossy(), false),
                    sanitize_display(&e.to_string(), false)
                );
                Vec::new()
            }
            Err(_) => {
                eprintln!("warning: the Codex read failed");
                Vec::new()
            }
        };
        usage_codex::view(self.root, rows, self.timeout_secs)
    }
}

/// The `codex` rows of the JSON outputs: none when Codex was not read.
fn codex_json(codex: Option<&CodexView>) -> Vec<CodexJsonRow> {
    codex.map(usage_codex::json_rows).unwrap_or_default()
}

fn print_empty(output: Output, time: &TimeView, codex: Option<CodexRead>) {
    match output {
        Output::Json => println!("{}", render_json(&[])),
        Output::SummaryJson => {
            let codex = codex.map(CodexRead::finish);
            let rows = codex_json(codex.as_ref());
            println!("{}", render_summary_json(now_secs(), &[], None, &rows))
        }
        Output::Bars | Output::Table => {
            println!("no profiles; create one with `amplihack profile add <name>`");
            flush_stdout();
            print_codex_last(output, codex, time);
        }
    }
}

/// Flushes stdout so that its lines are out before anything that follows
/// on stderr or blocks. A broken stdout is reported by the next write to
/// it (`println!` panics on a closed pipe), so a flush error is only
/// logged here.
fn flush_stdout() {
    use std::io::Write;
    if let Err(e) = std::io::stdout().flush() {
        tracing::debug!("profile usage: stdout flush failed: {e}");
    }
}

/// The Codex block after the Claude text output, in the bar or table form.
/// Issue #2271: waits for the Codex read, when one was started, so it is
/// called last; the Claude output is already on stdout by then.
fn print_codex_last(output: Output, codex: Option<CodexRead>, time: &TimeView) {
    let Some(v) = codex.map(CodexRead::finish) else {
        return;
    };
    // One empty line between the Claude output and the Codex block.
    println!();
    match output {
        Output::Bars => {
            use std::io::IsTerminal;
            let colour = usage_view::colour_enabled(
                std::io::stdout().is_terminal(),
                std::env::var_os("NO_COLOR").as_deref(),
            );
            print!("{}", usage_codex::bars_block(&v, time, colour));
        }
        Output::Table => print!("{}", usage_codex::table_block(&v, time)),
        Output::Json | Output::SummaryJson => {}
    }
}

/// Records every row's numbers except a swapped profile's, as read at `at`.
fn record(store: &ProfileStore, rows: &[Row], swapped: Option<&ProfileName>, at: i64, json: bool) {
    let mut observed = observations_at(rows, at);
    observed.retain(|(o, _)| swapped.is_none_or(|s| o.profile != s.as_str()));
    let recorded_at = now_secs();
    persist(
        store,
        observed.iter().map(|(o, t)| (o, *t)),
        recorded_at,
        json,
    );
}

/// The selected profile whose login is live in `~/.claude`, printing at
/// most one warning, and none when every selected profile has its own login
/// (so none of them could be live). Issue #1886: by the ledgers only; no
/// identity read and no account comparison.
fn detect_live(
    store: &ProfileStore,
    home: Option<&std::path::Path>,
    profiles: &[ProfileName],
) -> Option<default_live::Live> {
    let (live, warning) = default_live::detect(store, home);
    if let Some(w) = warning.filter(|w| live_warning_applies(store, profiles, w)) {
        eprintln!("{w}");
    }
    live.filter(|l| profiles.contains(&l.name))
}

/// Whether a live-detection warning can concern any selected profile. The
/// own-login warning always can: the profile it is about has a login, so
/// [`default_live::could_be_live`] says nothing about it.
pub(super) fn live_warning_applies(
    store: &ProfileStore,
    profiles: &[ProfileName],
    warning: &str,
) -> bool {
    warning == default_live::OWN_LOGIN_WARNING
        || profiles
            .iter()
            .any(|n| default_live::could_be_live(store, n))
}

/// The live profile, if the login in `~/.claude` was swapped while it was
/// probed. Repeats the detection, so it misses a profile that became live
/// during the run and a swap away and back under a ledger without `since`.
fn swapped_live(
    store: &ProfileStore,
    home: Option<&std::path::Path>,
    live: Option<default_live::Live>,
) -> Option<ProfileName> {
    live.filter(|l| !default_live::still_live(store, home, l))
        .map(|l| l.name)
}

/// The default profile and the auto-switch leases, each `None` (with a
/// warning) when it cannot be read, and the overflow profiles.
struct Marks {
    default: Option<ProfileName>,
    lease: Option<auto_switch::LeaseView>,
    overflow: Vec<ProfileName>,
    /// Issue #3867: the credit fallback, as `rotate status` shows it.
    credit_fallback: Option<ProfileName>,
}

fn read_marks(store: &ProfileStore) -> Marks {
    let default = pointer::read(store.root()).unwrap_or_else(|e| {
        eprintln!("warning: could not read the default profile ({e}); no default mark");
        None
    });
    let lease = auto_switch::lease_view(store.root()).unwrap_or_else(|e| {
        eprintln!("warning: could not read auto-switch leases ({e}); no lease marks");
        None
    });
    let overflow = super::overflow::overflow_names(store.root());
    Marks {
        default,
        lease,
        overflow,
        credit_fallback: credit_fallback(store),
    }
}

/// Issue #3867: the running rotator's credit fallback, else the variable's.
#[cfg(unix)]
fn credit_fallback(store: &ProfileStore) -> Option<ProfileName> {
    super::rotate::credit_fallback(store.root())
}

/// No rotator runs off Unix.
#[cfg(not(unix))]
fn credit_fallback(_: &ProfileStore) -> Option<ProfileName> {
    None
}

/// The selected API-key profiles (issue #1700), which of them is live in
/// `~/.claude`.
#[derive(Default)]
pub(super) struct ApiKeys {
    pub(super) names: Vec<ProfileName>,
    live: Option<ProfileName>,
}

impl ApiKeys {
    #[cfg(unix)]
    pub(super) fn load(
        store: &ProfileStore,
        home: Option<&std::path::Path>,
        selected: &[ProfileName],
    ) -> Self {
        let ledger = super::rotate::ledger::RotateState::new(store.root())
            .load_ledger()
            .unwrap_or_else(|e| {
                eprintln!(
                    "warning: could not read the rotate ledger ({e}); API-key profiles not checked for an ended sign-in"
                );
                None
            });
        let names: Vec<ProfileName> = super::kind::Ctx::load(store, home)
            .platform_profiles(store)
            .into_iter()
            .filter(|p| selected.contains(p))
            .filter(|p| {
                let dir = if ledger.as_ref().and_then(|l| l.live.as_deref()) == Some(p.as_str()) {
                    home.map(|h| h.join(".claude"))
                } else {
                    Some(store.root().join(p.as_str()))
                };
                !dir.is_some_and(|dir| {
                    super::rotate::needs_sign_in::recorded_ended(ledger.as_ref(), p.as_str(), &dir)
                })
            })
            .collect();
        if names.is_empty() {
            return Self::default();
        }
        let live = names
            .iter()
            .find(|n| super::rotate::is_live(store, home, n))
            .cloned();
        Self { names, live }
    }

    #[cfg(not(unix))]
    fn load(_: &ProfileStore, _: Option<&std::path::Path>, _: &[ProfileName]) -> Self {
        Self::default()
    }

    /// One row per API-key profile, with no reading.
    fn rows(&self, marks: &Marks, names: &[ProfileName]) -> Vec<Row> {
        names
            .iter()
            .map(|name| {
                let n = name.as_str();
                Row {
                    profile: n.to_string(),
                    account: n.to_string(),
                    default: marks.default.as_ref() == Some(name),
                    leased_to: None,
                    live_in: self.live.as_ref() == Some(name),
                    overflow: false,
                    api_key: true,
                    report: UsageReport::empty(UsageState::Ok),
                    stale: false,
                    error: None,
                    raw: None,
                    source: None,
                    direct_failure: None,
                    retry_until_ms: None,
                    cached: None,
                    spend: Spend::NotApplicable,
                    extra_shape: None,
                    model_login: None,
                    sign_in_ends: None,
                    sign_in_end_cause: None,
                    sign_in_ended: false,
                    excluded: false,
                    credit_fallback: false,
                }
            })
            .collect()
    }
}

/// One row per probe, with the default, lease and `~/.claude` marks, and
/// (issue #3813) whether `excluded` names the profile.
fn build_rows(
    marks: &Marks,
    profiles: &[ProfileName],
    probes: Vec<Probe>,
    live: Option<&ProfileName>,
    excluded: &dyn Fn(&ProfileName) -> bool,
) -> Vec<Row> {
    let Marks {
        default,
        lease,
        overflow,
        credit_fallback,
    } = marks;
    profiles
        .iter()
        .zip(probes)
        .map(|(name, p)| {
            let n = name.as_str();
            Row {
                profile: n.to_string(),
                account: lease.as_ref().map_or(n, |l| l.account_in(n)).to_string(),
                default: default.as_ref() == Some(name),
                leased_to: lease
                    .as_ref()
                    .and_then(|l| l.leased_to(n))
                    .map(str::to_string),
                live_in: live == Some(name),
                overflow: overflow.contains(name),
                api_key: false,
                report: p.report,
                stale: false,
                error: p.error,
                raw: p.raw,
                source: p.source,
                direct_failure: p.direct_failure,
                retry_until_ms: p.retry_until_ms,
                cached: None,
                spend: p.spend,
                extra_shape: p.extra_shape,
                model_login: p.model_login,
                sign_in_ends: None,
                sign_in_end_cause: None,
                sign_in_ended: false,
                excluded: excluded(name),
                credit_fallback: credit_fallback.as_ref() == Some(name),
            }
        })
        .collect()
}

/// The bar view or table (each with the capacity summary) or JSON on
/// stdout, flushed, then the warnings on stderr. `codex_rows` is used by
/// `--summary-json` only: the text outputs print the Codex block last
/// ([`print_codex_last`]). Colour is decided once, for the bar view only
/// (no-color.org).
fn print_output(
    rows: &[Row],
    output: Output,
    time: &TimeView,
    summary: Option<&Summary>,
    at: i64,
    swapped: Option<&ProfileName>,
    codex_rows: &[CodexJsonRow],
) {
    match output {
        Output::Bars => {
            use std::io::IsTerminal;
            let colour = usage_view::colour_enabled(
                std::io::stdout().is_terminal(),
                std::env::var_os("NO_COLOR").as_deref(),
            );
            print!("{}", usage_view::render_bars(rows, time, colour));
            print!("{}", sign_in_end_block(rows));
            if let Some(s) = summary {
                print!("{}", summary_block(s));
            }
        }
        Output::Table => {
            print!("{}", render_table(rows));
            print!("{}", sign_in_end_block(rows));
            if let Some(s) = summary {
                print!("{}", summary_block(s));
            }
        }
        Output::Json => println!("{}", render_json(rows)),
        Output::SummaryJson => {
            println!("{}", render_summary_json(at, rows, summary, codex_rows))
        }
    }
    flush_stdout();
    for w in error_warnings(rows) {
        eprintln!("{w}");
    }
    if let Some(p) = swapped {
        eprintln!("{}", swap_warning(p));
    }
}

/// Issue #3750: a row's sign-in end time as the JSON gives it: UTC, or
/// `unknown`. The cause is a field of its own there.
fn sign_in_end_text(end: Option<i64>) -> String {
    #[cfg(unix)]
    return super::sign_in_end::utc(end);
    #[cfg(not(unix))]
    {
        // No end time is read off Unix, so every row is unknown.
        let _ = end;
        return "unknown".to_string();
    }
}

/// Issue #3750: a row's sign-in end time as the text views show it: UTC,
/// `unknown`, or `unknown (<cause>)`.
fn sign_in_end_line(r: &Row) -> String {
    #[cfg(unix)]
    {
        let shown = super::sign_in_end::shown(r.sign_in_ends, r.sign_in_end_cause);
        if r.sign_in_ended {
            format!("{shown} (sign-in ended)")
        } else {
            shown
        }
    }
    #[cfg(not(unix))]
    {
        let _ = r;
        return "unknown".to_string();
    }
}

/// Issue #3750: the `sign-in ends:` section after the rows of the text
/// views: a blank line, the heading, then one line per profile row, always
/// in UTC. Empty when no row is a profile's.
pub(super) fn sign_in_end_block(rows: &[Row]) -> String {
    let named: Vec<&Row> = rows
        .iter()
        .filter(|r| ProfileName::parse(&r.profile).is_ok())
        .collect();
    let Some(width) = named.iter().map(|r| r.profile.chars().count()).max() else {
        return String::new();
    };
    let mut out = String::from("\nsign-in ends:\n");
    for r in named {
        let name = sanitize_display(&r.profile, false);
        let when = sign_in_end_line(r);
        out.push_str(&format!("  {name:<width$}  {when}\n"));
    }
    out
}

/// Issue #3750: each profile row's sign-in end time, read through the
/// cache. With [`Claude::CacheOnly`](super::sign_in_end::Claude::CacheOnly)
/// no `claude` starts and a miss is `unknown`; otherwise each miss runs
/// `claude auth status`, at most `parallel` at once. An excluded, API-key or
/// not-signed-in row is never read. The live row is read in `~/.claude`.
#[cfg(unix)]
pub(super) fn read_sign_in_ends(
    store: &ProfileStore,
    home: Option<&Path>,
    rows: &mut [Row],
    parallel: usize,
    claude: &super::sign_in_end::Claude,
) {
    use super::sign_in_end::{Place, read_all};
    let Some(home) = home else {
        return;
    };
    let wanted: Vec<(usize, ProfileName, Place)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| !r.api_key && !r.is_excluded())
        // A login that is not signed in has no sign-in to end.
        .filter(|(_, r)| !matches!(r.error, Some(ErrorReason::NotSignedIn(_))))
        .filter_map(|(i, r)| {
            let place = if r.live_in {
                Place::Live
            } else {
                Place::Parked
            };
            ProfileName::parse(&r.profile).ok().map(|n| (i, n, place))
        })
        .collect();
    let logins: Vec<(ProfileName, Place)> =
        wanted.iter().map(|(_, n, p)| (n.clone(), *p)).collect();
    // With `--sign-in-ends` a person asks for the times now, so a login
    // whose kept result has no end time is read once more; this is the
    // only retry of a failed read.
    let again = *claude != super::sign_in_end::Claude::CacheOnly;
    let (ends, unsaved) = read_all(store, home, claude, &logins, parallel, again);
    if let Some(line) = unsaved {
        eprintln!("{}", sanitize_display(&line, false));
    }
    for ((i, _, _), e) in wanted.iter().zip(ends) {
        rows[*i].sign_in_ends = e.end;
        rows[*i].sign_in_end_cause = e.cause.map(super::sign_in_end::Cause::text);
    }
    let ledger = super::rotate::ledger::RotateState::new(store.root())
        .load_ledger()
        .ok()
        .flatten();
    let now = now_secs();
    for r in rows.iter_mut().filter(|r| !r.api_key && !r.is_excluded()) {
        let Ok(name) = ProfileName::parse(&r.profile) else {
            continue;
        };
        let dir = if r.live_in {
            home.join(".claude")
        } else {
            store.root().join(name.as_str())
        };
        r.sign_in_ended = r.sign_in_ends.is_some_and(|end| end <= now)
            || r.direct_failure
                .is_some_and(super::usage_direct::reason::ended_login)
            || super::rotate::needs_sign_in::ended(ledger.as_ref(), name.as_str(), &dir);
    }
}

/// The one place the swap message is built; the name is sanitized like
/// every other displayed value.
pub(super) fn swap_warning(name: &ProfileName) -> String {
    format!(
        "note: the login in ~/.claude changed while profile \"{}\" was probed; its usage was not recorded this run",
        sanitize_display(name.as_str(), false)
    )
}

/// Issue #1856: the note for a live profile whose `--spend` probe was not
/// started, or was dropped, because the login in `~/.claude` changed. Its
/// windows were read before the change and are recorded as usual.
pub(super) fn spend_swap_note(name: &ProfileName) -> String {
    format!(
        "note: the login in ~/.claude changed while profile \"{}\" was probed for its spend; its spend is unknown this run",
        sanitize_display(name.as_str(), false)
    )
}

/// Named profiles (validated, deduplicated, each must exist), or every
/// profile. Order does not matter here: rows are sorted later.
fn selected_profiles(store: &ProfileStore, names: &[String]) -> Result<Vec<ProfileName>> {
    let mut out: Vec<ProfileName> = Vec::new();
    if names.is_empty() {
        for n in store.list()? {
            out.push(ProfileName::parse(&n)?);
        }
        return Ok(out);
    }
    for raw in names {
        let name = ProfileName::parse(raw)?;
        if out.contains(&name) {
            continue;
        }
        store.resolve(&name)?;
        out.push(name);
    }
    Ok(out)
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The first credential variable set to a non-empty value, by name only.
pub(super) fn env_credential_var(get: impl Fn(&str) -> Option<OsString>) -> Option<&'static str> {
    ENV_CREDENTIAL_VARS
        .into_iter()
        .find(|k| get(k).is_some_and(|v| !v.is_empty()))
}

/// Names the variable, never its value.
pub(super) fn env_credential_warning(var: &str) -> String {
    format!("warning: {var} is set; claude may report that credential's usage, not each profile's")
}

// ---------------------------------------------------------------------------
// Reading in order (issue #1844)
// ---------------------------------------------------------------------------

/// What every row of one `profile usage` run, or one rotate cycle, shares.
/// Owned, so a rotate cycle can hand it to reads that outlast it.
pub(super) struct RowReader {
    pub(super) store: ProfileStore,
    pub(super) env: SourceEnv,
    pub(super) binary: LazyBinary,
    pub(super) gate: ClaudeGate,
    /// `$HOME`, whose `.claude` holds the live login.
    pub(super) home: Option<std::path::PathBuf>,
    /// Directories whose token is never refreshed; `None` when the leases
    /// cannot be read, which refreshes none.
    pub(super) no_refresh: Option<Vec<String>>,
    pub(super) overflow: Vec<ProfileName>,
    /// Issue #2218: the auto-switch `exclude` list. These profiles are never
    /// read: no credential read, no request and no refresh. `None` when the
    /// list cannot be worked out, which counts every profile as excluded.
    /// Issue #3813: `profile usage` alone reads them, with the stored token
    /// only, through [`RowReader::stored_only`].
    pub(super) excluded: Option<Vec<ProfileName>>,
    /// Issue #4045: the login a rotate cycle reads in addition
    /// (`walk_recheck.rs`). Its read is one request: when the usage endpoint
    /// gives no figures, no `claude` run follows.
    pub(super) once: Option<ProfileName>,
    pub(super) now: i64,
    /// Issue #4097: the clock a reading is dated and recorded by: the cycle's
    /// in the rotator, the system clock in the command.
    pub(super) clock: fn() -> i64,
    pub(super) keep_raw: bool,
    /// Rotator reads record their observations before returning the result.
    /// The usage command records its completed rows as one batch instead.
    pub(super) record_usage: bool,
    /// Issue #3392: the rotator's reads, dry runs included. Its live row is
    /// never answered from a stored reading: a stored reading is the
    /// server's figure when it was taken, up to 300 s ago, and misses any use
    /// since then by another host on the same login, so the live figure is
    /// read from the usage endpoint each cycle. A saved 429 deadline still
    /// declines the read locally. Candidates keep their stored readings.
    pub(super) live_unstored: bool,
    /// Issue #4026: how a direct reading of the live login is completed with
    /// a model's week. `None` completes nothing.
    pub(super) model_weeks: Option<ModelWeeks>,
}

/// Issue #4026: the `/usage` text run that gives the live login's week for
/// the models the rotator's host names.
#[derive(Clone, Copy)]
pub(super) struct ModelWeeks {
    pub(super) models: HostModels,
    /// How long the run may take.
    pub(super) limit: Duration,
    /// Issue #4035: `--week-at`, which a week kept from an earlier run is
    /// compared with.
    pub(super) week_at: f64,
}

impl ModelWeeks {
    /// Whether `label` is one of the models the host names.
    fn named(&self, label: &str) -> bool {
        LimitModel::parse(label).is_some_and(|m| self.models.contains(m))
    }
}

impl RowReader {
    #[cfg(unix)]
    pub(super) fn show_cached_usage(
        &self,
        rows: &mut [Row],
        now: i64,
        swapped: Option<&ProfileName>,
    ) {
        let root = self.store.root();
        for row in rows
            .iter_mut()
            .filter(|row| row.is_login() && row.failure_label().is_some())
        {
            row.cached = (|| {
                let name = ProfileName::parse(&row.profile).ok()?;
                if swapped == Some(&name) {
                    return None;
                }
                let plan = self.plan(&name, row.live_in)?;
                let location = super::usage_retry::Location {
                    parent: self.home.as_deref().unwrap_or(root),
                    slot: &plan.retry_slot(root),
                };
                let report =
                    super::usage_direct::cached(&self.env.endpoints, &plan.creds_dir, location)?;
                let age = now.checked_sub(report.observed_at?)?;
                let unexpired = report
                    .week_all
                    .as_ref()
                    .and_then(|week| week.resets_at)
                    .is_none_or(|reset| now < reset);
                (unexpired && (0..=super::rotate::fresh::MAX_READING_AGE_SECS).contains(&age))
                    .then_some((report, age as u64))
            })();
        }
    }

    /// Issue #2218: whether `name` is in the auto-switch `exclude` list.
    pub(super) fn is_excluded(&self, name: &ProfileName) -> bool {
        self.excluded.as_ref().is_none_or(|l| l.contains(name))
    }

    /// One profile, against `~/.claude` when `live`. An excluded profile is
    /// [`Probe::excluded`], decided before anything is read.
    pub(super) fn profile(&self, name: &ProfileName, live: bool) -> Probe {
        let claude = |m: ProbeMode, timeout: Duration| {
            usage_source::fallback_with(&self.binary, |bin| {
                self.gate.run(|| {
                    probe_profile(
                        &self.store,
                        bin,
                        name,
                        live,
                        m,
                        timeout,
                        self.now,
                        self.keep_raw,
                    )
                })
            })
        };
        self.profile_timed(name, live, claude)
    }

    /// The production reading path with an injectable text/request probe.
    #[cfg(test)]
    pub(super) fn profile_with(
        &self,
        name: &ProfileName,
        live: bool,
        claude: impl FnOnce(ProbeMode) -> Probe,
    ) -> Probe {
        self.profile_timed(name, live, |mode, _| claude(mode))
    }

    /// [`Self::profile`] with the `claude` probe given, which is run at most
    /// once and is told how long it may take.
    fn profile_timed(
        &self,
        name: &ProfileName,
        live: bool,
        claude: impl FnOnce(ProbeMode, Duration) -> Probe,
    ) -> Probe {
        if self.is_excluded(name) {
            return Probe::excluded();
        }
        let Some(plan) = self.plan(name, live) else {
            return Probe::failed(ErrorReason::ProfileRefused, None);
        };
        // Capture attribution before the read. The recorder checks it again
        // under the state lock, as it does for the usage command's batch.
        let account = if self.record_usage {
            match auto_switch::lease_view(self.store.root()) {
                Ok(view) => Some(
                    view.as_ref()
                        .map_or(name.as_str(), |v| v.account_in(name.as_str()))
                        .to_string(),
                ),
                Err(e) => {
                    eprintln!("auto-switch: {e}; usage record not updated");
                    None
                }
            }
        } else {
            None
        };
        let live_before = (self.record_usage && live)
            .then(|| default_live::detect(&self.store, self.home.as_deref()).0)
            .flatten()
            .filter(|l| &l.name == name);
        #[cfg(unix)]
        let identity = || {
            let dir = if live {
                self.home.as_deref()?
            } else {
                &plan.creds_dir
            };
            super::rotate::identify::Account::of_dir(dir).map(|a| a.usage_key())
        };
        #[cfg(unix)]
        let login = identity();
        #[cfg(not(unix))]
        let login = None;
        let own;
        let env = if live {
            own = self.live_env();
            &own
        } else if self.env.mode == ProbeMode::Ordered && self.once.as_ref() == Some(name) {
            own = SourceEnv {
                mode: ProbeMode::Direct,
                ..self.env.clone()
            };
            &own
        } else {
            &self.env
        };
        let mut claude = Some(claude);
        let mut p = self.finish(usage_source::read_from(
            env,
            &plan,
            self.store.root(),
            self.home.as_deref().unwrap_or(self.store.root()),
            self.now,
            |mode| match claude.take() {
                Some(run) => run(mode, env.timeout),
                None => Probe::failed(ErrorReason::ProfileRefused, None),
            },
        ));
        if live && let Some(run) = claude {
            self.complete_models(env, &plan, (name, login), &mut p, run);
        }
        #[cfg(unix)]
        let p = {
            let mut p = p;
            // Issue #3726: a passive or cached row was not read here and is
            // never recorded below, so it needs no login proof; a cached
            // reading is tied to the login by its access-token match.
            if !p.report.week_models.is_empty()
                && !matches!(p.source, Some(Source::Passive | Source::Cached))
            {
                p.model_login = login.filter(|&before| identity() == Some(before));
            }
            p
        };
        // Issue #3486: when the read ended, not when the cycle began; a read
        // can finish in a later cycle.
        let read_at = (self.clock)();
        let unchanged = !live
            || live_before
                .as_ref()
                .is_some_and(|l| default_live::still_live(&self.store, self.home.as_deref(), l));
        if self.record_usage && !unchanged {
            eprintln!("{}", swap_warning(name));
        }
        if let Some(account) = account.filter(|_| unchanged)
            && !matches!(p.source, Some(Source::Passive | Source::Cached))
            && let Some(report) = recorded_report(&p.report, p.error, p.direct_failure)
        {
            let o = observation(name.as_str(), &account, &report);
            let mut how = taken(p.source, read_at, p.model_login);
            how.live_429 = live && p.fallback_after_429();
            persist(&self.store, [(&o, how)], (self.clock)(), false);
        }
        p
    }

    /// Issue #4026: the usage endpoint gives no model's week, so a direct
    /// reading of the live login without a figure for a model the host names
    /// takes the model weeks of one `/usage` text run, and nothing else of
    /// it. Issue #4035: only when the weeks kept from the last run no longer
    /// answer for it ([`Self::models_kept`]). A run that fails leaves the
    /// reading as it is, and so does one older than the reading (issue
    /// #3431). None is made with the probe method `direct`, or for a login
    /// whose sign-in has ended, since those start no `claude`.
    fn complete_models(
        &self,
        env: &SourceEnv,
        plan: &Plan,
        (name, login): (&ProfileName, Option<[u8; 32]>),
        p: &mut Probe,
        claude: impl FnOnce(ProbeMode, Duration) -> Probe,
    ) {
        let Some(weeks) = self.model_weeks.filter(|w| !w.models.is_empty()) else {
            return;
        };
        if p.source != Some(Source::Direct)
            || p.error.is_some()
            || p.report.week_models.iter().any(|w| weeks.named(&w.label))
            || env.mode == ProbeMode::Direct
            || plan.overflow
            || usage_source::refresh_ended(env, plan)
            || login.is_some_and(|login| self.models_kept(weeks, name, login, &p.report))
        {
            return;
        }
        let text = claude(ProbeMode::Text, env.timeout.min(weeks.limit));
        if text.error.is_none()
            && !text.report.week_models.is_empty()
            && !usage_older::report_older(&p.report, &text.report, self.now)
        {
            p.report.week_models = text.report.week_models;
        }
    }

    /// Issue #4035: whether the stored weeks of the models the host names
    /// still answer for `login`, live as `name`, next to the all-models week
    /// just read: there is at least one, and none has to be read again
    /// ([`usage_older::read_again`]).
    #[cfg(unix)]
    fn models_kept(
        &self,
        weeks: ModelWeeks,
        name: &ProfileName,
        login: [u8; 32],
        read: &UsageReport,
    ) -> bool {
        let now = (self.clock)().max(self.now);
        let mut kept = auto_switch::StoredUsage::load(self.store.root())
            .map_or_else(Vec::new, |s| s.model_weeks(name.as_str(), login, now));
        kept.retain(|w| weeks.named(&w.label));
        let week = (read.week_all.as_ref()).map(|w| (w.used_percentage, w.resets_at));
        !kept.is_empty()
            && !kept.iter().any(|w| {
                let then = w.all_models.map(|a| (a.used_percentage, Some(a.resets_at)));
                usage_older::read_again(w.used_percentage, then, week, weeks.week_at)
            })
    }

    /// Nothing is stored on a host without auto-switch state.
    #[cfg(not(unix))]
    fn models_kept(&self, _: ModelWeeks, _: &ProfileName, _: [u8; 32], _: &UsageReport) -> bool {
        false
    }

    /// How `name` is read; `None` when its directory is refused.
    fn plan(&self, name: &ProfileName, live: bool) -> Option<Plan> {
        let creds_dir = if live {
            self.home.as_ref().map(|h| h.join(".claude"))
        } else if matches!(self.env.mode, ProbeMode::Auto | ProbeMode::Text) {
            // The named modes go straight to `claude`, which checks the
            // directory itself. Issue #3854: only a login whose refresh
            // token is past its limit is read here instead, from the
            // unchecked path, since no `claude` may start for it.
            Some(self.store.root().join(name.as_str()))
        } else {
            match self.store.verify_profile_dir(name) {
                Ok(dir) => Some(dir),
                Err(_) => return None,
            }
        };
        let refresh_ok = self
            .no_refresh
            .as_ref()
            .is_some_and(|dirs| !dirs.iter().any(|d| d == name.as_str()));
        Some(Plan {
            // With no home, the live login cannot be found: the direct read
            // finds no file and the row falls back.
            creds_dir: creds_dir
                .unwrap_or_else(|| self.store.root().join(name.as_str()).join(".no-home")),
            passive: Some(name.clone()),
            // SR-3(d): never the live login's token in a usage read. Only the
            // rotate prelude refreshes it, once, when it has expired (#1753).
            allow_refresh: refresh_ok && !live,
            overflow: self.overflow.contains(name),
        })
    }

    /// Issue #3392: the settings for a read of the live login, whether a
    /// profile holds it ([`Self::profile_with`]) or not ([`Self::home`]).
    /// Stored readings are off for the rotator's live row, as the freshness
    /// re-read turns them off (`fresh_reread::reread_env`). Every live row,
    /// the rotator's or `profile usage`'s, skips the login's kept endpoint
    /// reading (#3726): another host may be using the live login, so its
    /// figure is asked of the endpoint.
    fn live_env(&self) -> SourceEnv {
        SourceEnv {
            passive_max_age: if self.live_unstored {
                0
            } else {
                self.env.passive_max_age
            },
            kept: false,
            ..self.env.clone()
        }
    }

    /// The `~/.claude` row of a login no profile holds: no passive step and
    /// no refresh, and the live row's settings ([`Self::live_env`]).
    pub(super) fn home(&self) -> Probe {
        let claude = |m: ProbeMode| {
            usage_source::fallback_with(&self.binary, |bin| {
                self.gate
                    .run(|| probe_home(bin, m, self.env.timeout, self.now, self.keep_raw))
            })
        };
        let Some(home) = &self.home else {
            return self.finish(claude(match self.env.mode {
                ProbeMode::Text => ProbeMode::Text,
                _ => ProbeMode::Auto,
            }));
        };
        let plan = Plan {
            creds_dir: home.join(".claude"),
            passive: None,
            allow_refresh: false,
            overflow: false,
        };
        self.finish(usage_source::read_from(
            &self.live_env(),
            &plan,
            self.store.root(),
            home,
            self.now,
            claude,
        ))
    }

    /// Issue #1856: the spend limit of a credits-on login, from one
    /// `/usage` run under the same per-probe timeout as a fallback. Its
    /// output is never kept and only the spend leaves here. A probe that
    /// was asked for but could not start (no `claude` found) is `Unknown`,
    /// like one that ran and gave no reading: `NotProbed` is kept for rows
    /// no probe was asked for.
    fn spend(&self, target: SpendTarget<'_>) -> Spend {
        if self.is_excluded(target.0) {
            return Spend::NotApplicable;
        }
        let Some(plan) = self.plan(target.0, target.1) else {
            return Spend::Unknown;
        };
        let retry_parent = self.home.as_deref().unwrap_or(self.store.root());
        if usage_source::declined(&self.env, &plan, self.store.root(), retry_parent).is_some() {
            return Spend::Unknown;
        }
        // Issue #3854: no `claude` for a login whose refresh token is past
        // its recorded time limit; it would empty the login file.
        if usage_source::refresh_ended(&self.env, &plan) {
            return Spend::Unknown;
        }
        let Some(bin) = self.binary.get() else {
            return Spend::Unknown;
        };
        self.gate.run(|| {
            let timeout = self.env.timeout;
            let SpendTarget(name, live) = target;
            let p = probe_profile(
                &self.store,
                bin,
                name,
                live,
                ProbeMode::Text,
                timeout,
                self.now,
                false,
            );
            p.spend
        })
    }

    /// With `--raw`, a row read without `claude` gets an empty `raw`, which
    /// the table shows as one fixed line.
    pub(super) fn finish(&self, mut p: Probe) -> Probe {
        if self.keep_raw
            && p.raw.is_none()
            && matches!(
                p.source,
                Some(Source::Passive | Source::Direct | Source::Cached)
            )
            && !matches!(p.error, Some(ErrorReason::NotSignedIn(_)))
        {
            p.raw = Some(Raw {
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        p
    }
}

/// The directories whose token a direct read may not refresh (SR-3(d)):
/// any that hosts another account's login or has lent its own. `None`
/// when the leases cannot be read.
pub(super) fn no_refresh_dirs(store: &ProfileStore) -> Option<Vec<String>> {
    let view = auto_switch::lease_view(store.root()).ok()?;
    Some(view.map_or_else(Vec::new, |v| {
        let mut dirs: Vec<String> = Vec::new();
        for (dir, live) in &v.hosts {
            if dir != live {
                dirs.push(dir.clone());
                dirs.push(live.clone());
            }
        }
        dirs
    }))
}

// ---------------------------------------------------------------------------
// Probing
// ---------------------------------------------------------------------------

/// Probes one profile by `mode`, against `~/.claude` when `live`. A profile
/// marked as overflow is probed with `/usage` only, the one method that
/// reports the spend limit. A control-only probe after a 429 stays
/// control-only if the overflow mark changes. The command is built right
/// before each spawn so the directory check is as late as possible.
#[allow(clippy::too_many_arguments)]
pub(super) fn probe_profile(
    store: &ProfileStore,
    binary: &BinaryInfo,
    name: &ProfileName,
    live: bool,
    mode: ProbeMode,
    timeout: Duration,
    now: i64,
    keep_raw: bool,
) -> Probe {
    let build = if live {
        run::build_default_dir_command
    } else {
        run::build_profile_command
    };
    // Issue #3847: a login marked as overflow is a credit login, read by
    // `/usage` alone and with its spend section; its output is kept until
    // that section has been read.
    let credit = mode != ProbeMode::ControlOnly
        && super::overflow::overflow_names(store.root()).contains(name);
    let mode = if credit { ProbeMode::Text } else { mode };
    match probe_with(
        |a| build(binary, store, name, a),
        mode,
        timeout,
        now,
        keep_raw || credit,
    ) {
        Ok(p) if credit => credit_reading(p, now, keep_raw),
        Ok(p) => p,
        // Reported as its fixed reason (and a stderr warning); the detail
        // can name paths.
        Err(_) => Probe::failed(ErrorReason::ProfileRefused, None),
    }
}

/// Issue #3847: `p`, a credit login's `/usage` probe made with its output
/// kept, read again by [`super::usage_parse::parse_credit_usage`] when the plain
/// parser found nothing. Only a clean-exit `Unparsed` row with no usage line
/// is read again; its spend follows the new state. The output is dropped
/// unless `keep_raw`.
fn credit_reading(mut p: Probe, now: i64, keep_raw: bool) -> Probe {
    let r = &p.report;
    let unread = p.error.is_none()
        && r.state == UsageState::Unparsed
        && r.session.is_none()
        && r.week_all.is_none()
        && r.week_models.is_empty();
    if unread && let Some(raw) = &p.raw {
        p.report = super::usage_parse::parse_credit_usage(&raw.stdout, &raw.stderr, now);
        p.spend = Spend::of_text(&p);
    }
    if !keep_raw {
        p.raw = None;
    }
    p
}

/// Probes the login in `~/.claude` with `CLAUDE_CONFIG_DIR` removed: the
/// `~/.claude` row of a login no profile holds, and the rotator's live login
/// when no profile owns it.
pub(super) fn probe_home(
    binary: &BinaryInfo,
    mode: ProbeMode,
    timeout: Duration,
    now: i64,
    keep_raw: bool,
) -> Probe {
    probe_with(
        |a| Ok(run::build_home_command(binary, a)),
        mode,
        timeout,
        now,
        keep_raw,
    )
    // The home command is never refused; mapped as any refusal is.
    .unwrap_or_else(|_| Probe::failed(ErrorReason::ProfileRefused, None))
}

/// One login probed by `mode` within one deadline (issue #1698), with the
/// sandbox detected for this process (issue #1974); see
/// [`probe_with_sandbox`].
pub(super) fn probe_with(
    build: impl Fn(&[String]) -> Result<Command, ProfileError>,
    mode: ProbeMode,
    timeout: Duration,
    now: i64,
    keep_raw: bool,
) -> Result<Probe, ProfileError> {
    let home = home_dir().unwrap_or_default();
    probe_with_sandbox(
        build,
        probe_sandbox::detected(),
        &home,
        &probe_sandbox::NOTICE,
        mode,
        timeout,
        now,
        keep_raw,
    )
}

/// One login probed by `mode` within one deadline (issue #1698). `build`
/// makes the command for the given arguments and checks the profile
/// directory each time it is called; a refusal is returned for the caller
/// to report.
///
/// Both argument sets end with `--no-session-persistence`, and every
/// command runs through [`probe_sandbox::wrap`] (issue #1974); a fallback
/// is noted once through `notice`.
///
/// In `Auto` the `get_usage` request runs first. Its answer is used when
/// [`usage_request::parse_answer`] accepts it, however the attempt ended.
/// Otherwise, if the attempt ended before the deadline and nothing cancelled
/// it, `claude -p /usage` runs with a new command in the time left; else the
/// probe is `timeout`. At most one `claude` runs at a time, and `--raw`
/// shows the attempt that gave the row. `ControlOnly` returns the control
/// attempt's result without starting `/usage`.
#[allow(clippy::too_many_arguments)]
pub(super) fn probe_with_sandbox(
    build: impl Fn(&[String]) -> Result<Command, ProfileError>,
    sandbox: &ProbeSandbox,
    home: &Path,
    notice: &Notice,
    mode: ProbeMode,
    timeout: Duration,
    now: i64,
    keep_raw: bool,
) -> Result<Probe, ProfileError> {
    // `wrap` runs before `attempt` sets stdio and the process group, so
    // `bwrap` leads the group and the group kill still ends `claude`.
    let prepared = |args: &[String]| -> Result<Command, ProfileError> {
        let (cmd, fallback) = probe_sandbox::wrap(build(args)?, sandbox, home);
        if let Some(f) = fallback {
            notice.note(f);
        }
        Ok(cmd)
    };
    let text_args = ["-p", "/usage", NO_PERSIST].map(String::from);
    if mode == ProbeMode::Text {
        return Ok(probe(prepared(&text_args)?, timeout, now, keep_raw));
    }
    let request_args: Vec<String> = usage_request::ARGS
        .iter()
        .copied()
        .chain([NO_PERSIST])
        .map(String::from)
        .collect();
    let cmd = prepared(&request_args)?;
    let deadline = Instant::now() + timeout;
    let line = format!("{}\n", usage_request::REQUEST_LINE);
    let a = attempt(cmd, Some(line.as_bytes()), deadline);
    // Issue #1856: an accepted answer has credits off, so there is no
    // spend limit to read; a timed-out request tells nothing of it.
    let row = |report, output: Option<Raw>, spend| Probe {
        report,
        error: None,
        raw: output.filter(|_| keep_raw),
        source: None,
        direct_failure: None,
        retry_until_ms: None,
        retry_held: false,
        spend,
        extra_shape: None,
        model_login: None,
    };
    let timed_out = UsageReport::empty(UsageState::Timeout);
    // A cancel is a daemon stopping: its rows are discarded anyway.
    if matches!(a.ended, Ended::Cancelled) {
        return Ok(row(timed_out, a.output, Spend::Unknown));
    }
    let answer = a
        .output
        .as_ref()
        .and_then(|o| usage_request::parse_answer(&o.stdout, now));
    if let Some(report) = answer {
        return Ok(row(report, a.output, Spend::NotApplicable));
    }
    if matches!(a.ended, Ended::Deadline)
        || PROBE_CANCEL.load(Ordering::Relaxed)
        || Instant::now() >= deadline
    {
        return Ok(row(timed_out, a.output, Spend::Unknown));
    }
    if mode == ProbeMode::ControlOnly {
        return Ok(row(
            UsageReport::empty(UsageState::Unparsed),
            a.output,
            Spend::Unknown,
        ));
    }
    let cmd = prepared(&text_args)?;
    Ok(text_probe(attempt(cmd, None, deadline), now, keep_raw))
}

/// `job(0)` to `job(n - 1)`, at most `parallel` at once (at least one).
/// Jobs start in index order, each on the first worker free, so no worker
/// sits idle while a job waits. Results are in index order; a panic in a
/// job propagates.
pub(super) fn pooled<T: Send>(
    n: usize,
    parallel: usize,
    job: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<Option<T>>> = Mutex::new((0..n).map(|_| None).collect());
    std::thread::scope(|s| {
        for _ in 0..n.min(parallel.max(1)) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let r = job(i);
                    results.lock().unwrap_or_else(PoisonError::into_inner)[i] = Some(r);
                }
            });
        }
    });
    results
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .into_iter()
        // Each index is taken by exactly one worker, and a worker panic
        // propagates out of the scope, so every slot is filled.
        .map(|r| r.expect("every job runs"))
        .collect()
}

/// One stream, read on a detached thread so a process holding the pipe open
/// never blocks the caller.
#[derive(Default)]
struct Stream {
    kept: Mutex<Vec<u8>>,
    done: AtomicBool,
    failed: AtomicBool,
}

impl Stream {
    fn spawn(mut source: impl Read + Send + 'static) -> Arc<Self> {
        let stream = Arc::new(Self::default());
        let shared = Arc::clone(&stream);
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                match source.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut kept = shared.kept.lock().unwrap_or_else(PoisonError::into_inner);
                        let room = STREAM_CAP.saturating_sub(kept.len());
                        kept.extend_from_slice(&chunk[..n.min(room)]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => {
                        shared.failed.store(true, Ordering::Release);
                        break;
                    }
                }
            }
            shared.done.store(true, Ordering::Release);
        });
        stream
    }

    fn done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    fn text(&self) -> String {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        String::from_utf8_lossy(&kept).into_owned()
    }
}

/// One `claude -p /usage` run of `cmd` with stdin from `/dev/null`, killed
/// at the deadline. See [`attempt`].
pub(super) fn probe(cmd: Command, timeout: Duration, now: i64, keep_raw: bool) -> Probe {
    text_probe(attempt(cmd, None, Instant::now() + timeout), now, keep_raw)
}

/// The row a `/usage` attempt gives: parsed after a clean exit, `timeout` at
/// the deadline or on a cancel, and its fixed reason otherwise. Output that
/// may be cut short is never parsed.
fn text_probe(a: Attempt, now: i64, keep_raw: bool) -> Probe {
    let report = match a.ended {
        Ended::Exited => {
            let o = a.output.as_ref();
            parse_usage(
                o.map_or("", |o| &o.stdout),
                o.map_or("", |o| &o.stderr),
                now,
            )
        }
        Ended::Deadline | Ended::Cancelled => UsageReport::empty(UsageState::Timeout),
        Ended::Failed(reason) => return Probe::failed(reason, a.output.filter(|_| keep_raw)),
    };
    let mut p = Probe {
        report,
        error: None,
        raw: a.output.filter(|_| keep_raw),
        source: None,
        direct_failure: None,
        retry_until_ms: None,
        retry_held: false,
        spend: Spend::Unknown,
        extra_shape: None,
        model_login: None,
    };
    p.spend = Spend::of_text(&p);
    p
}

/// How one run of `claude` ended.
#[derive(Debug, Clone, Copy)]
enum Ended {
    /// It exited and both pipes closed within [`READ_GRACE`].
    Exited,
    Deadline,
    /// [`PROBE_CANCEL`] was set.
    Cancelled,
    Failed(ErrorReason),
}

/// One run: how it ended, and up to 64 KiB of each stream; `None` when no
/// stream was read (a start failure, or pipes that could not be taken).
struct Attempt {
    ended: Ended,
    output: Option<Raw>,
    /// Issue #3568: the process exited with status 0. Read only by the
    /// accepted-call check ([`call_accepted`]); the probes ignore it.
    success: bool,
}

/// Runs `cmd` until it exits or `deadline` passes, reading up to 64 KiB of
/// each output stream. With `input`, stdin is a pipe that gets those bytes
/// in one write and is then closed; without, stdin is `/dev/null`, so the
/// child never reads the terminal. The exit status is not used.
///
/// On Unix the child leads its own process group, and the whole group is
/// killed before the child is reaped on every path, so processes `claude`
/// started (MCP servers, for example) do not outlive it.
///
/// Each attempt gets its own private temporary folder (issue #3292), which
/// is removed after the group has been ended, however the attempt ended.
fn attempt(mut cmd: Command, input: Option<&[u8]>, deadline: Instant) -> Attempt {
    cmd.env(probe_sandbox::PROBE_CHILD_ENV, "1");
    let tmp = ProbeTmp::give(&mut cmd);
    let a = run_attempt(cmd, input, deadline);
    tmp.close();
    a
}

/// The body of [`attempt`], run while the private folder exists.
fn run_attempt(mut cmd: Command, input: Option<&[u8]>, deadline: Instant) -> Attempt {
    let stdin = if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    };
    cmd.stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let failed = |reason, output| Attempt {
        ended: Ended::Failed(reason),
        output,
        success: false,
    };
    let Ok(mut child) = cmd.spawn() else {
        return failed(ErrorReason::StartFailed, None);
    };
    let (Some(out), Some(err)) = (child.stdout.take(), child.stderr.take()) else {
        stop(&mut child);
        return failed(ErrorReason::ReadFailed, None);
    };
    let (out, err) = (Stream::spawn(out), Stream::spawn(err));
    let output = |out: &Stream, err: &Stream| {
        Some(Raw {
            stdout: out.text(),
            stderr: err.text(),
        })
    };
    if let Some(bytes) = input {
        // One write of less than PIPE_BUF into an empty pipe cannot block.
        // A child that closed stdin gives EPIPE, not a SIGPIPE that would
        // kill this process, only because the Rust runtime ignores SIGPIPE.
        // The handle is dropped here, before the poll loop, so `claude`
        // sees the end of its input. The reason is never shown: in `auto`
        // a failed request only means the `/usage` fallback.
        let written = child
            .stdin
            .take()
            .is_some_and(|mut stdin| stdin.write_all(bytes).is_ok());
        if !written {
            stop(&mut child);
            return failed(ErrorReason::StartFailed, output(&out, &err));
        }
    }

    let success;
    loop {
        let ended = match exited(&mut child) {
            Ok(true) => {
                // The child is not reaped yet, so its pid (the group id)
                // cannot have been reused: anything it left in its group
                // goes too, then it is reaped.
                kill_group(&child);
                success = child.wait().is_ok_and(|s| s.success());
                break;
            }
            Ok(false) if PROBE_CANCEL.load(Ordering::Relaxed) => Ended::Cancelled,
            Ok(false) if Instant::now() >= deadline => Ended::Deadline,
            Ok(false) => {
                std::thread::sleep(POLL);
                continue;
            }
            Err(_) => Ended::Failed(ErrorReason::WaitFailed),
        };
        stop(&mut child);
        return Attempt {
            ended,
            output: output(&out, &err),
            success: false,
        };
    }
    let exited = Instant::now();
    while !(out.done() && err.done()) && exited.elapsed() < READ_GRACE {
        std::thread::sleep(Duration::from_millis(10));
    }
    // A pipe still open means the output may be cut short.
    let ended = if !(out.done() && err.done()) || out.failed() || err.failed() {
        Ended::Failed(ErrorReason::ReadFailed)
    } else {
        Ended::Exited
    };
    Attempt {
        ended,
        output: output(&out, &err),
        success,
    }
}

/// Issue #3568: the prompt of the accepted-call check, fixed and one word
/// long in its answer.
const CALL_CHECK_PROMPT: &str = "Reply with the single word ok.";

/// Issue #3997: which files a call of the accepted-call check runs with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallVia {
    /// The login in the profile's own directory (`CLAUDE_CONFIG_DIR`).
    Profile,
    /// The login live in `~/.claude`.
    Live,
    /// The API key in the home files the rotator's login check reads, which
    /// a move onto the API-key profile makes the one `claude` uses. The
    /// call runs with `~/.claude` like [`Self::Live`], but it is a call on
    /// the key, not on the plan login whose login file is there:
    /// a key `key_check::reachable` accepts wins over that login, so the
    /// call makes no refresh of it, and whether that login's refresh token
    /// has ended says nothing about the key. So the refresh guard of issue
    /// #3854 is not applied. The call runs only while such a key is set
    /// ([`CallFault::NoHomeKey`]); without one it would be a call on the
    /// plan login.
    HomeKey,
}

/// Issue #3568: whether one short call under `name`'s login, run with the
/// files `via` names ([`CallVia`]), is accepted: `claude -p` with a fixed prompt,
/// one turn, no tools and no session log, through the probe's own spawn
/// ([`probe_sandbox::wrap`], [`attempt`]) and within `timeout`. With no
/// `model`, no `--model` is passed, so the call uses the model the login's
/// own settings select; a session started with another model can still be
/// declined. Issue #3768: with `model`, `--model <model>` is passed.
///
/// Accepted ([`accepted`]): a clean exit with status 0 and an answer that
/// is not a limit message. Issue #3627: a spend-limit message in the output
/// of a run that exited is [`CallAnswer::SpendLimit`], with the reset it
/// states. Any other limit message, a failed exit and an empty answer are
/// [`CallAnswer::Declined`]: the login answered and did not accept the call.
/// A missing `claude`, a refused profile directory, a start or read failure,
/// the deadline and a cancelled probe are [`CallAnswer::Unanswered`], with
/// the cause ([`CallFault`]): no answer came from the login, so the caller
/// names the cause rather than the login. Never retried. The fold of
/// [`call_reply`].
pub(super) fn call_accepted(
    store: &ProfileStore,
    name: &ProfileName,
    via: CallVia,
    model: Option<&str>,
    timeout: Duration,
) -> CallAnswer {
    call_reply(store, name, via, model, timeout).into()
}

/// Issue #3818: the run of [`call_accepted`], with any limit message told
/// apart from a failed exit or an empty answer ([`CallReply`]).
pub(super) fn call_reply(
    store: &ProfileStore,
    name: &ProfileName,
    via: CallVia,
    model: Option<&str>,
    timeout: Duration,
) -> CallReply {
    // Issue #3854: no `claude -p` for a login whose refresh token is past
    // its recorded time limit. It would try a refresh of its own once its
    // access token is due for one, fail and empty the login file. No answer
    // comes from the login, so it stays out this cycle or its record stands,
    // and an entry check does not enter it. Issue #3997: a call on the home
    // key reads no login there, so it runs only while the key is set, and
    // the plan login's refresh token is not its concern ([`CallVia`]).
    let dir = match via {
        CallVia::Live => home_dir().map(|h| h.join(".claude")),
        CallVia::Profile => Some(store.root().join(name.as_str())),
        CallVia::HomeKey if !home_key_set() => {
            return CallReply::Unanswered(CallFault::NoHomeKey);
        }
        CallVia::HomeKey => None,
    };
    if dir.is_some_and(|d| super::usage_direct::refresh_ended_now(&d)) {
        return CallReply::Unanswered(CallFault::RefreshEnded);
    }
    let Ok(binary) = run::resolve_claude_binary() else {
        return CallReply::Unanswered(CallFault::NoClaude);
    };
    let build = match via {
        CallVia::Live | CallVia::HomeKey => run::build_default_dir_command,
        CallVia::Profile => run::build_profile_command,
    };
    let args = [
        "-p",
        CALL_CHECK_PROMPT,
        "--max-turns",
        "1",
        "--tools",
        "",
        NO_PERSIST,
    ];
    let mut args = args.map(String::from).to_vec();
    if let Some(model) = model {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    let Ok(cmd) = build(&binary, store, name, &args) else {
        return CallReply::Unanswered(CallFault::ProfileRefused);
    };
    let home = home_dir().unwrap_or_default();
    let (cmd, fallback) = probe_sandbox::wrap(cmd, probe_sandbox::detected(), &home);
    if let Some(f) = fallback {
        probe_sandbox::NOTICE.note(f);
    }
    reply(&attempt(cmd, None, Instant::now() + timeout), now_secs())
}

/// Issue #3997: whether a key the rotator's login check accepts is set in
/// the home files `claude` reads with no `CLAUDE_CONFIG_DIR` ([`CallVia::HomeKey`]).
fn home_key_set() -> bool {
    #[cfg(unix)]
    {
        let home = home_dir().unwrap_or_default();
        super::rotate::key_check::reachable(&home).is_ok()
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Issue #3750: why [`run_for_stdout`] gave no stdout.
pub(super) enum RunFault {
    /// It ran past the deadline.
    TimedOut,
    /// It exited with a status other than 0. Each stream is bounded by
    /// `STREAM_CAP`. The caller must classify it into fixed diagnostic
    /// text, never display or persist these potentially sensitive bytes.
    Exited { stdout: String, stderr: String },
    /// It could not be started, read or waited for, or was cancelled.
    NotRun,
}

/// Issue #3750: one run of `cmd` under the probe sandbox, its own process
/// group and the probe deadline, as every probe runs. Its stdout only when
/// it exited with status 0 before `timeout`; otherwise why not.
pub(super) fn run_for_stdout(
    cmd: Command,
    home: &Path,
    timeout: Duration,
) -> Result<String, RunFault> {
    let (cmd, fallback) = probe_sandbox::wrap(cmd, probe_sandbox::detected(), home);
    if let Some(f) = fallback {
        probe_sandbox::NOTICE.note(f);
    }
    let a = attempt(cmd, None, Instant::now() + timeout);
    match (a.ended, a.output) {
        (Ended::Exited, Some(o)) if a.success => Ok(o.stdout),
        (Ended::Exited, Some(o)) => Err(RunFault::Exited {
            stdout: o.stdout,
            stderr: o.stderr,
        }),
        (Ended::Deadline, _) => Err(RunFault::TimedOut),
        _ => Err(RunFault::NotRun),
    }
}

/// Issue #3627: what one run of the accepted-call check showed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallAnswer {
    /// The call was accepted.
    Accepted,
    /// The output holds a spend-limit message, with the reset it states.
    SpendLimit { reset: Option<i64> },
    /// The run exited and the login did not accept the call: another limit
    /// message, a failed exit or an empty answer.
    Declined,
    /// No answer came from the login, for the cause given. Only an accepted
    /// call counts, so this is not one either.
    Unanswered(CallFault),
}

/// Issue #3818: what one run of the accepted-call check showed, with any
/// limit message told apart from a failed exit or an empty answer. The
/// entry call before a move onto a login whose reading has no week for the
/// host's model reads it ([`call_reply`]); every other caller reads its
/// fold, [`CallAnswer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallReply {
    /// The call was accepted.
    Accepted,
    /// The output holds a limit message (`limit_patterns::limit_message`):
    /// `spend` when it is a spend limit, with the reset it states.
    Limit { spend: bool, reset: Option<i64> },
    /// The run exited without being accepted and without a limit message:
    /// a failed exit or an empty answer.
    Failed,
    /// No answer came from the login, for the cause given.
    Unanswered(CallFault),
}

impl From<CallReply> for CallAnswer {
    fn from(r: CallReply) -> Self {
        match r {
            CallReply::Accepted => Self::Accepted,
            CallReply::Limit { spend: true, reset } => Self::SpendLimit { reset },
            CallReply::Limit { spend: false, .. } | CallReply::Failed => Self::Declined,
            CallReply::Unanswered(fault) => Self::Unanswered(fault),
        }
    }
}

/// Issue #3627: why the accepted-call check got no answer from the login.
/// Each is a fault on this host or of the run, not the login's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CallFault {
    /// No `claude` was found.
    NoClaude,
    /// The login's profile directory was refused, so no call was built.
    ProfileRefused,
    /// `claude` could not be started.
    StartFailed,
    /// The run's output could not be read whole.
    ReadFailed,
    /// The run could not be waited for.
    WaitFailed,
    /// The run did not end within the probe deadline.
    Deadline,
    /// The probe was cancelled while the run was going.
    Cancelled,
    /// Issue #3854: the login's refresh token is past its recorded time
    /// limit, so no call was started.
    RefreshEnded,
    /// Issue #3997: a call on the home key ([`CallVia::HomeKey`]) found no
    /// key set where `claude` reads it, so no call was started: the run
    /// would have been a call on the plan login in `~/.claude`.
    NoHomeKey,
}

impl CallFault {
    /// Fixed words for the log line that reports the call.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::NoClaude => "no claude was found",
            Self::ProfileRefused => "its profile directory was refused",
            Self::StartFailed => "claude could not be started",
            Self::ReadFailed => "claude's output could not be read",
            Self::WaitFailed => "claude could not be waited for",
            Self::Deadline => "the call did not end within the probe deadline",
            Self::Cancelled => "the call was cancelled",
            Self::RefreshEnded => "its refresh token is past its time limit",
            Self::NoHomeKey => "no API key is set in the home files claude reads",
        }
    }

    /// The cause of a run that did not exit, read from how it ended; `None`
    /// for a run that exited.
    fn of(ended: &Ended) -> Option<Self> {
        match ended {
            Ended::Exited => None,
            Ended::Deadline => Some(Self::Deadline),
            Ended::Cancelled => Some(Self::Cancelled),
            Ended::Failed(ErrorReason::ReadFailed) => Some(Self::ReadFailed),
            Ended::Failed(ErrorReason::WaitFailed) => Some(Self::WaitFailed),
            Ended::Failed(ErrorReason::NoClaude) => Some(Self::NoClaude),
            Ended::Failed(ErrorReason::ProfileRefused) => Some(Self::ProfileRefused),
            // `attempt` ends a run that could not be spawned this way, and
            // no other reason reaches it.
            Ended::Failed(_) => Some(Self::StartFailed),
        }
    }
}

/// Issue #3568: what a run of the accepted-call check shows. Accepted: it
/// exited cleanly with status 0, its answer is not empty, and its output
/// holds no limit message (`limit_patterns::limit_message`). Issue #3627: a
/// run that exited, with any status, whose output holds a spend-limit
/// message is [`CallAnswer::SpendLimit`]. A run that did not exit, or whose
/// output was not read, is [`CallAnswer::Unanswered`] with its cause.
/// Anything else is declined. The fold of [`reply`].
#[cfg(test)]
fn accepted(a: &Attempt, now: i64) -> CallAnswer {
    reply(a, now).into()
}

/// Issue #3818: [`accepted`] with any limit message kept apart
/// ([`CallReply::Limit`]) from a failed exit or an empty answer
/// ([`CallReply::Failed`]).
fn reply(a: &Attempt, now: i64) -> CallReply {
    use crate::commands::recipe::run::limit_patterns::{LimitKind, limit_message};
    if let Some(fault) = CallFault::of(&a.ended) {
        return CallReply::Unanswered(fault);
    }
    let Some(o) = a.output.as_ref() else {
        return CallReply::Unanswered(CallFault::ReadFailed);
    };
    match limit_message(o.stderr.as_bytes(), o.stdout.as_bytes(), now) {
        Some(m) => CallReply::Limit {
            spend: m.kind == LimitKind::Spend,
            reset: m.reset,
        },
        None if a.success && !o.stdout.trim().is_empty() => CallReply::Accepted,
        None => CallReply::Failed,
    }
}

/// Kills the child's process group, then kills and reaps the child. These
/// fail only when there is nothing left to kill or reap.
fn stop(child: &mut std::process::Child) {
    kill_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

/// Whether the child has exited, without reaping it on Unix, so that
/// [`kill_group`] still targets its own group.
#[cfg(unix)]
fn exited(child: &mut std::process::Child) -> std::io::Result<bool> {
    let pid = libc::id_t::from(child.id());
    // SAFETY: an all-zero `siginfo_t` is a valid value for waitid to fill.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    loop {
        // SAFETY: `info` is a valid, writable siginfo_t; `pid` is our own
        // unreaped child. WNOWAIT leaves it waitable for `Child::wait`.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if rc == 0 {
            // SAFETY: waitid succeeded, so `si_pid` is initialised; it is 0
            // when the child has not exited yet (WNOHANG).
            return Ok(unsafe { info.si_pid() } != 0);
        }
        let err = std::io::Error::last_os_error();
        if err.kind() != std::io::ErrorKind::Interrupted {
            return Err(err);
        }
    }
}

#[cfg(not(unix))]
fn exited(child: &mut std::process::Child) -> std::io::Result<bool> {
    child.try_wait().map(|s| s.is_some())
}

/// Sends SIGKILL to the process group the child leads (see [`attempt`]). The
/// group id is the child's pid, and every caller runs this before the child
/// is reaped, so the pid cannot have been reused and this cannot reach
/// another process group.
#[cfg(unix)]
fn kill_group(child: &std::process::Child) {
    // Never pid 0 (our own group) or 1 (`kill(-1)` is every process).
    let Some(pid) = i32::try_from(child.id()).ok().filter(|p| *p > 1) else {
        return;
    };
    // SAFETY: `kill` has no memory-safety preconditions. A negative pid
    // targets the group; ESRCH (group already empty) is ignored.
    let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
}

#[cfg(not(unix))]
fn kill_group(_child: &std::process::Child) {}

// ---------------------------------------------------------------------------
// Ordering and marks
// ---------------------------------------------------------------------------

/// The order every view prints (issue #1813): usable rows by the
/// rotator's headroom, most first, then usable rows with no headroom;
/// exhausted rows by when they are back (unknown last); API-key rows;
/// unavailable rows by state. Every tie goes to the name. The rotator's own
/// ranking (`rotate::decide::target::order`) also puts a session below
/// `--session-at` first and the lower week before the name, and applies the
/// week ceiling; this view orders by headroom alone.
pub(super) fn order(rows: &mut [Row], now: i64) {
    rows.sort_by(|a, b| {
        row_key(a, now)
            .cmp(&row_key(b, now))
            .then_with(|| a.profile.cmp(&b.profile))
    });
}

/// The line that states the order, printed last by the bar view and the
/// table.
pub(super) const ORDER_LINE: &str =
    "order: rotator pick (most room in the worse of session and week, then name)";

/// [`sort_key`], with API-key rows (issue #1700) after every usable and
/// exhausted row and before the unavailable ones, and excluded rows (issue
/// #2218) after all of them.
fn row_key(r: &Row, now: i64) -> (u8, i64) {
    // Issue #2218: excluded rows last, after the unavailable ones.
    if r.is_excluded() {
        return (u8::MAX, 0);
    }
    if r.api_key {
        return (2, 0);
    }
    match sort_key(&r.report, now) {
        (g, m) if g >= 2 => (g + 1, m),
        k => k,
    }
}

/// Rank of a usable row with no headroom: after every row that has one.
const NO_HEADROOM: i64 = 101;

/// `(group, rank)`; a smaller rank sorts first within the group.
///
/// Usable rows rank by `100 - headroom`, where headroom is the rotator's
/// [`Reading::headroom`]: the floored points left in the worse of the
/// session and all-models week windows, a missing session counting as 0%.
/// One deliberate difference (D2): a window whose reset time has already
/// passed counts as 0% used here, because it has reset since it was read;
/// the rotator reads it as probed. The row still shows the probed value.
/// An `ok` row with no week window is a failed probe to the rotator, which
/// never picks it, so it ranks after every row that has a headroom (D3), as
/// does a NaN reading.
fn sort_key(r: &UsageReport, now: i64) -> (u8, i64) {
    match r.state {
        UsageState::Ok => {
            let Some(week) = &r.week_all else {
                return (0, NO_HEADROOM);
            };
            let used = |w: &UsageWindow| {
                if w.resets_at.is_none_or(|t| t > now) {
                    w.used_percentage
                } else {
                    0.0
                }
            };
            let reading = Reading::Measured {
                session: r.session.as_ref().map_or(0.0, used),
                week: used(week),
            };
            match reading.headroom() {
                Some(h) => (0, 100 - i64::from(h)),
                None => (0, NO_HEADROOM),
            }
        }
        UsageState::SessionExhausted | UsageState::WeeklyExhausted | UsageState::SpendLimit => {
            (1, back_at(r).unwrap_or(i64::MAX))
        }
        UsageState::NotLoggedIn => (2, 0),
        UsageState::Timeout => (2, 1),
        UsageState::Unparsed => (2, 2),
        UsageState::Error => (2, 3),
    }
}

/// When every window at 100% or more has reset: the latest of their resets.
/// `None` when one has no reset time, when none is at 100% or more, or for a
/// spend limit, which those resets do not lift.
fn back_at(r: &UsageReport) -> Option<i64> {
    if r.state == UsageState::SpendLimit {
        return None;
    }
    let blocking: Vec<&UsageWindow> = [&r.session, &r.week_all]
        .into_iter()
        .flatten()
        .filter(|w| w.used_percentage >= 100.0)
        .collect();
    if blocking.is_empty() {
        return None;
    }
    blocking
        .iter()
        .map(|w| w.resets_at)
        .collect::<Option<Vec<i64>>>()?
        .into_iter()
        .max()
}

/// `*` for the default, `leased→<dir>`, `hosts:<account>`, `live in
/// ~/.claude`, `overflow`, then, last, `not signed
/// in (<reason>)` (issue #2271); `-` for none. The bar view shows that text
/// in place of the bars, so [`marks_parts`] leaves it out.
pub(super) fn marks(row: &Row) -> String {
    let mut parts = marks_parts(row, true);
    if let Some(e @ ErrorReason::NotSignedIn(_)) = row.error {
        parts.push(e.to_string());
    }
    if parts.is_empty() {
        "-".to_string()
    } else {
        parts.join(" ")
    }
}

/// The row's marks, each sanitised for display; empty when there are none.
/// `with_live: false` leaves out `live in ~/.claude`, which the bar view
/// shows as `(live)` beside the name instead.
pub(super) fn marks_parts(row: &Row, with_live: bool) -> Vec<String> {
    let mut parts = Vec::new();
    if row.default {
        parts.push("*".to_string());
    }
    if let Some(dir) = &row.leased_to {
        parts.push(format!("leased→{dir}"));
    }
    if row.account != row.profile {
        parts.push(format!("hosts:{}", row.account));
    }
    if row.live_in && with_live {
        // The wording auto-switch uses for a login live in another directory.
        parts.push(format!("live in {}", default_live::LABEL));
    }
    if row.overflow {
        parts.push("overflow".to_string());
    }
    if row.credit_fallback {
        parts.push("credit fallback".to_string()); // Issue #3867.
    }
    if row.source == Some(Source::Fallback) {
        parts.push("(fallback)".to_string());
    }
    if let Some(until) = row
        .retry_until_ms
        .and_then(chrono::DateTime::from_timestamp_millis)
    {
        parts.push(format!(
            "HTTP 429, retry after {}",
            until.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true)
        ));
    } else if let Some(label) = row.displayed_failure_label() {
        parts.push(label.to_string());
    }
    if let Some((_, age)) = &row.cached {
        parts.push(format!("cached={age}s"));
    }
    parts.iter().map(|p| sanitize_display(p, false)).collect()
}

/// UTC time as `YYYY-MM-DDTHH:MM:SSZ`, the rotate log's format.
pub(super) fn utc_time(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0).map_or_else(
        || "1970-01-01T00:00:00Z".to_string(),
        |d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
    )
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

/// A percentage as a whole number when whole, otherwise to one decimal.
pub(super) fn format_pct(p: f64) -> String {
    if p.fract() == 0.0 {
        format!("{p:.0}%")
    } else {
        format!("{p:.1}%")
    }
}

/// Replaces control characters (C0, DEL, C1) and bidirectional overrides so
/// untrusted text cannot drive the terminal. `\n` survives only when
/// `keep_newlines`.
pub(super) fn sanitize_display(s: &str, keep_newlines: bool) -> String {
    s.chars()
        .map(|c| match c {
            '\n' if keep_newlines => '\n',
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => '?',
            c if c.is_control() => '?',
            c => c,
        })
        .collect()
}

fn clip(s: &str) -> String {
    let clean = sanitize_display(s, false);
    if clean.chars().count() <= MAX_TEXT {
        return clean;
    }
    let mut out: String = clean.chars().take(MAX_TEXT).collect();
    out.push('…');
    out
}

/// The human table. Its layout is not a stable interface; `--json` is.
pub(super) fn render_table(rows: &[Row]) -> String {
    const HEADER: [&str; 8] = [
        "PROFILE",
        "MARKS",
        "STATE",
        "SESSION",
        "SESSION RESETS",
        "WEEK",
        "WEEK RESETS",
        "SPEND",
    ];
    let pct = |w: &Option<UsageWindow>| {
        w.as_ref()
            .map_or("-".into(), |w| format_pct(w.used_percentage))
    };
    let resets = |w: &Option<UsageWindow>| {
        w.as_ref()
            .and_then(|w| w.resets_text.as_deref())
            .map_or("-".into(), clip)
    };
    let cells: Vec<[String; 8]> = rows
        .iter()
        .map(|r| {
            let displayed = r.displayed_report();
            [
                sanitize_display(&r.profile, false),
                sanitize_display(&marks(r), false),
                state_label(r).to_string(),
                if let Some(cell) = super::usage_excluded::cell(r) {
                    cell
                } else if r.api_key {
                    API_KEY_CELL.to_string()
                } else if no_session_limit(displayed) {
                    NO_SESSION_LIMIT_CELL.to_string()
                } else {
                    pct(&displayed.session)
                },
                resets(&displayed.session),
                pct(&displayed.week_all),
                resets(&displayed.week_all),
                r.spend.as_str().to_string(),
            ]
        })
        .collect();
    let mut widths = HEADER.map(|h| h.chars().count());
    for row in &cells {
        for (w, c) in widths.iter_mut().zip(row) {
            *w = (*w).max(c.chars().count());
        }
    }
    let line = |cols: &[String]| {
        let mut s = String::new();
        for (c, w) in cols.iter().zip(widths) {
            s.push_str(c);
            s.extend(std::iter::repeat_n(
                ' ',
                w.saturating_sub(c.chars().count()) + 2,
            ));
        }
        format!("{}\n", s.trim_end())
    };
    let mut out = line(&HEADER.map(String::from));
    for (row, c) in rows.iter().zip(&cells) {
        out.push_str(&line(c));
        raw_lines(&mut out, row);
    }
    out.push_str(&footers(rows));
    out.push_str(ORDER_LINE);
    out.push('\n');
    out
}

/// The `--raw` text under a row, when it was kept.
pub(super) fn raw_lines(out: &mut String, row: &Row) {
    if let Some(raw) = &row.raw {
        match row.source {
            Some(s @ (Source::Passive | Source::Direct | Source::Cached)) => {
                out.push_str(&format!("  ({}: no claude output)\n", s.as_str()));
            }
            _ => {
                raw_block(out, "stdout", &raw.stdout);
                raw_block(out, "stderr", &raw.stderr);
            }
        }
    }
}

/// The overflow and API-key `live:` lines after the rows of
/// either human view.
pub(super) fn footers(rows: &[Row]) -> String {
    let mut out = String::new();
    if let Some(r) = rows
        .iter()
        .find(|r| r.live_in && r.overflow && plan_limit_reached(r))
    {
        out.push_str(&format!(
            "running on overflow: {}\n",
            sanitize_display(&r.profile, false)
        ));
    }
    if rows.iter().any(|r| r.api_key && r.live_in) {
        out.push_str("live: work is running on the API key (billed per token)\n");
    }
    out
}

/// The `SESSION` cell of an API-key row.
pub(super) const API_KEY_CELL: &str = "api-key (billed per token)";
/// The `SESSION` cell (and the bar view's span) of a profile in the
/// auto-switch `exclude` list (issue #2218).
pub(super) const EXCLUDED_CELL: &str = "excluded (not probed)";
/// The `SESSION` cell of a plan reading with no session window (#1818).
pub(super) const NO_SESSION_LIMIT_CELL: &str = "no session limit";

/// A usable reading that showed no session window (#1818).
pub(super) fn no_session_limit(report: &UsageReport) -> bool {
    !report.session_limit && matches!(report.state, UsageState::Ok | UsageState::WeeklyExhausted)
}

/// The `STATE` of a row: `excluded` for a profile in the auto-switch
/// `exclude` list (issue #2218), `api_key` for an API-key profile. Issue
/// #3849: a login whose stored sign-in is expired or absent is named by its
/// sign-in, not by the list, whether or not it is listed; `sign-in ended`
/// takes precedence over `sign-in expired`, since an ended sign-in cannot be
/// refreshed.
pub(super) fn state_label(r: &Row) -> &'static str {
    use super::usage_excluded::{SIGN_IN_ENDED, state};
    if r.is_excluded() {
        state(r).unwrap_or("excluded")
    } else if r.api_key {
        "api_key"
    } else if r.sign_in_ended {
        SIGN_IN_ENDED
    } else if let Some(s) = state(r) {
        s
    } else {
        r.report.state.as_str()
    }
}

/// The row's own probe in this run shows a plan limit reached: an
/// exhausted state, or the session or all-models weekly window at 100%.
/// Either is enough. These are the two windows the shared capacity test
/// (`overflow::Gate::plan_capacity`) reads; a per-model weekly window is
/// not. A failed or spend-limited probe is not evidence of credits.
fn plan_limit_reached(r: &Row) -> bool {
    let full = |w: &UsageWindow| w.used_percentage >= 100.0;
    match r.report.state {
        UsageState::SessionExhausted | UsageState::WeeklyExhausted => true,
        UsageState::Ok => {
            r.report.session.as_ref().is_some_and(full)
                || r.report.week_all.as_ref().is_some_and(full)
        }
        _ => false,
    }
}

fn raw_block(out: &mut String, name: &str, text: &str) {
    out.push_str(&format!("  raw {name}:\n"));
    if text.is_empty() {
        out.push_str("    (empty)\n");
        return;
    }
    let clean = sanitize_display(&text.replace("\r\n", "\n"), true);
    for l in clean.lines() {
        out.push_str(format!("    {l}").trim_end());
        out.push('\n');
    }
}

#[derive(Serialize)]
struct JsonRow<'a> {
    profile: &'a str,
    /// `null` for an excluded row (issue #2218), whose account is not read.
    account: Option<&'a str>,
    default: bool,
    leased_to: Option<&'a str>,
    live_in: Option<&'static str>,
    overflow: bool,
    /// Issue #3867: the rotator's credit fallback.
    credit_fallback: bool,
    kind: &'static str,
    /// Issue #3750: the sign-in end time in UTC, or `unknown`.
    sign_in_ends: String,
    /// Issue #3750: why `sign_in_ends` is `unknown`, when a read said.
    #[serde(skip_serializing_if = "Option::is_none")]
    sign_in_end_cause: Option<&'static str>,
    state: &'static str,
    source: Option<&'static str>,
    /// Issue #1856: always present. The `extra_usage` shape never is.
    spend: &'static str,
    session: Option<&'a UsageWindow>,
    session_limit: bool,
    week_all: Option<&'a UsageWindow>,
    week_models: &'a [UsageWindow],
    stale: bool,
    error: Option<String>,
    /// Issue #3813: why an excluded row's stored token was not used
    /// (`token expired`, `no oauth token`, `no credentials file`). Only on
    /// such a row.
    #[serde(skip_serializing_if = "Option::is_none")]
    not_refreshed: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_until_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    failure_label: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cached: Option<JsonCachedUsage<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    raw: Option<&'a Raw>,
}

#[derive(Serialize)]
struct JsonCachedUsage<'a> {
    observed_at: Option<i64>,
    age_secs: u64,
    session: Option<&'a UsageWindow>,
    session_limit: bool,
    week_all: Option<&'a UsageWindow>,
    week_models: &'a [UsageWindow],
}

/// The stable interface: one array of Claude rows in display order. Issue
/// #2001 leaves it an array, with no Codex rows: host scripts read it with
/// `.[]` and `.[0]`, and send stderr to `/dev/null`, so an object here would
/// make them report no capacity without a message. Codex rows are in
/// `--summary-json` only. Strings use JSON escaping and are not otherwise
/// cleaned.
pub(super) fn render_json(rows: &[Row]) -> String {
    // Plain structs of strings, numbers and options always serialise.
    serde_json::to_string_pretty(&json_rows(rows)).expect("usage rows serialise to JSON")
}

/// The capacity summary after the table: a blank line, then six lines.
pub(super) fn summary_block(s: &Summary) -> String {
    let mut out = String::from("\n");
    for l in s.text_lines() {
        out.push_str(&l);
        out.push('\n');
    }
    out
}

#[derive(Serialize)]
struct SummaryOutput<'a> {
    at: String,
    profiles: Vec<JsonRow<'a>>,
    summary: Option<&'a Summary>,
    codex: &'a [CodexJsonRow],
}

/// `--summary-json` (issue #1797): `at` as ISO UTC, `profiles` exactly the
/// array of `--json`, the summary, `null` when there is none, and (issue
/// #2001) `codex`, the Codex rows, which `--json` does not hold.
pub(super) fn render_summary_json(
    at: i64,
    rows: &[Row],
    summary: Option<&Summary>,
    codex: &[CodexJsonRow],
) -> String {
    let out = SummaryOutput {
        at: utc_time(at),
        profiles: json_rows(rows),
        summary,
        codex,
    };
    serde_json::to_string_pretty(&out).expect("usage summary serialises to JSON")
}

/// The rows as `--json` prints them.
fn json_rows(rows: &[Row]) -> Vec<JsonRow<'_>> {
    rows.iter()
        .map(|r| JsonRow {
            profile: &r.profile,
            account: (!r.is_excluded()).then_some(r.account.as_str()),
            default: r.default,
            leased_to: r.leased_to.as_deref(),
            live_in: r.live_in.then_some(default_live::LABEL),
            overflow: r.overflow,
            credit_fallback: r.credit_fallback,
            kind: if r.api_key { "api-key" } else { "subscription" },
            sign_in_ends: sign_in_end_text(r.sign_in_ends),
            sign_in_end_cause: r.sign_in_end_cause,
            state: state_label(r),
            source: r.source.map(Source::as_str),
            spend: r.spend.as_str(),
            session: r.report.session.as_ref(),
            session_limit: r.report.session_limit,
            week_all: r.report.week_all.as_ref(),
            week_models: &r.report.week_models,
            stale: r.stale,
            error: r
                .error
                .and_then(ErrorReason::json_error)
                .map(|e| e.into_owned()),
            not_refreshed: super::usage_excluded::not_refreshed(r),
            retry_until_ms: r.retry_until_ms,
            failure_label: r.displayed_failure_label(),
            cached: r.cached.as_ref().map(|(report, age)| JsonCachedUsage {
                observed_at: report.observed_at,
                age_secs: *age,
                session: report.session.as_ref(),
                session_limit: report.session_limit,
                week_all: report.week_all.as_ref(),
                week_models: &report.week_models,
            }),
            raw: r.raw.as_ref(),
        })
        .collect()
}

/// One stderr line per error row. Issue #2271: a not-signed-in row gets
/// none; its reason is already in the row and in the JSON. An excluded row
/// (issue #2218) is not an error.
pub(super) fn error_warnings(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|r| !matches!(r.error, Some(ErrorReason::NotSignedIn(_))))
        .filter(|r| !r.is_excluded())
        .filter_map(|r| {
            r.error.map(|e| {
                format!(
                    "warning: profile \"{}\": {}",
                    sanitize_display(&r.profile, false),
                    e.as_str()
                )
            })
        })
        .collect()
}

/// The notes on where a row's figures came from, printed with `--raw`
/// only. Issue #1844: one line per row that fell back after a direct read
/// failed, naming the fixed reason. Issue #1856: two lines per credits-on
/// direct row, how its spend was read and the redacted `extra_usage` shape.
pub(super) fn source_notes(rows: &[Row]) -> Vec<String> {
    let mut notes = Vec::new();
    for r in rows {
        let name = sanitize_display(&r.profile, false);
        match (r.source, &r.extra_shape) {
            (Some(Source::Fallback), _) => {
                if let Some(why) = r.direct_failure {
                    notes.push(format!(
                        "note: profile \"{name}\": direct read gave {why}; using claude"
                    ));
                }
            }
            // Issue #3726: a kept reading notes only that credits were on;
            // the shape is never written to disk, and with `--spend` such a
            // reading is not served (see `usage_source::cached`).
            (Some(Source::Cached), None) if r.spend == Spend::NotProbed => {
                notes.push(format!(
                    "note: profile \"{name}\": kept reading gave usage credits on; windows cached, spend not probed; no extra_usage shape is kept"
                ));
            }
            (Some(Source::Direct), Some(shape)) => {
                let ending = match r.spend {
                    Spend::Ok | Spend::LimitReached => "spend from claude",
                    Spend::Unknown => "spend probe failed",
                    Spend::NotProbed | Spend::NotApplicable => "spend not probed",
                };
                notes.push(format!(
                    "note: profile \"{name}\": direct read gave usage credits on; windows direct, {ending}"
                ));
                notes.push(format!("note: profile \"{name}\": {}", shape.line()));
            }
            _ => {}
        }
    }
    notes
}

/// SR-10: the fixed line for a profile whose refresh request may have
/// reached the token server but whose answer was not saved: the write
/// failed, the answer was unusable, or it did not arrive before the
/// deadline. Its refresh token on disk may have been retired, so the user
/// has to log in again.
pub(super) fn not_saved_warning(profile: &str) -> String {
    format!(
        "warning: profile \"{}\": token refresh may not have been saved; run claude /login for this profile",
        sanitize_display(profile, false)
    )
}

/// One [`not_saved_warning`] per row whose direct read gave
/// `refresh not saved`, whatever the mode or `--raw`.
pub(super) fn not_saved_warnings(rows: &[Row]) -> Vec<String> {
    rows.iter()
        .filter(|r| r.direct_failure.is_some_and(usage_source::not_saved))
        .map(|r| not_saved_warning(&r.profile))
        .collect()
}

// ---------------------------------------------------------------------------
// Recording
// ---------------------------------------------------------------------------

/// Rows auto-switch may record: the usable and exhausted ones. A spend limit
/// is not tied to the windows, so it is left out.
#[cfg(test)]
pub(super) fn observations(rows: &[Row]) -> Vec<Observation> {
    observations_at(rows, 0)
        .into_iter()
        .map(|(o, _)| o)
        .collect()
}

/// [`observations`], each with how it was read and `at`, when the rows were
/// read (issue #3486).
pub(super) fn observations_at(rows: &[Row], at: i64) -> Vec<(Observation, Taken)> {
    rows.iter()
        // Issue #2218: an excluded row has no reading to record.
        .filter(|r| r.is_login())
        // Issue #1844: a passive row is a stored reading; recording it again
        // would keep it fresh for ever. Issue #3726: so is a cached row.
        .filter(|r| !matches!(r.source, Some(Source::Passive | Source::Cached)))
        .filter_map(|r| {
            let report = recorded_report(&r.report, r.error, r.direct_failure)?;
            let o = observation(&r.profile, &r.account, &report);
            Some((o, taken(r.source, at, r.model_login)))
        })
        .collect()
}

/// What the recorder is given for one probe: its report when it read the
/// login, a `not_logged_in` report when it failed on authentication
/// ([`auth_failed`], issue #3645), else nothing.
fn recorded_report(
    report: &UsageReport,
    error: Option<ErrorReason>,
    direct_failure: Option<&str>,
) -> Option<UsageReport> {
    if error.is_none() && recordable(report) {
        Some(report.clone())
    } else if auth_failed(report, error, direct_failure) {
        Some(UsageReport::empty(UsageState::NotLoggedIn))
    } else {
        None
    }
}

/// Issue #3645: the probe failed on authentication. It found no login it
/// can use (`not_logged_in`, from the direct read or from `claude`), or the
/// row carries a refresh grant the token server rejected (`refresh rejected
/// (http 400)` or `refresh rejected (http 401)`, matched by
/// `usage_direct::reason::refresh_rejected`) as an error. The recorder keeps
/// such a login out of auto-switch until a later probe reads it.
///
/// Issue #3854: the usage read no longer starts a `claude` fallback after a
/// rejected grant, so it no longer gives a row with the rejection as its
/// `direct_failure`. A rejected grant is a `not_logged_in` row from the
/// direct read (`usage_source::not_signed_in`), which the first test
/// counts. After a rejected refresh of an access token that had not
/// expired, a failed read with that token is an error row with its own
/// reason, which counts only as that reason does. The second test is kept
/// for any row that still carries the rejection as its direct failure.
///
/// Nothing else counts: not `refresh failed` (a `429`, a redirect, or a
/// request that never reached the server, such as a failed DNS lookup or
/// connection), not a rate limit, and not a row whose read timed out
/// (`timeout` state), whatever direct failure it carries, since a timeout
/// says nothing about the login. Each of those can pass, and a mark would
/// keep an idle login out until it was probed again.
pub(super) fn auth_failed(
    report: &UsageReport,
    error: Option<ErrorReason>,
    direct_failure: Option<&str>,
) -> bool {
    #[cfg(unix)]
    let rejected = error.is_some()
        && report.state != UsageState::Timeout
        && direct_failure.is_some_and(super::usage_direct::reason::refresh_rejected);
    #[cfg(not(unix))]
    let rejected = {
        let _ = (error, direct_failure);
        false
    };
    report.state == UsageState::NotLoggedIn || rejected
}

/// Issue #3486: a reading from the usage endpoint is stored as `direct`;
/// one through `claude` stays a status-line reading. Only a reading with no
/// error is passed to the recorder.
fn taken(source: Option<Source>, at: i64, login: Option<[u8; 32]>) -> Taken {
    Taken {
        direct: source == Some(Source::Direct),
        live_429: false,
        at: Some(at),
        login,
    }
}

fn recordable(report: &UsageReport) -> bool {
    matches!(
        report.state,
        UsageState::Ok | UsageState::SessionExhausted | UsageState::WeeklyExhausted
    )
}

fn observation(profile: &str, account: &str, report: &UsageReport) -> Observation {
    Observation {
        profile: profile.to_string(),
        account: account.to_string(),
        report: report.clone(),
    }
}

/// The stderr lines for a recording outcome. The not-set-up note is for
/// people (table mode) and only where auto-switch exists.
pub(super) fn persist_messages(outcome: &RecordOutcome, json: bool) -> Vec<String> {
    match outcome {
        RecordOutcome::NotSetUp if json || !cfg!(unix) => Vec::new(),
        RecordOutcome::NotSetUp => {
            vec!["note: auto-switch not set up; usage record not updated".to_string()]
        }
        RecordOutcome::Busy => {
            vec!["auto-switch: state is busy; usage record not updated".to_string()]
        }
        RecordOutcome::SwapInProgress => {
            vec!["auto-switch: swap in progress; usage record not updated".to_string()]
        }
        RecordOutcome::Recorded { moved, .. } => moved
            .iter()
            .map(|p| {
                format!(
                    "auto-switch: profile \"{}\" changed accounts during the probe; its usage was not recorded",
                    sanitize_display(p, false)
                )
            })
            .collect(),
    }
}

/// Records the readings at `now`, after output is printed. Every failure is a
/// warning.
fn persist<'a>(
    store: &ProfileStore,
    observed: impl IntoIterator<Item = (&'a Observation, Taken)>,
    now: i64,
    json: bool,
) {
    let root = store.root();
    let outcome = if !auto_switch::recording_enabled(root) {
        RecordOutcome::NotSetUp
    } else if let Some(var) = env_credential_var(|k| std::env::var_os(k)) {
        eprintln!("auto-switch: {var} is set; usage record not updated");
        return;
    } else {
        let _record = USAGE_RECORD.lock().unwrap_or_else(PoisonError::into_inner);
        match auto_switch::record_taken(root, observed, now) {
            Ok(outcome) => outcome,
            Err(e) => {
                eprintln!("auto-switch: {e}; usage record not updated");
                return;
            }
        }
    };
    for m in persist_messages(&outcome, json) {
        eprintln!("{m}");
    }
}

#[cfg(test)]
#[path = "tests_call_check.rs"]
mod tests_call_check;
