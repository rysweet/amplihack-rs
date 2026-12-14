//! Issue #3860: the swap line's suffix for a move onto a login above
//! `--target-week-max`, which the rotator takes only when no plan login under
//! the ceiling with session room can take the work: off a live plan login
//! that is spent or due to move (`affinity::above_ceiling`) or off overflow
//! (`overflow_near::way_off`).
//! The text is fixed apart from the profile name.

use crate::commands::profile::name::ProfileName;

/// The suffix for the swap line onto `to` when `recorded` names it: the
/// login is above the week ceiling and was taken because no plan login under
/// it could take the work. Empty otherwise, so a swap the freshness gate
/// moved to another login has no suffix.
pub fn suffix(recorded: Option<&ProfileName>, to: &ProfileName) -> String {
    if recorded != Some(to) {
        return String::new();
    }
    format!(
        "; {to} is above the week ceiling, taken because no plan login under it could take the work"
    )
}
