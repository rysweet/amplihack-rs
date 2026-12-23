//! The reading the decision uses for each candidate (issue #3105), split
//! from `target_seen.rs` to keep it within the line limit.

use super::super::{Probed, Reading};
use super::{Extra, Seen};
use crate::commands::profile::name::ProfileName;

/// The reading the decision uses for `name`: the probe's, or the last good
/// reading standing in for it. A probe dated before a reading already held
/// for the login (a passive reading older than the watch's kept one) is
/// superseded and reads as nothing (issue #3105).
pub fn reading_used(extra: &Extra, name: &ProfileName, p: &Probed) -> Reading {
    if extra.rejected.contains(name) {
        return Reading::Failed;
    }
    if p.observed_at
        .is_some_and(|at| extra.older_by(name, at).is_some())
    {
        return Reading::Failed;
    }
    extra.substitute(name, p).map_or(p.reading, |lg| lg.reading)
}

impl Seen {
    /// Issue #3728, point 11: the readings the swap record is written from:
    /// `others`, with the reading the swap line shows for a target taken
    /// without a fresh reading (issue #3702, `target_msg::line_reading`), so
    /// the record and the line agree and a move made on a stored reading
    /// records the room it was made for. The probes are the cycle's
    /// (`Measurement::probed`); without them `others` stand.
    pub fn used(
        &self,
        others: &[(ProfileName, Reading)],
        probes: Option<&[(ProfileName, Probed)]>,
    ) -> Vec<(ProfileName, Reading)> {
        let unconfirmed = self.unconfirmed.as_ref().map(|(n, _)| n);
        let probe = |n: &ProfileName| probes?.iter().find(|(p, _)| p == n).map(|(_, p)| p);
        let used = |n: &ProfileName, r: Reading| match probe(n) {
            Some(p) if unconfirmed == Some(n) => super::super::target_msg::line_reading(self, n, p),
            _ => r,
        };
        others
            .iter()
            .map(|(n, r)| (n.clone(), used(n, *r)))
            .collect()
    }
}
