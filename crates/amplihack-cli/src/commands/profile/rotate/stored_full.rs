//! Issue #3538: a plan login whose probe failed or was rejected, and whose
//! newest stored reading shows a window full with its stated reset still
//! ahead, counts as measured and full for the overflow decision.
//!
//! Before this change such a login was unknown however full its last
//! reading was, and an unknown plan login holds the credit tiers and the
//! API-key tier back (issue #1698), because it might have capacity. Use only
//! rises within a window until the window resets, so a login whose last
//! reading shows a window at 100% that the reading itself says resets after
//! the cycle's clock has no capacity now.
//!
//! The stored readings are the ones the rotator already keeps, read once a
//! cycle at the edge ([`for_cycle`]):
//!
//! - the reading this watch last took of the login (`event_read::Stored`);
//! - the login's newest point in the usage history, which states the week's
//!   reset and not the session's, so only its week can count;
//! - the login's reading in `usage.json`, from Claude's status line or a
//!   direct read. In a usage-limit failure the five-hour window was set to
//!   100% from a step's message, so only its week counts.
//!
//! Only the newest of them counts, by when it was observed; at an equal
//! time, any of them may. A window counts when its stated reset is later
//! than `now` and it leaves the login no room for the overflow rule: the
//! session at or above `--session-at`, or the all-models week at 100%.
//! Issue #3860: a week above `--target-week-max` and below 100% does not
//! count, because such a login with session room is weekly room above the
//! ceiling, which the decision takes before credits. A model's own week
//! does not count: one model's limit leaves the login free for the others.
//! No age limit applies, because the reset the reading states is what
//! bounds it, and no clock is read but `now`.
//!
//! The decision applies the result ([`apply`]) only to a plan candidate
//! whose probe failed or was unknown and that met no limit this cycle. Its
//! reading becomes no room, with the stored windows, so its stated reset
//! still enters the overflow gate (`--overflow-wait`), and it is no longer
//! unknown. Nothing is written back to the history, the capacity file or the
//! ledger. A login with no stored reading, one whose newest reading shows
//! room (its session below `--session-at`, its week below 100%), and one
//! whose full window's reset has passed or is
//! not stated stay unknown and hold the move, as before.

use super::super::super::settings::Settings;
use super::super::{Measured, Probed, Reading, Win, Windows};
use crate::commands::profile::auto_switch::kit::{ReadingSource, State, Window};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::profile::usage_history;
use std::collections::BTreeMap;
use std::path::Path;

/// One stored reading of a login: when it was observed, and the windows
/// that can count.
#[derive(Debug, Clone, PartialEq)]
struct Kept {
    at: i64,
    session: Option<Win>,
    week: Option<Win>,
}

impl Kept {
    /// A window whose stated reset is later than `now` and that leaves no
    /// room for a move: the session at or above `--session-at`, or the week
    /// at 100% (issue #3860: not a week above `--target-week-max` alone).
    fn full(&self, s: &Settings, now: i64) -> bool {
        let open = |w: &Win| w.resets_at.is_some_and(|r| r > now);
        self.session
            .is_some_and(|w| open(&w) && w.used >= f64::from(s.session_at))
            || self.week.is_some_and(|w| open(&w) && w.used >= 100.0)
    }
}

/// The stored readings of the plan candidates in `probes` whose probe failed
/// or was unknown (not `live`, not in `overflow`) that count them full at
/// `now`, each with the windows of that reading. `kept` gives the reading
/// this watch last took of a login. No file is read when no candidate's
/// probe failed.
pub(in crate::commands::profile::rotate) fn for_cycle(
    root: &Path,
    s: &Settings,
    probes: &[(ProfileName, Probed)],
    overflow: &[OverflowEntry],
    live: Option<&ProfileName>,
    kept: impl Fn(&ProfileName) -> Option<(i64, Windows)>,
    now: i64,
) -> BTreeMap<ProfileName, Windows> {
    let names: Vec<&ProfileName> = probes
        .iter()
        .filter(|(_, p)| p.reading == Reading::Failed || p.unknown)
        .filter(|(n, _)| Some(n) != live && !overflow.iter().any(|e| &e.name == n))
        .map(|(n, _)| n)
        .collect();
    if names.is_empty() {
        return BTreeMap::new();
    }
    let mut stored: BTreeMap<&ProfileName, Vec<Kept>> = BTreeMap::new();
    for n in &names {
        if let Some((at, w)) = kept(n) {
            stored.entry(n).or_default().push(Kept {
                at,
                session: w.session,
                week: w.week,
            });
        }
    }
    history(root, &names, now, &mut stored);
    usage(root, &names, &mut stored);
    stored
        .into_iter()
        .filter_map(|(n, readings)| Some((n.clone(), newest_full(readings, s, now)?)))
        .collect()
}

/// Only the newest reading counts (stamped no later than `now`); among
/// readings of the same time, the first that counts the login full.
fn newest_full(readings: Vec<Kept>, s: &Settings, now: i64) -> Option<Windows> {
    let newest = readings
        .iter()
        .filter(|r| r.at <= now)
        .map(|r| r.at)
        .max()?;
    let r = readings
        .into_iter()
        .find(|r| r.at == newest && r.full(s, now))?;
    Some(Windows {
        session: r.session,
        week: r.week,
        ..Windows::default()
    })
}

/// Each name's newest point in the usage history: its week, with the reset
/// the point states. The history's own warning is printed by the last good
/// reader, which reads the same file in the same cycle.
fn history<'a>(
    root: &Path,
    names: &[&'a ProfileName],
    now: i64,
    out: &mut BTreeMap<&'a ProfileName, Vec<Kept>>,
) {
    let (entries, _) = usage_history::read_all(root, now);
    let mut newest: BTreeMap<&str, Kept> = BTreeMap::new();
    for e in &entries {
        for (name, p) in &e.profiles {
            let at = p.observed_at.unwrap_or(e.at);
            if newest.get(name.as_str()).is_none_or(|k| k.at <= at) {
                let week = Win {
                    used: f64::from(p.w),
                    resets_at: p.w_reset,
                };
                let k = Kept {
                    at,
                    session: None,
                    week: Some(week),
                };
                newest.insert(name.as_str(), k);
            }
        }
    }
    for n in names {
        if let Some(k) = newest.remove(n.as_str()) {
            out.entry(n).or_default().push(k);
        }
    }
}

/// Each name's reading in `usage.json`, filed under the account its
/// directory holds. A file that cannot be read gives nothing.
fn usage<'a>(
    root: &Path,
    names: &[&'a ProfileName],
    out: &mut BTreeMap<&'a ProfileName, Vec<Kept>>,
) {
    let Some(state) = State::new(root).ok() else {
        return;
    };
    let (Ok(hosts), Ok(file)) = (state.load_ledger(), state.try_load_usage()) else {
        return;
    };
    for n in names {
        let Some(r) = file.accounts.get(hosts.account_in(n.as_str())) else {
            continue;
        };
        let win = |w: Option<Window>| {
            w.map(|w| Win {
                used: w.used_percentage,
                resets_at: Some(w.resets_at),
            })
        };
        // A usage-limit failure's five-hour window came from a step's
        // message, not a reading.
        let session = (r.source != ReadingSource::UsageLimitFailure)
            .then(|| win(r.five_hour))
            .flatten();
        out.entry(n).or_default().push(Kept {
            at: r.observed_at,
            session,
            week: win(r.seven_day),
        });
    }
}

/// Counts full each candidate in `measured` that `full` lists, whose probe
/// failed or was unknown and that `skip` (a limit event, an overflow
/// profile, the live login) does not leave out. Returns those logins.
pub(in crate::commands::profile::rotate) fn apply(
    measured: &mut [Measured],
    full: &BTreeMap<ProfileName, Windows>,
    skip: impl Fn(&ProfileName) -> bool,
) -> Vec<ProfileName> {
    let mut counted = Vec::new();
    for m in measured.iter_mut() {
        let Some(w) = full.get(&m.name) else {
            continue;
        };
        if !(m.reading == Reading::Failed || m.unknown) || skip(&m.name) {
            continue;
        }
        m.reading = Reading::Exhausted {
            session: w.session.map(|w| w.used),
            week: w.week.map(|w| w.used),
        };
        m.windows = w.clone();
        m.unknown = false;
        counted.push(m.name.clone());
    }
    counted
}

#[cfg(test)]
#[path = "tests_issue_3538_cycle.rs"]
mod tests_issue_3538_cycle;
