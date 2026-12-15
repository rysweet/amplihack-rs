//! A login's last good reading from the usage history (issue #2910, D8).
//!
//! When a probe says nothing about a login's room (rate limited, failed in
//! transport, timed out, still running), the rotator decides on what that
//! login last showed instead of treating it as full or unread. It stands in
//! for candidates only, never for the live login, and is never written back:
//! the history, the capacity file and the ledger keep the probe's own
//! reading. The age limit is a check on data, not a timer.
//!
//! Rules:
//!
//! - L1: a point counts when `now - LAST_GOOD_MAX_AGE_SECS <= at < now`.
//!   Issue #3860, review round 8: the age limit applies to the time the
//!   point's reading was taken, its `observed_at` when it has one and that
//!   is not after the line, else the line's `at`. A line can hold a reading
//!   taken long before it (`history::kept_points`).
//! - L2: the newest point per login wins; on an equal time the later line.
//! - L3: when the newest point is unusable there is no last good reading,
//!   even if an older point would have been usable (E17): the newest point
//!   is what the login last showed.
//! - L4: a point is unusable when its week has reset (`w_reset <= now`), or
//!   when its session is missing, the login did not show "no session limit"
//!   and its week is at 100% (issue #3755).
//! - L5: a missing `w_reset` is accepted.
//! - L8 (issue #3734): the history keeps no session reset time, so a
//!   candidate's point takes one from its stored reading in `usage.json`
//!   ([`session_reset`]). A point whose session window has reset by `now`
//!   is not a last good reading ([`drop_reset`]): its session figure was
//!   read before that reset, so it is no evidence of "no session room". The
//!   candidate is then unknown for the cycle, as a 429 with no last good
//!   reading is, and the next cycle reads it. Without a stored session
//!   reset, the five-hour bound of L1 alone closes the window.
//! - L6: a missing session reads as session 0 when the login showed "no
//!   session limit", or (issue #3755) when its week is below 100%: a direct
//!   probe reads such a login the same way (`Reading::from_report`). A
//!   failed probe records no point, so it never stands in here.
//! - L7: the result is [`Reading::Measured`] in whole percentages.
//!
//! The history stores whole percentages, so a stored 95 may have been 95.4.
//! [`LastGood::at`] is the time the reading was taken, as in L1, so every
//! reader of its age, the swap line included, goes by that time. A point
//! copied in place of a stale passive reading (issue #1970) has no
//! `observed_at` and is dated by its line, which may understate its age. The
//! history records a point only for a probe that read the login, so a spend
//! limit or a refused token leaves the newest point available.

use super::Reading;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::{self, Point};
use crate::commands::profile::usage_passive;
use std::collections::BTreeMap;
use std::path::Path;

/// The oldest a last good reading may be: one session window.
pub const LAST_GOOD_MAX_AGE_SECS: i64 = 18_000;

/// One session window, in seconds.
const SESSION_WINDOW_SECS: i64 = LAST_GOOD_MAX_AGE_SECS;

/// A login's last good reading, with the time it was taken (`at`, rule L1)
/// and the point's own observation time.
#[derive(Debug, Clone, PartialEq)]
pub struct LastGood {
    pub reading: Reading,
    pub at: i64,
    pub observed_at: Option<i64>,
}

/// L1: when the reading of `p`, in a line at `line_at`, was taken: its
/// `observed_at` when it has one, never later than the line.
fn taken_at(p: &Point, line_at: i64) -> i64 {
    p.observed_at.map_or(line_at, |o| o.min(line_at))
}

/// L4, L6, L7: the reading of a usable point at `now`.
fn usable(p: &Point, now: i64) -> Option<Reading> {
    if p.w_reset.is_some_and(|r| r <= now) {
        return None;
    }
    let session = match p.s {
        Some(s) => f64::from(s),
        None if p.no_session_limit || p.w < 100 => 0.0,
        None => return None,
    };
    Some(Reading::Measured {
        session,
        week: f64::from(p.w),
    })
}

/// The last good readings of `names` at `now`, from one read of the usage
/// history. A history that is refused or unreadable gives no readings and
/// its one fixed warning on stderr; the caller reads at most once a cycle.
pub fn last_good(root: &Path, names: &[ProfileName], now: i64) -> BTreeMap<ProfileName, LastGood> {
    if names.is_empty() {
        return BTreeMap::new();
    }
    let (entries, warning) = usage_history::read_recent(root, now, LAST_GOOD_MAX_AGE_SECS);
    if let Some(w) = warning {
        eprintln!("{w}");
    }
    // `read_recent` sorts by time with a stable sort, so on an equal time a
    // later line comes later and replaces an earlier one (L2).
    let mut newest: BTreeMap<&str, (i64, &Point)> = BTreeMap::new();
    for e in &entries {
        for (name, p) in &e.profiles {
            if names.iter().any(|n| n.as_str() == name) {
                newest.insert(name.as_str(), (e.at, p));
            }
        }
    }
    names
        .iter()
        .filter_map(|n| {
            let (line_at, p) = newest.get(n.as_str())?;
            let at = taken_at(p, *line_at);
            if at < now.saturating_sub(LAST_GOOD_MAX_AGE_SECS) {
                return None;
            }
            let reading = usable(p, now)?;
            Some((
                n.clone(),
                LastGood {
                    reading,
                    at,
                    observed_at: p.observed_at,
                },
            ))
        })
        .collect()
}

/// Issue #3734 (L8): `last_good` without the readings whose session window
/// has reset by `now` ([`session_reset`]), dated by their observation time
/// when they have one, never later than the batch time. `Extra::for_cycle`
/// applies it after taking the newest reading times, so a dropped point
/// still supersedes an older reading.
pub fn drop_reset(
    root: &Path,
    mut last_good: BTreeMap<ProfileName, LastGood>,
    now: i64,
) -> BTreeMap<ProfileName, LastGood> {
    last_good.retain(|n, lg| {
        let at = lg.observed_at.map_or(lg.at, |o| o.min(lg.at));
        session_reset(root, n, at, now).is_none_or(|r| r > now)
    });
    last_good
}

/// The latest time the session window that a reading taken at `at` was in
/// can reset, from the stored reading of `name` in `usage.json`, observed
/// by `t`: its session window resets at `r`, and was open from
/// `r - SESSION_WINDOW_SECS`.
///
/// - `at` inside that window: the window resets at `r`.
/// - `at` before it: the reading's window ended by the time the stored
///   window opened, so at `r - SESSION_WINDOW_SECS` at the latest.
/// - `at` at or after `r`: the stored reading is of an earlier window and
///   says nothing of this one, so `None`.
///
/// A stored reading that can matter was observed in a window that resets
/// after `at`, so less than two windows before `t` (`at` is at most one
/// window before `t` for an open point); older ones are not read. `None`
/// with no stored reading, no session window, or no reset time.
pub fn session_reset(root: &Path, name: &ProfileName, at: i64, t: i64) -> Option<i64> {
    let max_age = u64::try_from(2 * SESSION_WINDOW_SECS).ok()?;
    let report = usage_passive::fresh(root, name, max_age, t)?;
    let r = report.session.as_ref()?.resets_at?;
    let opened = r.saturating_sub(SESSION_WINDOW_SECS);
    (at < r).then_some(if at >= opened { r } else { opened })
}

/// Issue #3724: the live login `name`'s last good reading at `now`, for the
/// comparison an unconfirmed swap makes when the live probe read nothing
/// (`fresh_reread::above_live`). It never stands in for the live reading
/// in the decision. It is the newer of `held`, the reading the watch keeps
/// of the live login, when it is at most [`LAST_GOOD_MAX_AGE_SECS`] old and
/// not in the future, and the login's usage-history point under the rules
/// above; on an equal time the held reading.
pub fn live_last_good(
    root: &Path,
    name: &ProfileName,
    held: Option<LastGood>,
    now: i64,
) -> Option<LastGood> {
    let held = held.filter(|h| now.saturating_sub(LAST_GOOD_MAX_AGE_SECS) <= h.at && h.at <= now);
    let point = last_good(root, std::slice::from_ref(name), now).remove(name);
    match (held, point) {
        (Some(h), Some(p)) => Some(if p.at > h.at { p } else { h }),
        (h, p) => h.or(p),
    }
}

#[cfg(test)]
#[path = "tests_issue_2910_last_good.rs"]
mod tests_issue_2910_last_good;

#[cfg(test)]
#[path = "tests_issue_3755_room.rs"]
mod tests_issue_3755_room;

#[cfg(test)]
#[path = "tests_issue_3860_age.rs"]
mod tests_issue_3860_age;
