//! Failed-probe damping: a pure rule applied after `decide`. A failed live
//! probe counts as headroom 0, so `decide` alone would swap every cycle
//! while the live probe keeps failing. A swap made only because the live
//! probe failed needs `FAILED_PROBE_LIMIT` failures in a row. Issue #3728,
//! point 13: the post-swap hold does not apply to it. The hold stops swaps
//! between logins that can both run, and a live login whose probe keeps
//! failing is not known to run, so the failures end the hold at once; no
//! timer is added or shortened. Inside the hold the swap line names the
//! failed probe (`hold_end`) and any high-use evidence the readings show.
//! See "Rotate failed live probes" in docs/reference/profile-command.md.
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
//!
//! Issue #3879: a live usage read that answers HTTP 429 is not a reading and
//! says nothing about the login's room. It is not counted ([`counted`]) and
//! never causes the failed-probe swap ([`keep_on_429`]). Evidence still moves
//! the host: a limit event makes the live reading no room, not failed.
//! The cycle gives no label, so a 429 counts, on the `--credit-fallback`
//! profile, which meets no plan limit, and on a login whose sign-in ends
//! within the margin (`observe_decide`).

use super::decide::{Decision, Reading, Reason, held};
use super::log::msg;
use super::measure::ProbeLabel;
use super::settings::Settings;
use high_use::Evidence;

#[path = "failed_probe_use.rs"]
pub(super) mod high_use;
#[path = "hold_end.rs"]
pub(super) mod hold_end;

/// Consecutive failed live probes before a swap on that ground alone.
pub const FAILED_PROBE_LIMIT: u32 = 3;

/// True when a swap made on a failed live probe falls inside the post-swap
/// hold: `FAILED_PROBE_LIMIT` failures in a row and the last swap inside
/// `--hold`. Before issue #3728 the hold stopped such a swap; now it only
/// decides what the swap line says. [`damp`] and the hold-end cause
/// (`hold_end::cause`) share it, so the two cannot drift apart.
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

/// Issue #3879: true when the live read answered HTTP 429 (`Http429`, or
/// `RetryNotSaved` when its retry deadline could not be saved), or was
/// declined under the retry deadline an earlier 429 set (`RetryHeld`).
/// A busy local retry lock (`RetryBusy`) is not a server refusal and counts.
pub fn is_429(label: Option<ProbeLabel>) -> bool {
    matches!(
        label,
        Some(ProbeLabel::Http429 | ProbeLabel::RetryNotSaved | ProbeLabel::RetryHeld)
    )
}

/// Issue #3879: [`next_failed`], except that a failed live read labelled
/// `label` that [`is_429`] leaves the count at `prev`: no increase, no reset.
pub fn counted(prev: u32, live: &Reading, label: Option<ProbeLabel>) -> u32 {
    if *live == Reading::Failed && is_429(label) {
        prev
    } else {
        next_failed(prev, live)
    }
}

/// Whether the live login, whose read answered HTTP 429 ([`is_429`]), has to
/// be left by the move `d`, so it counts as one that cannot run
/// (`Seen::live_exempt`): the gate reads candidates on until one reads with
/// room. Only when none does, and no candidate's read answered in the cycle,
/// is the move made unconfirmed (`fresh_unconfirmed.rs`, issue #3965).
///
/// Issue #3879, by the maintainer's ruling on #3882: the live login is on one
/// of the two exemptions (`exempt`: the credit fallback, or `ending`, a
/// sign-in ending within the margin) and `d` is the move the exemption makes
/// due: the failed-probe swap, or an ending sign-in's own move.
///
/// Issues #3962 and #3943: whoever the live login is, `d` is a swap due on
/// the outlook from its last good reading or its projection
/// (`Reason::Projected`), at or over its swap point, or a swap due because it
/// has no usable reading newer than the age limit and either no rate to carry
/// one by or a flat week near `--week-at` (`live_stored::last_due`).
/// A stay there is a stop on a login about to run out, or one whose room
/// nothing shows. This covers the ending login of #3943.
pub fn must_leave(
    (exempt, ending): (bool, bool),
    live: &Reading,
    label: Option<ProbeLabel>,
    d: &Decision,
) -> bool {
    let Decision::Swap { reason, .. } = d else {
        return false;
    };
    let exempt_due = *reason == Reason::FailedProbe || (ending && *reason == Reason::SignInEnd);
    let due = (exempt && exempt_due) || *reason == Reason::Projected;
    *live == Reading::Failed && is_429(label) && due
}

/// Issue #3879: `d` and `note` from [`damp`] on a cycle whose live read was
/// labelled `label`, with `before` the decision passed to `damp` and `live`
/// the live reading the decision used. When the read answered HTTP 429 and
/// `live` is failed, the failed-probe swap becomes a stay, whatever the
/// count, and a stay `damp` made from a threshold swap says the read was not
/// counted. A limit event makes `live` no room, so a 429 never keeps a
/// login that met a limit. Other decisions and notes pass unchanged.
pub fn keep_on_429(
    before: &Decision,
    d: Decision,
    note: Option<String>,
    live: &Reading,
    label: Option<ProbeLabel>,
) -> (Decision, Option<String>) {
    if *live != Reading::Failed || !is_429(label) {
        return (d, note);
    }
    match d {
        Decision::Swap {
            reason: Reason::FailedProbe,
            ..
        } => (Decision::Stay, Some(msg::stay_live_429())),
        Decision::Stay
            if matches!(
                before,
                Decision::Swap {
                    reason: Reason::Threshold,
                    ..
                }
            ) =>
        {
            (Decision::Stay, Some(msg::stay_live_429()))
        }
        d => (d, note),
    }
}

/// `d` after the failed-probe rules, with a stay note, or the readings'
/// high-use evidence for a swap inside the hold, which goes ahead (issue
/// #3728, point 13). Only a threshold swap on a failed live probe is changed.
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
    // The failures end the hold: no stay for it. Inside it, the evidence
    // goes on the swap line with the failed probe (`hold_end`).
    let evidence = swapped_at
        .filter(|_| hold_stops(consecutive_failed, swapped_at, now, s))
        .and_then(high_use);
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
