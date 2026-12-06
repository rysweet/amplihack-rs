//! Failed-probe damping: a pure rule applied after `decide`. A failed live
//! probe counts as headroom 0, so `decide` alone would swap every cycle
//! while the live probe keeps failing. A swap made only because the live
//! probe failed needs `FAILED_PROBE_LIMIT` failures in a row and is subject
//! to the hold unless existing readings show high use. See "Rotate failed live probes" in
//! docs/reference/profile-command.md.
//!
//! A key in the `$HOME` files that fails the live probe fails it whichever
//! login is live (`key_check` gives the settings that do). Candidates read
//! normally, since each is probed through its own directory, but the one
//! swapped in would then fail as well. So [`keep_for_home_key`]
//! turns that swap into a stay: it would change neither the billing nor the
//! next live reading. That includes the failed-probe swap made sooner by the
//! near-threshold rule (#2211, `reason=projected` on a failed live reading).
//! The cycle gives it only a key that
//! [`reachable`](super::key_check::reachable) accepts: a stay on a dead login
//! costs more than a useless hourly swap, so a doubtful key does not stop one.

use super::decide::{Decision, Reading, Reason, held};
use super::log::msg;
use super::settings::Settings;
use high_use::Evidence;

#[path = "failed_probe_use.rs"]
pub(super) mod high_use;
#[path = "hold_end.rs"]
pub(super) mod hold_end;

/// Consecutive failed live probes before a swap on that ground alone.
pub const FAILED_PROBE_LIMIT: u32 = 3;

/// True when the post-swap hold stops a swap made on a failed live probe:
/// `FAILED_PROBE_LIMIT` failures in a row and the last swap inside
/// `--hold`. [`damp`] and the hold-end cause (`hold_end::by_step`) share it,
/// so the two cannot drift apart.
pub(super) fn hold_stops(
    consecutive_failed: u32,
    swapped_at: Option<i64>,
    now: i64,
    s: &Settings,
) -> bool {
    consecutive_failed >= FAILED_PROBE_LIMIT && held(s.hold, swapped_at, now)
}

/// The consecutive failed live probe count after a cycle that read `live`.
pub fn next_failed(prev: u32, live: &Reading) -> u32 {
    match live {
        Reading::Failed => prev.saturating_add(1),
        _ => 0,
    }
}

/// `d` after the failed-probe rules, with a stay note or the evidence for a
/// swap during the hold. Look for high use only when the hold would stop it.
/// Only a threshold swap on a failed live probe is changed.
pub fn damp(
    d: Decision,
    live: &Reading,
    consecutive_failed: u32,
    swapped_at: Option<i64>,
    now: i64,
    s: &Settings,
    high_use: impl FnOnce(i64) -> Option<Evidence>,
) -> (Decision, Option<String>, Option<Evidence>) {
    let to = match (live, d) {
        (
            Reading::Failed,
            Decision::Swap {
                to,
                reason: Reason::Threshold,
            },
        ) => to,
        (_, d) => return (d, None, None),
    };
    if consecutive_failed < FAILED_PROBE_LIMIT {
        let note = msg::stay_failed_probe(consecutive_failed, FAILED_PROBE_LIMIT);
        return (Decision::Stay, Some(note), None);
    }
    let mut evidence = None;
    if let Some(t) = swapped_at
        && hold_stops(consecutive_failed, swapped_at, now, s)
    {
        evidence = high_use(t);
        if evidence.is_none() {
            // A future swap time holds for the whole hold.
            let elapsed = u64::try_from(now.saturating_sub(t)).unwrap_or(0);
            let left = s.hold.saturating_sub(elapsed);
            return (Decision::Stay, Some(msg::stay_held_failed(left)), None);
        }
    }
    (
        Decision::Swap {
            to,
            reason: Reason::FailedProbe,
        },
        None,
        evidence,
    )
}

/// True when `d` is a swap made only because the live probe, which read
/// `live`, failed; the cycle looks for a home key only then. That is the
/// failed-probe swap, and the same swap made sooner by the near-threshold
/// rule (#2211), which relabels it `projected` on a failed live reading so
/// that damping does not delay it. A `projected` swap on a live reading that
/// was measured is not one.
pub fn is_failed_probe_swap(d: &Decision, live: &Reading) -> bool {
    match d {
        Decision::Swap {
            reason: Reason::FailedProbe,
            ..
        } => true,
        Decision::Swap {
            reason: Reason::Projected,
            ..
        } => *live == Reading::Failed,
        _ => false,
    }
}

/// `d`, decided on the live reading `live`, given the `$HOME` key
/// `setting`, with the log note for the stay. A swap made only because the
/// live probe failed ([`is_failed_probe_swap`]) becomes a stay; anything
/// else passes unchanged.
pub fn keep_for_home_key(
    d: Decision,
    note: Option<String>,
    setting: Option<&str>,
    live: &Reading,
) -> (Decision, Option<String>) {
    match setting {
        Some(setting) if is_failed_probe_swap(&d, live) => {
            (Decision::Stay, Some(msg::stay_home_key(setting)))
        }
        _ => (d, note),
    }
}
