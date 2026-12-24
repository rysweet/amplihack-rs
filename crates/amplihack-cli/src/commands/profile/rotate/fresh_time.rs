//! When a reading was taken and whether it is stale, for the freshness gate
//! (issue #1870). Split from `fresh.rs` for its line budget.

use super::super::decide::{Decision, Probed, Reading, Reason};
use super::MAX_READING_AGE_SECS;
use crate::commands::profile::name::ProfileName;

/// When `p` was read: its `observed_at` for a passive reading, else
/// `measured_at` for a read made in this cycle. `None` for a result carried
/// from an earlier cycle and for a still-running, unknown or failed probe.
pub fn read_at(p: &Probed, measured_at: i64) -> Option<i64> {
    if p.carried || p.still_running || p.unknown || p.reading == Reading::Failed {
        return None;
    }
    Some(p.observed_at.unwrap_or(measured_at))
}

/// Whether `p` is a read made in this cycle: it has a reading time
/// ([`read_at`]) and was not served a stored reading. A passive or cached
/// reading (`Probed::passive`) is never one, however recent: only a read
/// made confirms a swap target (issue #3848).
pub fn made_read(p: &Probed, measured_at: i64) -> bool {
    !p.passive && read_at(p, measured_at).is_some()
}

/// The live reading time the gate compares targets with: the live probe's
/// reading time ([`read_at`]), but never later than `measured_at`, when the
/// cycle started measuring. `None` when the live probe has no reading time.
///
/// The cap is for the issue #2211 live re-read. It runs after the
/// measurement, so it is dated after `measured_at`, while a target read
/// directly in the same measurement is dated `measured_at`. Without the cap
/// every such target would be "older than the live reading" whenever the
/// measurement crossed a second boundary: one more usage read per target,
/// and a false `no-capacity` ALERT when that read failed. A target passive
/// reading taken before the measurement is still older than the live
/// reading, as it is next to a direct live read.
pub fn live_time(live: &Probed, measured_at: i64) -> Option<i64> {
    read_at(live, measured_at).map(|at| at.min(measured_at))
}

/// Whether a reading taken at `read_at` is stale `now`: no reading time,
/// more than [`MAX_READING_AGE_SECS`] old, strictly older than the live
/// reading (`None` when the live probe failed), or, for a damped login, not
/// strictly later than `damped_at`.
pub fn stale(
    read_at: Option<i64>,
    live_read_at: Option<i64>,
    damped_at: Option<i64>,
    now: i64,
) -> bool {
    let Some(at) = read_at else {
        return true;
    };
    now.saturating_sub(at) > MAX_READING_AGE_SECS
        || live_read_at.is_some_and(|live| at < live)
        || damped_at.is_some_and(|d| at <= d)
}

/// The target of a swap chosen by reading; `None` for `overflow-in`, whose
/// target is chosen by tier, and for a stay or an ALERT.
pub fn gated_target(d: &Decision) -> Option<&ProfileName> {
    match d {
        Decision::Swap { to, reason } => match reason {
            Reason::Threshold
            | Reason::Upgrade
            | Reason::PlanRoom
            | Reason::FailedProbe
            | Reason::OverflowOut
            | Reason::Projected
            | Reason::SignInEnd
            | Reason::CreditFallbackOut => Some(to),
            Reason::OverflowIn | Reason::CreditFallback => None,
        },
        Decision::Stay | Decision::Alert => None,
    }
}

/// Whether the gate may read a stale target again.
///
/// The mode and `Ctx`'s `reread` hook are both needed: the hook says
/// whether this context can read at all (`None` in `Ctx::new`, so tests
/// never reach a live read), and the mode says whether this call may
/// (revalidation runs under the lock on the same context). `Never` takes
/// precedence: no read is made even with a hook. `Allowed` with no hook
/// makes a stale target unknown, with no read and no log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reread {
    /// Unlocked: read it again.
    Allowed,
    /// Under the lock (revalidation): never read; a stale target is unknown.
    Never,
}
