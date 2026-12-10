//! Issue #2378: the counts of the no-target line (D9), as numbers, apart
//! from the wording [`super::counts`] gives them.

use super::{Basis, ProbeLabel, Seen, Unfit};
use std::collections::BTreeMap;

/// The logins of the no-target line (D9), counted by what the line says of
/// each. Every plan login the cycle saw lands in exactly one count.
#[derive(Debug, Default)]
pub(in crate::commands::profile::rotate) struct Tally {
    /// Logins with no usable reading, by the label the line gives.
    pub unknown: BTreeMap<ProbeLabel, usize>,
    /// Issue #2910: plan logins the cycle did not read, by the reason its own
    /// `skip:` line gives. Any of these makes the stronger wording untrue.
    pub not_read: BTreeMap<&'static str, usize>,
    /// Issue #2378: logins only a fresh sign-in can renew, apart from unknown.
    pub sign_in: usize,
    pub failed: usize,
    pub blocked: usize,
    /// The earliest end of a block, epoch seconds.
    pub earliest: Option<i64>,
    pub exhausted: usize,
    pub above: usize,
    pub not_tried: usize,
    pub other: usize,
}

/// Counts the logins of `seen` for the no-target line.
pub(in crate::commands::profile::rotate) fn tally(seen: &Seen) -> Tally {
    let mut t = Tally::default();
    for (name, st) in &seen.logins {
        if seen.not_tried.contains(name) {
            t.not_tried += 1;
            continue;
        }
        if let Some((until, _)) = st.block {
            t.blocked += 1;
            t.earliest = Some(t.earliest.map_or(until, |e| e.min(until)));
            continue;
        }
        match (&st.basis, st.fit) {
            (Basis::Unknown(label), _) => *t.unknown.entry(*label).or_insert(0) += 1,
            (Basis::IdentityUnavailable, _) => {
                *t.unknown
                    .entry(ProbeLabel::IdentityUnavailable)
                    .or_insert(0) += 1;
            }
            (Basis::NotRead(reason), _) => *t.not_read.entry(reason).or_insert(0) += 1,
            (Basis::NeedsSignIn, _) => t.sign_in += 1,
            (Basis::Failed, _) | (_, Err(Unfit::NoReading)) => t.failed += 1,
            (_, Err(Unfit::Full | Unfit::SpendLimit | Unfit::Blocked { .. })) => t.exhausted += 1,
            (_, Err(Unfit::AboveCeiling)) => t.above += 1,
            (_, Ok(_)) => t.other += 1,
        }
    }
    t
}
