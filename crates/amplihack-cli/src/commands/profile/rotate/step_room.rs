//! Issue #3981: whether a login's stored reading shows no room now, for the
//! pin gate and the auto-switch readers.
//!
//! Issue #3997: no reader acts on a stored mark. A login is passed over only
//! for its reading, a limit event of this cycle or a call declined this
//! cycle; on a host with no running rotator, the stored reading in
//! `usage.json`, which Claude's status line and `profile usage` record, is
//! the reading these readers have.

use super::super::spend_blocks::{SESSION_LIMIT, WEEK_LIMIT};
use crate::commands::profile::auto_switch::kit::{
    Reading, ReadingSource, State, Window, plausible,
};
use crate::commands::profile::name::ProfileName;
use std::path::Path;

/// A full window a stored reading shows: its limit kind token
/// (`session_limit` or `week_limit`) and its stated reset.
pub(crate) type FullWindow = (&'static str, i64);

/// Issue #3981: the stored reading of `name` in `usage.json` under `root`
/// shows no room now: the full window's kind and its stated reset. `None`
/// when the reading shows room, when there is no reading, and when the
/// auto-switch state cannot be read.
///
/// The reading is read under the bounds rule every reader of the file uses
/// (`usage::plausible`), and none stamped after `now` counts. A window
/// counts when it is at 100% and its stated reset is after `now`: use only
/// rises within a window, so such a login cannot serve until that reset,
/// however old the reading. In a usage-limit failure the five-hour window
/// was set to 100% from a step's message, so only its week counts (as in
/// `stored_full`). A model's own week never counts: one model's limit leaves
/// the login free for the others. With both windows full the later reset is
/// the one that ends it. Read-only and silent.
pub(crate) fn full_reading(root: &Path, name: &ProfileName, now: i64) -> Option<FullWindow> {
    let state = State::new(root).ok()?;
    let (hosts, usage) = (state.load_ledger().ok()?, state.try_load_usage().ok()?);
    full_window(usage.accounts.get(hosts.account_in(name.as_str()))?, now)
}

/// [`full_reading`] for one stored reading.
pub(crate) fn full_window(r: &Reading, now: i64) -> Option<FullWindow> {
    if r.observed_at > now {
        return None;
    }
    let full = |w: Option<Window>| {
        w.and_then(|w| plausible(w.used_percentage, w.resets_at, now))
            .filter(|w| w.used_percentage >= 100.0 && w.resets_at > now)
            .map(|w| w.resets_at)
    };
    let session = match r.source {
        ReadingSource::UsageLimitFailure => None,
        _ => full(r.five_hour).map(|u| (SESSION_LIMIT, u)),
    };
    let week = full(r.seven_day).map(|u| (WEEK_LIMIT, u));
    session.into_iter().chain(week).max_by_key(|(_, u)| *u)
}
