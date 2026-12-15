//! Issue #3860: the swap line's suffix for a move onto a login above
//! `--target-week-max`, which the rotator takes only when no plan login under
//! the ceiling with session room can take the work: off a live plan login
//! that is spent or due to move (`affinity::above_ceiling`) or off overflow
//! (`overflow_near::way_off`).
//! Review round 7: the stay note of a live login that is itself weekly room
//! above the ceiling ([`live_stay`]). The text is fixed apart from the
//! profile name and the room figure.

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

/// The stay note of a cycle that kept a live plan login that is itself
/// weekly room above the ceiling (`target::NoMove::LiveAboveRoom`), with its
/// room now, or `unknown` when it was not measured.
pub fn live_stay(room: Option<u8>) -> String {
    let room = room.map_or_else(|| "unknown".to_string(), |r| r.to_string());
    format!(
        "stay: live login is above the week ceiling with room {room} and holds the move onto credits; \
         the logins with more room are at or above --session-at or have a model week at or above --week-at"
    )
}
