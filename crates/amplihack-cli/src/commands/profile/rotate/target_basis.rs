//! Where the reading a cycle used for a plan login came from (`Basis`),
//! split from `target_seen.rs` to keep it within the rotate line budget.

use super::super::super::measure::ProbeLabel;
use super::super::Reading;

/// Where the reading the cycle used for a login came from.
#[derive(Debug, Clone, PartialEq)]
pub enum Basis {
    /// The cycle's own probe or re-read.
    Probe,
    /// The probe said nothing (`label`); its last good reading, taken at
    /// `at` (epoch seconds) and `age` seconds old, stands in.
    LastGood {
        label: ProbeLabel,
        reading: Reading,
        age: u64,
        at: i64,
    },
    /// The probe said nothing and there is no last good reading.
    Unknown(ProbeLabel),
    /// The probe failed for a reason about the login, or with no label.
    Failed,
    /// The login was not probed because its identity could not be read.
    IdentityUnavailable,
    /// The cycle did not read this plan login at all, for the reason the
    /// `skip:` line of the same cycle gives (issue #2910): a directory that
    /// failed the ownership and mode check, a session running on it, a lease,
    /// a host, or a parked login. Its room is not known, so the cycle cannot
    /// say that no login has room.
    NotRead(&'static str),
    /// Issue #2378: the login cannot be renewed and needs a fresh sign-in
    /// (`Skip::NeedsSignIn`). Its room is not counted as unknown.
    NeedsSignIn,
}
