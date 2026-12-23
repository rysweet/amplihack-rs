//! The reading the decision uses for each candidate (issue #3105), split
//! from `target_seen.rs` to keep it within the line limit.

use super::super::{Probed, Reading};
use super::Extra;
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
