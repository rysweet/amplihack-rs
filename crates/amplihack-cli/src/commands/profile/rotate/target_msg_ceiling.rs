//! Issue #3860: the swap line's suffix for a move onto a login above
//! `--target-week-max`, which the last-resort pass (`affinity::above_ceiling`)
//! takes only when the live login is spent and no other target is usable.
//! The text is fixed apart from the profile name.

use crate::commands::profile::name::ProfileName;

/// The suffix for the swap line onto `to` when `recorded` names it: the
/// login is above the week ceiling and was taken because no other target was
/// usable. Empty otherwise, so a swap the freshness gate moved to another
/// login has no suffix.
pub fn suffix(recorded: Option<&ProfileName>, to: &ProfileName) -> String {
    if recorded != Some(to) {
        return String::new();
    }
    format!("; {to} is above the week ceiling, taken because no other target was usable")
}
