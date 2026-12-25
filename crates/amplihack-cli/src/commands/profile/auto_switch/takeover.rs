//! Capacity waits for steps another login could take over (issue #1801).
//!
//! [`could_take_over`] decides when a limit is seen whether a capacity wait
//! may start. It applies only the candidate rules that cannot change during a
//! wait, because a login over its threshold may recover.
//! [`capacity_candidate`] decides during the wait: it is the full auto-switch
//! choice over readings taken since the wait began.
//!
//! Nothing here writes a file, makes a network or `/usage` call, or prints.
//! The rotator check briefly takes the external rotator's `.rotator/lock`
//! when it is free; see `rotate::daemon::running`. Every read error gives
//! `false` or `None`, so a step keeps its skip or stays on its wait.
//!
//! The issue's other trigger, a rotator cycle on record, is left out on
//! purpose: rotation needs stored profiles, so the store check covers it.
//! Every step also needs a rotator that is running with auto-switch on: see
//! [`home_check`] and [`profile_check`]. A running rotator with auto-switch
//! off stays idle, so it cannot end a wait and does not count.

use super::config::{self, Config, FileState};
use super::fsx;
use super::overflow_inputs::OverflowInputs;
use super::own_login::OwnLogins;
use super::rerun::{KeyAlert, Pick, login_ready, nested_candidate, silent_candidate};
use super::state::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::store::ProfileStore;
use std::collections::BTreeSet;
use std::path::Path;

/// How far ahead of the wait's clock a reading may be stamped.
const FUTURE_MARGIN: i64 = 60;

/// The profile the rotate ledger says is live in `$HOME/.claude`.
fn live_profile(store: &ProfileStore) -> Option<String> {
    RotateState::new(store.root())
        .load_ledger()
        .inspect_err(|_| tracing::debug!("takeover: the rotate ledger could not be read"))
        .ok()??
        .live
}

/// The takeover check for a step on the login in `$HOME/.claude`. Only a
/// rotator cycle or a login change can end such a step's wait, so the check
/// holds only while a rotator is running with auto-switch on, and another
/// stored login could take over from the profile live there. A running
/// rotator with auto-switch off is idle: it records no cycle and makes no
/// swap, so it does not count. Since #2911 a usage limit waits whatever this
/// answers; it now gates only a bare 429 ([`plan::rate_limit_capacity`]),
/// which goes back to the recipe runner when no login could take over. The
/// store is read only when the check is called, which is when that 429 is seen.
///
/// [`plan::rate_limit_capacity`]: crate::commands::profile::limit_wait::plan::rate_limit_capacity
pub(crate) fn home_check(store: Option<ProfileStore>) -> Box<dyn Fn() -> bool> {
    Box::new(move || {
        store.as_ref().is_some_and(|s| {
            rotate::daemon::rotating(s.root())
                && could_take_over(Some(s), live_profile(s).as_deref())
        })
    })
}

/// The takeover check for a step that inherited profile `own`. No `/usage`
/// probe is made, so that step's wait ends only on a fresh reading, a rotator
/// cycle, a login change in its own directory or its own reset. In an
/// unattended recipe run no rotator starts and a `claude -p` step has no
/// status line, so without a running rotator nothing may record a reading and
/// the wait would run to its maximum. The check therefore holds only while a
/// rotator is running with auto-switch on, as [`home_check`] does. Since #2911 it
/// gates only a bare 429, never a usage limit, which waits regardless.
pub(crate) fn profile_check(store: &ProfileStore, own: &str) -> bool {
    rotate::daemon::rotating(store.root()) && could_take_over(Some(store), Some(own))
}

/// Another account could take over from a step whose own login is `own`: the
/// inherited profile, or the profile live in `$HOME/.claude`. With none, the
/// login in `$HOME/.claude` is unknown and two accounts must be eligible.
pub(crate) fn could_take_over(store: Option<&ProfileStore>, own: Option<&str>) -> bool {
    could_take_over_at(
        store,
        own,
        crate::commands::profile::usage_cmd::home_dir().as_deref(),
    )
}

/// [`could_take_over`] with the home directory given (`None`: nothing
/// outside the store is read), so a test never reads the real `$HOME`.
pub(super) fn could_take_over_at(
    store: Option<&ProfileStore>,
    own: Option<&str>,
    home: Option<&Path>,
) -> bool {
    store.is_some_and(|s| another_login(s, own, home).unwrap_or(false))
}

/// A stored profile on another account than `own` that the selection could
/// choose once its readings allow: not excluded, no failed login probe (issue
/// #3645, `probe-failed.json`), a plan login or a usable overflow profile ([`OverflowPool::could_select`]), and
/// passing the login checks ([`login_ready`]). Both rules are the ones
/// `nested_candidate` applies, read from the same [`OverflowInputs`], so an
/// unmarked API-key profile never counts (issue #1804) and the check never
/// counts a login the probe could not choose. `None` on any read error, so a
/// bare 429 then starts no wait.
///
/// [`OverflowPool::could_select`]: super::candidate::OverflowPool::could_select
fn another_login(store: &ProfileStore, own: Option<&str>, home: Option<&Path>) -> Option<bool> {
    // Issue #3695: with the shared exclude file's names, as the rotator.
    let cfg = match config::read(store.root()) {
        FileState::Valid(c) => config::with_shared(c, store.root()),
        FileState::Missing => config::with_shared(Config::default(), store.root()),
        FileState::Corrupt => {
            tracing::debug!("auto-switch config is unreadable; no takeover check");
            return None;
        }
    };
    let overflow = OverflowInputs::load_at(store.root(), &cfg, fsx::now(), home);
    // The same home for the Keychain lookups as for everything else here.
    another_login_in(store, own, &cfg, &overflow, &OwnLogins::new(store, home))
}

/// [`another_login`] with the config and overflow inputs already read, so a
/// test can give the overflow gate. The home is the process's own.
#[cfg(test)]
pub(super) fn another_login_with(
    store: &ProfileStore,
    own: Option<&str>,
    cfg: &Config,
    overflow: &OverflowInputs,
) -> Option<bool> {
    let home = crate::commands::profile::usage_cmd::home_dir();
    let logins = OwnLogins::new(store, home.as_deref());
    another_login_in(store, own, cfg, overflow, &logins)
}

/// [`another_login`] over inputs already read; `logins` answers whether
/// each profile holds a login of its own.
fn another_login_in(
    store: &ProfileStore,
    own: Option<&str>,
    cfg: &Config,
    overflow: &OverflowInputs,
    logins: &OwnLogins<'_>,
) -> Option<bool> {
    let state = State::new(store.root())
        .inspect_err(|_| tracing::debug!("takeover: the auto-switch state could not be opened"))
        .ok()?;
    // An unreadable rotate ledger starts no wait, as before (#3997: it is
    // read for nothing else here).
    RotateState::new(&state.root)
        .load_ledger()
        .inspect_err(|_| tracing::debug!("takeover: the rotate ledger could not be read"))
        .ok()?;
    let hosts = state
        .load_ledger()
        .inspect_err(|_| tracing::debug!("takeover: the auto-switch ledger could not be read"))
        .ok()?;
    let names = store
        .list()
        .inspect_err(|_| tracing::debug!("takeover: the stored logins could not be listed"))
        .ok()?;
    let pool = overflow.pool();
    // Issue #3645: a login whose last probe failed on authentication is one
    // the selection refuses, so it is no reason to start a wait. A damaged
    // record leaves none out, as in the selection.
    let failed = state
        .try_load_probe_failed()
        .inspect_err(|e| tracing::debug!(op = "takeover probe-failed", error = %e))
        .map(|f| f.accounts)
        .unwrap_or_default();
    let accounts: BTreeSet<&str> = names
        .iter()
        .filter_map(|n| ProfileName::parse(n).ok().map(|p| (n, p)))
        .filter(|(n, p)| {
            !failed.contains_key(n.as_str())
                && !cfg.exclude.iter().any(|e| e == p)
                && pool.could_select(p)
                && login_ready(&state, overflow, logins, p)
        })
        .map(|(n, _)| hosts.account_in(n))
        .collect();
    Some(match own {
        Some(o) => accounts.iter().any(|a| *a != hosts.account_in(o)),
        // One eligible account may be the very login in `$HOME/.claude`.
        None => accounts.len() >= 2,
    })
}

/// A reading stamped `observed_at` was taken during a wait that began at
/// `start`, and is not stamped implausibly far ahead of `now`.
pub(super) fn is_fresh(observed_at: i64, start: i64, now: i64) -> bool {
    start < observed_at && observed_at <= now.saturating_add(FUTURE_MARGIN)
}

/// The profile auto-switch would choose now for a step that inherited
/// `inherited`, from readings taken since `start` only: a profile with an
/// older reading, or none, has shown nothing during this wait.
///
/// The same candidate rules as `rerun::nested_candidate`, narrowed by the
/// freshness skip above. `alert` is the caller's, because this has two
/// callers that want different things of it (issue #2694):
///
/// - the wait's probe passes [`KeyAlert::Silent`], since over a multi-hour
///   wait it asks after every write to the files the wait watches, and the
///   held-key ALERT, the rotate-log line and the key-held marker write would
///   repeat for hours in the step's stderr;
/// - the retry's single selection once the wait is over passes
///   [`KeyAlert::Write`], as it did before #2694: it runs once and it is the
///   call that moves the step, so its held-back key is worth a line.
///
/// Its reads are bounded: the effective configuration, the auto-switch
/// ledger, the readings, a listing of the profile root, and the overflow
/// inputs, which resolve each stored profile's kind and read the rotate
/// ledger and the overflow gate. Each candidate costs one
/// further `stat` for its login file; on macOS a candidate without one is
/// resolved once more through `kind::Ctx`, which is where the Keychain is
/// asked (issue #2885).
pub(super) fn capacity_candidate(
    store: &ProfileStore,
    state: &State,
    inherited: &ProfileName,
    start: i64,
    now: i64,
    alert: KeyAlert,
) -> Option<Pick> {
    let eff = config::effective(store.root());
    if !eff.on {
        return None;
    }
    // A refused readings file — wrong mode, a symlink, over the size bound,
    // an unparsable account key — is indistinguishable here from no
    // readings, so takeover goes quiet and says so only in a debug log.
    // Refusing to parse it is the right posture; a diagnostic the user sees
    // is issue #2728, which this probe makes more pressing by asking on every
    // wait kind.
    let ledger = state
        .load_ledger()
        .inspect_err(|_| tracing::debug!("takeover: the auto-switch ledger could not be read"))
        .ok()?;
    let readings = state
        .try_load_usage()
        .inspect_err(|_| tracing::debug!("takeover: the usage readings could not be read"))
        .ok()?
        .accounts;
    let profiles: Vec<ProfileName> = store
        .list()
        .inspect_err(|_| tracing::debug!("takeover: the stored logins could not be listed"))
        .ok()?
        .iter()
        .filter_map(|n| ProfileName::parse(n).ok())
        .collect();
    let stale: Vec<String> = profiles
        .iter()
        .map(ProfileName::to_string)
        .filter(|n| {
            !readings
                .get(n)
                .is_some_and(|r| is_fresh(r.observed_at, start, now))
        })
        .collect();
    let pick = match alert {
        KeyAlert::Silent => silent_candidate(
            state,
            &ledger,
            &profiles,
            &readings,
            &eff.config,
            inherited.as_str(),
            &stale,
        ),
        KeyAlert::Write => nested_candidate(
            state,
            &ledger,
            &profiles,
            &readings,
            &eff.config,
            inherited.as_str(),
            &stale,
        ),
    };
    pick.filter(|p| p.profile != *inherited)
}

#[cfg(test)]
#[path = "tests_issue_3537.rs"]
mod tests_issue_3537;
