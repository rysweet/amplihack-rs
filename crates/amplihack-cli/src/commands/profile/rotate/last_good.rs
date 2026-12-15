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
use std::collections::BTreeMap;
use std::path::Path;

/// The oldest a last good reading may be: one session window.
pub const LAST_GOOD_MAX_AGE_SECS: i64 = 18_000;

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
