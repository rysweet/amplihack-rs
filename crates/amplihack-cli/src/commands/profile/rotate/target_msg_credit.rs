//! Credit context on an above-threshold plan fallback. Availability comes
//! from the overflow decision, including eligibility and spend blocks.

use super::{Seen, Snap};

pub(super) fn fallback(line: &mut String, seen: &Seen, snap: &Snap) {
    let cause = if seen.credit_available {
        "credit move deferred by overflow policy"
    } else {
        "no credit login was usable"
    };
    line.push_str(&format!("; {cause}; plan target at or above --session-at"));
    let occupied = snap.credit_sessions();
    if !occupied.is_empty() {
        line.push_str(&format!(
            "; credit logins unavailable (session running): {occupied}"
        ));
    }
}
