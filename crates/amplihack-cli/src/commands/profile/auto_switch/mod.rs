//! Automatic switching between Claude login profiles (issue #1569).
//!
//! Off by default. When on, a status-line wrapper records each account's
//! usage, a session whose account reaches the threshold has its login swapped
//! for one with quota left (a move, never a copy), nested launches start
//! under a profile with quota left, and a `-p` step that hits its usage limit
//! is rerun under the next profile. See docs/reference/profile-command.md.
//!
//! This file is the interface the rest of amplihack uses. Everything that
//! touches the filesystem is Unix-only; other platforms get no-ops.

#[cfg(unix)]
mod affinity;
#[cfg(unix)]
mod candidate;
#[cfg(unix)]
pub(super) mod capacity;
#[cfg(unix)]
mod capacity_line;
#[cfg(unix)]
pub(super) mod cli;
#[cfg(unix)]
pub(super) mod config;
#[cfg(unix)]
mod exclude;
#[cfg(unix)]
pub(super) mod fsx;
#[cfg(unix)]
mod home_line;
#[cfg(unix)]
pub(super) mod kit;
#[cfg(unix)]
mod liveness;
#[cfg(unix)]
mod mv;
#[cfg(unix)]
mod overflow_inputs;
#[cfg(unix)]
mod own_login;
#[cfg(unix)]
mod per_token;
#[cfg(unix)]
pub(super) mod rerun;
#[cfg(unix)]
mod state;
#[cfg(unix)]
mod statusline;
pub(super) mod statusline_entry;
#[cfg(unix)]
mod swap;
#[cfg(unix)]
pub(super) mod takeover;
#[cfg(unix)]
mod unreadable;
#[cfg(unix)]
mod usage;

#[cfg(all(test, unix))]
mod tests_candidate;
#[cfg(all(test, unix))]
mod tests_capacity;
#[cfg(all(test, unix))]
mod tests_capacity_line;
#[cfg(all(test, unix))]
mod tests_config;
#[cfg(test)]
mod tests_contract;
#[cfg(all(test, unix))]
mod tests_exclude;
#[cfg(all(test, unix))]
mod tests_exhausted_reset;
#[cfg(all(test, unix))]
mod tests_home_line;
#[cfg(all(test, unix))]
mod tests_issue_1804;
#[cfg(all(test, unix))]
mod tests_issue_3301;
#[cfg(all(test, unix))]
mod tests_issue_3495;
#[cfg(all(test, unix))]
mod tests_issue_3645;
#[cfg(all(test, unix))]
mod tests_liveness;
#[cfg(all(test, unix))]
mod tests_mv;
#[cfg(all(test, unix))]
mod tests_own_login;
#[cfg(all(test, unix))]
mod tests_platform_candidate;
#[cfg(all(test, unix))]
mod tests_record;
#[cfg(all(test, unix))]
mod tests_shared_exclude;
#[cfg(all(test, unix))]
mod tests_takeover;
#[cfg(all(test, unix))]
mod tests_unreadable;
#[cfg(all(test, unix))]
mod tests_usage;

use super::ProfileError;
use super::name::ProfileName;
use super::store::ProfileStore;
use super::usage_parse::UsageReport;
use std::path::Path;

/// Set on a launch running under the rerun supervisor, so it does not
/// supervise itself. Removed before Claude starts.
pub const SUPERVISED_ENV: &str = "AMPLIHACK_AUTO_SWITCH_SUPERVISED";

/// For the rotate tests that check the rotator and auto-switch agree on
/// when overflow is used (issue #1606).
#[cfg(all(test, unix))]
pub(super) use candidate::{OverflowPool, Pool, select_with_overflow, way_off};
#[cfg(unix)]
pub use cli::AutoSwitchCommand;
/// File helpers `default_live` reuses for its read-only checks.
#[cfg(unix)]
pub(super) use fsx::{check_root_private, euid, exists, read_bounded_nofollow, writable_by_others};
/// For the session archive's live check (issue #1746).
#[cfg(unix)]
pub(crate) use liveness::claude_config_dirs;
/// For the shared-session liveness tests (issue #1634).
#[cfg(all(test, unix))]
pub(super) use liveness::scan;
#[cfg(all(test, unix))]
pub(super) use overflow_inputs::OverflowInputs;
#[cfg(unix)]
pub(super) use overflow_inputs::login_gap;
#[cfg(unix)]
pub(super) use state::CREDS;
#[cfg(all(test, unix))]
pub(crate) use swap::rerun_owner;
/// Issue #2820: an unreadable process the liveness scan noted, for the
/// rotate log's `unreadable process` lines.
#[cfg(unix)]
pub(super) use unreadable::{Unreadable, Verdict, assignment_name};
#[cfg(all(test, unix))]
pub(super) use usage::{Reading as SwitchReading, ReadingSource};
#[cfg(unix)]
pub(super) use usage::{Window, update_model_week};
#[cfg(unix)]
pub(crate) use {swap::sweep_rerun, usage::reset_or_default};

#[cfg(not(unix))]
#[derive(Debug, clap::Subcommand)]
pub enum AutoSwitchCommand {
    /// Not available on this platform
    Status,
}

/// What a lease check is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A launch; `join` when it inherited the profile from the session whose
    /// `CLAUDE_CONFIG_DIR` is this profile's directory.
    Launch {
        join: bool,
    },
    Login,
    Remove,
}

pub fn handle(store: &ProfileStore, cmd: AutoSwitchCommand) -> anyhow::Result<()> {
    #[cfg(unix)]
    return cli::handle(store, cmd);
    #[cfg(not(unix))]
    {
        let _ = (store, cmd);
        Err(ProfileError::AutoSwitchUnsupported.into())
    }
}

/// The hidden `profile statusline` command; returns the exit code. Without
/// `owner` it is the command in `~/.claude` (issue #1745).
pub fn statusline(root: Option<&str>, owner: Option<&str>) -> i32 {
    #[cfg(unix)]
    return statusline::run(root, owner);
    #[cfg(not(unix))]
    {
        let _ = (root, owner);
        0
    }
}

/// What every `profile statusline` command contains.
const MARKER: &str = "profile statusline";

/// The `statusLine` command `amplihack install` writes into
/// `~/.claude/settings.json` for `exe`: `'<exe>' profile statusline`
/// (issue #1745). An error when `exe` cannot be quoted for `sh`.
pub fn home_statusline_command(exe: &std::path::Path) -> anyhow::Result<String> {
    #[cfg(unix)]
    return Ok(statusline::home_command(exe)?);
    #[cfg(not(unix))]
    {
        let _ = exe;
        anyhow::bail!("the status line is not supported on this platform")
    }
}

/// The running amplihack binary, refused if anyone but the user (or root)
/// can replace it.
pub fn statusline_binary() -> anyhow::Result<std::path::PathBuf> {
    #[cfg(unix)]
    return statusline::installed_binary();
    #[cfg(not(unix))]
    anyhow::bail!("the status line is not supported on this platform")
}

/// `path`, resolved, refused if anyone but the user (or root) can replace it.
pub fn statusline_binary_at(path: &std::path::Path) -> anyhow::Result<std::path::PathBuf> {
    #[cfg(unix)]
    return statusline::trusted_binary(path);
    #[cfg(not(unix))]
    {
        let _ = path;
        anyhow::bail!("the status line is not supported on this platform")
    }
}

/// Refuses an action on `name` while its login is away from home, after
/// finishing any interrupted swap and returning ended sessions. Without a
/// state directory this is one metadata check.
pub fn guard(store: &ProfileStore, name: &ProfileName, action: Action) -> Result<(), ProfileError> {
    #[cfg(unix)]
    {
        if !store.root().join(".auto-switch.d").exists() {
            return Ok(());
        }
        let state = state::State::new(store.root())?;
        swap::guard(&state, name, action)
    }
    #[cfg(not(unix))]
    {
        let _ = (store, name, action);
        Ok(())
    }
}

/// Whether auto-switch holds `name`'s login for it (issue #1700): leased
/// to another session's directory, or recorded as hosted in its own. A
/// state directory or ledger that cannot be read holds nothing.
#[cfg(unix)]
pub fn login_held_elsewhere(store: &ProfileStore, name: &ProfileName) -> bool {
    if !store.root().join(".auto-switch.d").exists() {
        return false;
    }
    let Ok(state) = state::State::new(store.root()) else {
        return false;
    };
    state
        .load_ledger()
        .is_ok_and(|l| l.leased_to(name.as_str()).is_some() || l.hosts.contains_key(name.as_str()))
}

/// Keeps swaps out of a profile between the pre-spawn lease check and the
/// moment Claude's process exists, so liveness scans see the session. Drop it
/// once the spawn returns.
#[must_use = "dropping the hold re-opens the window before the spawn"]
pub struct LaunchHold {
    #[cfg(unix)]
    _lock: Option<state::Lock>,
}

/// [`guard`] for a launch, keeping the state lock held until the returned
/// value is dropped.
pub fn guard_launch(
    store: &ProfileStore,
    name: &ProfileName,
    join: bool,
) -> Result<LaunchHold, ProfileError> {
    #[cfg(unix)]
    {
        if !store.root().join(".auto-switch.d").exists() {
            return Ok(LaunchHold { _lock: None });
        }
        let state = state::State::new(store.root())?;
        let lock = swap::guard_held(&state, name, Action::Launch { join })?;
        Ok(LaunchHold { _lock: lock })
    }
    #[cfg(not(unix))]
    {
        let _ = (store, name, join);
        Ok(LaunchHold {})
    }
}

/// Whether this process's `CLAUDE_CONFIG_DIR` is `dir` (whole canonical
/// paths), i.e. it runs inside the session using that directory.
pub fn inside_session(dir: &Path) -> bool {
    let Some(own) = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) else {
        return false;
    };
    match (
        std::path::PathBuf::from(own).canonicalize(),
        dir.canonicalize(),
    ) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

/// Whether `AMPLIHACK_CLAUDE_AUTO_SWITCH=1` turns the switch on here: the only
/// way to know it is on when the profile root itself cannot be opened.
pub fn env_forces_on() -> bool {
    #[cfg(unix)]
    return config::env_toggle(std::env::var_os(config::TOGGLE_ENV).as_deref())
        == config::EnvToggle::On;
    #[cfg(not(unix))]
    false
}

fn supervised() -> bool {
    std::env::var_os(SUPERVISED_ENV).is_some_and(|v| !v.is_empty())
}

/// For a launch that inherited `inherited`: another profile to use when the
/// switch is on and the account live there is exhausted. Prints one note.
pub fn substitute_nested(store: &ProfileStore, inherited: &ProfileName) -> Option<ProfileName> {
    #[cfg(unix)]
    {
        if supervised() {
            return None; // the supervisor already chose
        }
        let eff = config::effective(store.root());
        if !eff.on {
            return None;
        }
        let state = match state::State::new(store.root()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!(
                    "warning: auto-switch could not check profile {:?}: {e}",
                    inherited.as_str()
                );
                return None;
            }
        };
        let sub = rerun::substitute(store, &state, &eff.config, inherited)?;
        eprintln!(
            "{}",
            rerun::substitution_note(inherited, &sub.reason, &sub.profile)
        );
        per_token::record(&state.root, sub.per_token.as_deref());
        Some(sub.profile)
    }
    #[cfg(not(unix))]
    {
        let _ = (store, inherited);
        None
    }
}

/// `substitute_nested` by name, for `multitask` workstream scripts.
pub fn substitute_name(inherited: &str) -> Option<String> {
    let store = match ProfileStore::from_env() {
        Ok(store) => store,
        Err(e) => {
            if env_forces_on() {
                eprintln!("warning: auto-switch could not open the profile root: {e}");
            }
            return None;
        }
    };
    let name = ProfileName::parse(inherited).ok()?;
    substitute_nested(&store, &name).map(|n| n.to_string())
}

/// Returns logins once a launched Claude has exited. Problems are warnings:
/// the next launch, login or `status` retries.
pub fn return_after_session(dir: &Path) {
    #[cfg(unix)]
    {
        let Some(root) = dir.parent() else {
            return;
        };
        if !root.join(".auto-switch.d").exists() {
            return;
        }
        let result = state::State::new(root).and_then(|s| {
            let _lock = s.lock()?;
            swap::recover(&s).map(|_| ())
        });
        if let Err(e) = result {
            eprintln!("warning: auto-switch could not return logins: {e}");
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// `amplihack claude` / launch: the one-line no-capacity warning on stderr
/// when every account is over the threshold. Never changes the launch.
pub fn launch_warning(args: &[String]) {
    #[cfg(unix)]
    capacity::launch_warning(args, &mut std::io::stderr());
    #[cfg(not(unix))]
    let _ = args;
}

/// `amplihack recipe run`: the one-line no-capacity warning, with the reset
/// time, to `out`. Never refuses the run.
pub fn recipe_warning(out: &mut dyn std::io::Write) {
    #[cfg(unix)]
    capacity::recipe_warning(out);
    #[cfg(not(unix))]
    let _ = out;
}

/// Who holds which login, from the ledger: directory → account live there.
/// Read for marks and attribution in `profile usage`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LeaseView {
    pub hosts: std::collections::BTreeMap<String, String>,
}

impl LeaseView {
    /// The account whose login is in directory `dir`.
    pub fn account_in<'a>(&'a self, dir: &'a str) -> &'a str {
        self.hosts.get(dir).map_or(dir, String::as_str)
    }

    /// The directory account `name` is live in, other than its own.
    pub fn leased_to(&self, name: &str) -> Option<&str> {
        self.hosts
            .iter()
            .find(|(dir, live)| live.as_str() == name && dir.as_str() != name)
            .map(|(dir, _)| dir.as_str())
    }
}

/// What `profile usage` saw in one profile directory, and the account it
/// believed was live there when it probed.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    pub profile: String,
    pub account: String,
    pub report: UsageReport,
}

/// Issue #3486: how and when an [`Observation`] was read. The default is a
/// reading through `claude`, timed when it is recorded.
#[cfg_attr(not(unix), allow(dead_code))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Taken {
    /// Read from the usage endpoint itself, so stored as `direct`.
    pub direct: bool,
    /// Issue #4155: the live rotator read fell back after HTTP 429.
    pub live_429: bool,
    /// When it was read, epoch seconds. A time after the recording is
    /// recorded as the time of recording.
    pub at: Option<i64>,
    /// The login that produced the model windows, when it could be bound.
    pub login: Option<[u8; 32]>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordOutcome {
    /// Auto-switch is off and has no state directory: nothing was created.
    NotSetUp,
    /// Another process held the state lock.
    Busy,
    /// A swap journal exists; recovery is left to launches and the status line.
    SwapInProgress,
    /// `written`: accounts whose reading was updated. `moved`: profiles whose
    /// live account changed while they were probed, so were not recorded.
    Recorded {
        written: Vec<String>,
        moved: Vec<String>,
    },
}

/// Issue #3645: `profile login` signed `name` in again, so a failed-probe
/// mark on its login ends. Nothing happens without a record to change. A
/// state lock that stays busy, or a write that fails, is a warning: the mark
/// then ends at the login's next probe.
pub fn signed_in(store: &ProfileStore, name: &ProfileName) {
    let Ok(state) = state::State::new(store.root()) else {
        return;
    };
    if !fsx::exists(&state.dir.join(state::PROBE_FAILED)) {
        return;
    }
    let cleared = match state.try_lock(statusline::LOCK_WAIT) {
        Ok(Some(_lock)) => state.clear_probe_failed(name.as_str()),
        Ok(None) => Err(ProfileError::AutoSwitchInvariant(
            "the state is busy".to_string(),
        )),
        Err(e) => Err(e),
    };
    if let Err(e) = cleared {
        eprintln!(
            "auto-switch: warning: {e}; profile {:?} stays out of the selection until its next probe reads it",
            name.as_str()
        );
    }
}

/// Whether readings may be recorded under `root`: the effective setting is
/// on, or the state directory already exists (the status line's gate).
pub fn recording_enabled(root: &Path) -> bool {
    #[cfg(unix)]
    return config::effective(root).on || fsx::exists(&root.join(state::DIR));
    #[cfg(not(unix))]
    {
        let _ = root;
        false
    }
}

/// The ledger's leases, read without the lock. `None` without a state
/// directory. The root and state directory must pass the same trust checks
/// as every other state read.
pub fn lease_view(root: &Path) -> Result<Option<LeaseView>, ProfileError> {
    #[cfg(unix)]
    {
        if !fsx::exists(&root.join(state::DIR)) {
            return Ok(None);
        }
        let state = state::State::new(root)?;
        fsx::check_root_private(&state.root)
            .map_err(|e| ProfileError::AutoSwitchInvariant(format!("profile root {e}")))?;
        fsx::check_private_dir(&state.dir)
            .map_err(|e| ProfileError::AutoSwitchInvariant(format!("{}: {e}", state::DIR)))?;
        let ledger = state.load_ledger()?;
        Ok(Some(LeaseView {
            hosts: ledger
                .hosts
                .into_iter()
                .map(|(dir, h)| (dir, h.live))
                .collect(),
        }))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Ok(None)
    }
}

/// One account's reading as [`usage_view`] gives it to the capacity
/// governor (issue #1811). Each window is `(used percentage, resets_at)`.
#[derive(Debug, Clone, Copy)]
pub struct UsageViewReading {
    pub five_hour: Option<(f64, i64)>,
    pub seven_day: Option<(f64, i64)>,
    pub observed_at: i64,
    /// [`usage::Reading::no_session_window`] (issue #1818): a week window
    /// and no session window. The stored reading cannot tell a plan with no
    /// session limit from a session window that was not recorded, so the
    /// governor labels this `no session window`, as `rotate status` does.
    pub no_session_window: bool,
}

/// Readings by account for [`usage_view`].
pub type UsageView = std::collections::BTreeMap<String, UsageViewReading>;

/// Readings by account from `usage.json`, read without the lock, for the
/// capacity governor (issue #1811). `None` without a state directory. The
/// same trust checks as [`lease_view`]; nothing is created or written.
pub fn usage_view(root: &Path) -> Result<Option<UsageView>, ProfileError> {
    #[cfg(unix)]
    {
        if !fsx::exists(&root.join(state::DIR)) {
            return Ok(None);
        }
        let state = state::State::new(root)?;
        fsx::check_root_private(&state.root)
            .map_err(|e| ProfileError::AutoSwitchInvariant(format!("profile root {e}")))?;
        fsx::check_private_dir(&state.dir)
            .map_err(|e| ProfileError::AutoSwitchInvariant(format!("{}: {e}", state::DIR)))?;
        let window = |w: Option<usage::Window>| w.map(|w| (w.used_percentage, w.resets_at));
        Ok(Some(
            state
                .try_load_usage()?
                .accounts
                .into_iter()
                .map(|(account, r)| {
                    let view = UsageViewReading {
                        no_session_window: r.no_session_window(),
                        five_hour: window(r.five_hour),
                        seven_day: window(r.seven_day),
                        observed_at: r.observed_at,
                    };
                    (account, view)
                })
                .collect(),
        ))
    }
    #[cfg(not(unix))]
    {
        let _ = root;
        Ok(None)
    }
}

/// [`usage::plausible`] for the capacity governor (issue #1811), as
/// `(used percentage, resets_at)`: `None` for a non-finite percentage or a
/// reset more than one day before or eight days after `now`, and the
/// percentage clamped to 0 to 100 otherwise. The governor and the rotator
/// share this plausibility rule. It is not the whole of the rotator's test:
/// [`fresh_reading`] also rejects a reading older than its `max_age`, and the
/// governor applies its own age limit, `governor.max_reading_age_secs`.
#[cfg(unix)]
pub fn plausible_window(pct: f64, resets_at: i64, now: i64) -> Option<(f64, i64)> {
    usage::plausible(pct, resets_at, now).map(|w| (w.used_percentage, w.resets_at))
}

/// Issue #1844: the stored reading for the account whose login is in
/// directory `dir`, when it was observed no more than `max_age` seconds
/// before `now` (and not after it), with each window that passes
/// [`usage::plausible`]. `None` without auto-switch state, a reading, or a
/// plausible window, and when anything cannot be read. Read-only and
/// silent: it never creates state, takes the lock or prints.
#[cfg(unix)]
pub fn fresh_reading(root: &Path, dir: &str, max_age: i64, now: i64) -> Option<FreshReading> {
    if max_age <= 0 {
        return None;
    }
    StoredUsage::load(root)?.reading(dir, max_age, now)
}

/// A read-only view of the account mapping and usage file for one decision.
#[cfg(unix)]
pub(super) struct StoredUsage {
    ledger: state::Ledger,
    file: state::UsageFile,
}

#[cfg(unix)]
impl StoredUsage {
    pub(super) fn load(root: &Path) -> Option<Self> {
        let state = state::State::new(root).ok()?;
        if !state.exists() {
            return None;
        }
        fsx::check_root_private(&state.root).ok()?;
        fsx::check_private_dir(&state.dir).ok()?;
        Some(Self {
            ledger: state.load_ledger().ok()?,
            file: state.try_load_usage().ok()?,
        })
    }

    pub(super) fn reading(&self, dir: &str, max_age: i64, now: i64) -> Option<FreshReading> {
        let r = self.file.accounts.get(self.ledger.account_in(dir))?;
        let age = now.checked_sub(r.observed_at)?;
        if !(0..=max_age).contains(&age) {
            return None;
        }
        let ok = |w: Option<Window>| {
            w.and_then(|w| usage::plausible(w.used_percentage, w.resets_at, now))
        };
        let (session, week) = (ok(r.five_hour), ok(r.seven_day));
        let week_models: Vec<_> = r
            .week_models
            .iter()
            .filter(|m| {
                m.observed_at <= now
                    && m.resets_at.is_some_and(|reset| {
                        reset > now && usage::plausible(m.used_percentage, reset, now).is_some()
                    })
            })
            .cloned()
            .collect();
        (session.is_some() || week.is_some() || !week_models.is_empty()).then_some(FreshReading {
            session,
            week,
            week_models,
            // The same test as [`no_session_window_profiles`]; a stored session
            // window dropped as implausible is unknown, not absent.
            no_session_window: r.no_session_window() && week.is_some(),
            observed_at: r.observed_at,
            direct: r.source == usage::ReadingSource::Direct,
        })
    }

    /// Open model windows of the reading [`Self::reading`] gives for `dir`,
    /// the reading `profile usage` shows, that may stand for `login`.
    ///
    /// Issue #3689: a week with no recorded login is kept. The status line
    /// records no login while the login is live, because its credential is
    /// then in the live home and not in `dir`. A week recorded for another
    /// login is dropped, so a replaced login's weeks never stand for its
    /// replacement (issue #3670).
    pub(super) fn model_weeks(
        &self,
        dir: &str,
        login: [u8; 32],
        now: i64,
    ) -> Vec<usage::ModelWeek> {
        self.reading(dir, i64::MAX, now)
            .into_iter()
            .flat_map(|r| r.week_models)
            .filter(|m| m.login.is_none_or(|seen| seen == login))
            .collect()
    }
}

/// Issue #4031: removes the model weeks stored for the login in `dir` that
/// were observed before `before`, from before its owner had the allowance
/// reset. Whether any went. The caller holds the state lock.
#[cfg(unix)]
pub(super) fn forget_model_weeks(
    root: &Path,
    dir: &str,
    before: i64,
) -> Result<bool, ProfileError> {
    let state = state::State::new(root)?;
    if !state.exists() {
        return Ok(false);
    }
    let ledger = state.load_ledger()?;
    let mut file = state.try_load_usage()?;
    let Some(reading) = file.accounts.get_mut(ledger.account_in(dir)) else {
        return Ok(false);
    };
    let stored = reading.week_models.len();
    reading.week_models.retain(|w| w.observed_at >= before);
    if reading.week_models.len() == stored {
        return Ok(false);
    }
    state.save_usage(&file)?;
    Ok(true)
}

/// The plausible windows of a fresh stored reading (issue #1844).
#[derive(Debug, Clone, PartialEq)]
pub struct FreshReading {
    pub session: Option<Window>,
    pub week: Option<Window>,
    pub week_models: Vec<usage::ModelWeek>,
    /// Issue #1818: the reading has a week window and no session window, so
    /// it has no session limit.
    pub no_session_window: bool,
    /// When the status line stored the reading, epoch seconds.
    pub observed_at: i64,
    /// Issue #3486: read from the usage endpoint itself and stored as
    /// `direct`, not taken from Claude's status line.
    pub direct: bool,
}

/// Issue #1818: the profiles among `names` whose stored reading has a week
/// window and no session window, sorted. Read-only: it never creates state,
/// takes the lock or writes, and any failure (no state, an unsafe or damaged
/// `usage.json`) gives an empty list without printing anything.
pub fn no_session_window_profiles(root: &Path, names: &[&str]) -> Vec<String> {
    #[cfg(unix)]
    {
        let Ok(state) = state::State::new(root) else {
            return Vec::new();
        };
        if !state.exists() {
            return Vec::new();
        }
        let Ok(file) = state.try_load_usage() else {
            return Vec::new();
        };
        let mut out: Vec<String> = file
            .accounts
            .iter()
            .filter(|(name, r)| r.no_session_window() && names.contains(&name.as_str()))
            .map(|(name, _)| name.clone())
            .collect();
        out.sort();
        out
    }
    #[cfg(not(unix))]
    {
        let _ = (root, names);
        Vec::new()
    }
}

/// The `rotate status` line `no session window: <names>` for the profiles
/// among `names` that [`no_session_window_profiles`] lists, or `None` when
/// there are none. Read-only. It does not say "no session limit": the stored
/// reading cannot tell a plan with none from a session window that was not
/// recorded.
pub fn no_session_window_line(root: &Path, names: &[String]) -> Option<String> {
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let free = no_session_window_profiles(root, &names);
    if free.is_empty() {
        return None;
    }
    let free: Vec<String> = free
        .iter()
        .map(|n| super::usage_cmd::sanitize_display(n, false))
        .collect();
    Some(format!("no session window: {}", free.join(", ")))
}

/// Records observations as status-line readings, timed when they are
/// recorded: [`record_taken`] with the default [`Taken`].
#[cfg(test)]
pub fn record_usage(root: &Path, observed: &[Observation]) -> Result<RecordOutcome, ProfileError> {
    let observed = observed.iter().map(|o| (o, Taken::default()));
    record_taken(root, observed, fsx::now())
}

/// Records observations of `profile usage` and the rotator at `now`, which
/// is the cycle's clock in the rotator (issue #4097). Takes the lock
/// for a bounded wait, never runs swap recovery, re-checks each profile's
/// live account under the lock, applies the status-line bounds, keeps a
/// stored window that has not reset when only the other one was read, and
/// writes `usage.json` at most once. Below the rotator's peak, only fresh
/// model increases and newly observed current model windows are recorded.
/// An unreadable rotate ledger leaves stored model windows intact.
/// Issue #3486: a direct read is stored as `direct`, at the time it was read.
pub fn record_taken<'a>(
    root: &Path,
    observed: impl IntoIterator<Item = (&'a Observation, Taken)>,
    now: i64,
) -> Result<RecordOutcome, ProfileError> {
    #[cfg(unix)]
    return record_taken_at(root, observed, now);
    #[cfg(not(unix))]
    {
        let _ = (root, observed, now);
        Ok(RecordOutcome::NotSetUp)
    }
}

#[cfg(all(test, unix))]
fn record_usage_at(
    root: &Path,
    observed: &[Observation],
    now: i64,
) -> Result<RecordOutcome, ProfileError> {
    record_taken_at(root, observed.iter().map(|o| (o, Taken::default())), now)
}

#[cfg(unix)]
fn record_taken_at<'a>(
    root: &Path,
    observed: impl IntoIterator<Item = (&'a Observation, Taken)>,
    now: i64,
) -> Result<RecordOutcome, ProfileError> {
    use super::rotate::{decide::Probed, ledger::RotateState};
    use super::usage_older::{above, answer_older, repeats};
    use super::usage_parse::UsageWindow;
    use usage::{Reading, ReadingSource, Window};
    if !recording_enabled(root) {
        return Ok(RecordOutcome::NotSetUp);
    }
    let state = state::State::new(root)?;
    let Some(_lock) = state.try_lock(statusline::LOCK_WAIT)? else {
        return Ok(RecordOutcome::Busy);
    };
    if state.load_journal()?.is_some() {
        return Ok(RecordOutcome::SwapInProgress);
    }
    let ledger = state.load_ledger()?;
    let high_water = RotateState::new(root)
        .load_ledger()
        .map(|ledger| ledger.map(|ledger| ledger.high_water));
    if let Err(e) = &high_water {
        eprintln!("warning: could not read the rotate ledger for usage recording ({e})");
    }
    let bounded = |w: &UsageWindow| usage::plausible(w.used_percentage, w.resets_at?, now);
    let still_valid = |w: Option<Window>| w.filter(|w| w.resets_at > now);
    let mut file = None;
    let mut failed: Option<state::ProbeFailedFile> = None;
    let mut failed_changed = false;
    let (mut written, mut moved) = (Vec::new(), Vec::new());
    for (o, taken) in observed {
        if ledger.account_in(&o.profile) != o.account {
            moved.push(o.profile.clone());
            continue;
        }
        // Issue #3486: the time it was read, never later than now. The
        // bounds and the reset checks stay at the time of recording.
        let observed_at = taken.at.map_or(now, |at| at.min(now));
        let report = &o.report;
        // Issue #3645: a probe that failed on authentication names the
        // login in `probe-failed.json`; any probe that read it removes it.
        // A damaged file is rewritten from this batch, so it does not stay
        // damaged while every probe reads its login.
        let failed = failed.get_or_insert_with(|| {
            state.try_load_probe_failed().unwrap_or_else(|e| {
                eprintln!("auto-switch: warning: {e}; the file is rewritten from these probes");
                failed_changed = true;
                state::ProbeFailedFile::default()
            })
        });
        if report.state == super::usage_parse::UsageState::NotLoggedIn {
            // A login lent to another directory leaves its own directory
            // empty, so a probe there finds no login while the login itself
            // is healthy and in use. Only a probe of the directory holding
            // the login says anything about it.
            if ledger
                .leased_to(&o.account)
                .is_none_or(|host| host == o.profile)
            {
                failed.accounts.insert(o.account.clone(), observed_at);
                failed_changed = true;
            }
            continue;
        }
        failed_changed |= failed.accounts.remove(&o.account).is_some();
        let preserve_models = match &high_water {
            Ok(Some(high)) => high.below_aggregate(&o.profile, &Probed::from_report(report), now),
            Ok(None) => false,
            Err(_) => true,
        };
        let five_hour = report.session.as_ref().and_then(bounded);
        let seven_day = report.week_all.as_ref().and_then(bounded);
        let read_week = seven_day;
        let file = file.get_or_insert_with(|| state.load_usage_or_warn());
        let old = file.accounts.get(&o.account);
        // Issue #3431: a text answer older than the stored reading. Its model
        // weeks are as old as its other figures.
        let fig = |w: Option<Window>| w.map(|w| (w.used_percentage, Some(w.resets_at)));
        let figures = |s, w| [fig(s), fig(w)];
        let stored = old.map(|r| figures(still_valid(r.five_hour), still_valid(r.seven_day)));
        let read = figures(five_hour, seven_day);
        let old_text = !taken.direct && stored.is_some_and(|s| answer_older(s, read, now));
        // Issue #4031: a direct reading with a lower all-models week in the
        // same window follows a reset, so the stored model figures from
        // before it go. A login with a recorded peak above the reading keeps
        // them until a second one (`reset_seen.rs`).
        let reset = taken.direct
            && !preserve_models
            && old.is_some_and(|old| old.observed_at <= observed_at)
            && stored.is_some_and(|stored| above(stored[1], read[1]));
        let since_reset = old.filter(|_| reset).cloned().map(|mut old| {
            old.week_models.retain(|w| w.observed_at >= observed_at);
            old
        });
        let old = since_reset.as_ref().or(old);
        // The stored windows still open stay, so that an old answer is not
        // kept as the newest reading. It only gives an open window where the
        // stored one has ended or was never read; when it gives none, the
        // stored reading stands with its own time and source.
        let unless_kept = |new: Option<Window>, stored: Option<Window>| {
            new.filter(|w| !old_text || (w.resets_at > now && still_valid(stored).is_none()))
        };
        let five_hour = unless_kept(five_hour, old.and_then(|r| r.five_hour));
        let seven_day = unless_kept(seven_day, old.and_then(|r| r.seven_day));
        let week_models: Vec<_> = report
            .week_models
            .iter()
            .filter(|w| high_water.is_ok() && !old_text && w.used_percentage.is_finite())
            .map(|w| usage::ModelWeek {
                label: w.label.clone(),
                used_percentage: w.used_percentage.clamp(0.0, 100.0),
                resets_at: w.resets_at,
                observed_at,
                login: taken.login,
                all_models: read_week,
            })
            .collect();
        if five_hour.is_none() && seven_day.is_none() && week_models.is_empty() {
            continue;
        }
        let reading = Reading {
            // Issue #1818: a reading with no session limit keeps a stored
            // session window until its reset passes. A 0%, reset-less
            // reading may be stale, and a live window that contradicts
            // it is the cautious answer; the cost is at most one
            // five-hour window in which the login is passed over.
            five_hour: five_hour.or_else(|| still_valid(old.and_then(|r| r.five_hour))),
            seven_day: seven_day.or_else(|| still_valid(old.and_then(|r| r.seven_day))),
            week_models,
            observed_at,
            // A `/usage` or `get_usage` reading means the same as a
            // status-line one. Issue #3486: a direct read is told apart,
            // and every reader treats it as a status-line reading. The
            // format changed with it: a build from before `direct` cannot
            // read the file until it is rewritten without one (see
            // `state::VERSION`).
            source: if taken.direct {
                ReadingSource::Direct
            } else {
                ReadingSource::Statusline
            },
        };
        // Issue #4155: the reader records before the watch sees the answer.
        // Keep the time and source of repeated figures under the same lock.
        // A new or higher model week still has its own observation time.
        let repeat = taken.live_429 && stored.is_some_and(|s| repeats(s, read, now));
        let (mut merged, model_changed) =
            usage::merge_model_observations(old, reading, now, preserve_models || repeat);
        if repeat && let Some(previous) = old {
            if !model_changed {
                continue;
            }
            merged = Reading {
                week_models: merged.week_models,
                ..previous.clone()
            };
        }
        if five_hour.is_none() && seven_day.is_none() && !model_changed {
            continue;
        }
        file.accounts.insert(o.account.clone(), merged);
        written.push(o.account.clone());
    }
    let file = file.filter(|_| !written.is_empty());
    // `usage.json` first: a failure to save the failed-probe record must not
    // lose this batch's readings.
    if let Some(file) = &file {
        state.save_usage(file)?;
    }
    let failed_saved = match failed.filter(|_| failed_changed) {
        Some(failed) => state.save_probe_failed(&failed),
        None => Ok(()),
    };
    if let Some(file) = file {
        // Issue #2885: `profile usage` is where the capacity warning
        // sends the user, so the Keychain cause is said here, on stderr.
        for note in capacity::refresh(&state, &file, &ledger, "usage") {
            eprintln!("{note}");
        }
    }
    failed_saved?;
    Ok(RecordOutcome::Recorded { written, moved })
}

#[cfg(test)]
mod tests_issue_2136;
