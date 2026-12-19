//! Issue #3965: how the cycle read a plan login, for the credit fallback
//! hook's judgement of its room (`credit_fallback_hook`).

use super::super::super::decide::Probed;
use super::super::super::decide::target_seen::Extra;
use super::super::super::measure::ProbeLabel;
use crate::commands::profile::name::ProfileName;

/// Whether `p` is a reading taken in this cycle: not a stored figure, not
/// one an earlier cycle took, and not unknown.
pub fn read_now(p: &Probed) -> bool {
    !p.unknown && !p.passive && !p.carried
}

/// How the cycle read a plan login, for its room ([`read_of`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Read {
    /// A reading taken in this cycle ([`read_now`]).
    Now,
    /// Issue #3965: a usage read made in this cycle that gave no reading,
    /// for a reason that says nothing about the login ([`read_failed`]), or
    /// a candidate the gate's time limit left unread (ruling 7835121944).
    Failed,
    /// Neither: a stored or carried reading, no read made, or a read that
    /// failed for a reason about the login's account, which has no label.
    Not,
}

/// How the cycle read `name`: its probe in `probes`, else the label `extra`
/// holds for it. The gate labels a candidate its time limit left unread
/// `timeout`, so it counts as [`Read::Failed`] too (ruling 7835121944).
pub fn read_of(probes: &[(ProfileName, Probed)], extra: &Extra, name: &ProfileName) -> Read {
    if probes.iter().any(|(n, p)| n == name && read_now(p)) {
        return Read::Now;
    }
    match extra.labels.get(name) {
        Some(label) if read_failed(*label) => Read::Failed,
        _ => Read::Not,
    }
}

/// Issue #3965: whether `label` is that of a usage read the cycle made that
/// gave no reading: refused (`HTTP 429`, with its retry deadline saved or
/// not), failed in `transport` or on a busy retry lock, out of time
/// (`timeout`), or a `probe error`, whether its cause was the server's
/// answer or on this host (`claude` that did not start, a busy refresh lock,
/// an unreadable retry state): while the live login has no room, a read that
/// gave no reading for a local cause is no evidence of room either (ruling
/// 7835121944). A login with no identity, one whose request a saved retry
/// deadline held, one a walk did not reach and one whose read was still
/// running were not read. Every label is named, so one added later is
/// placed here before it compiles.
fn read_failed(label: ProbeLabel) -> bool {
    use ProbeLabel as L;
    match label {
        L::Http429 | L::RetryNotSaved | L::RetryBusy | L::Transport | L::Timeout => true,
        L::ProbeError => true,
        L::IdentityUnavailable | L::StillRunning | L::RetryHeld => false,
        L::NotReadRefused | L::NotReadDeadline | L::NotReadStop => false,
    }
}
