//! Issue #3988, point 7: the words the rotator prints and logs for the
//! credit link, kept in one place so the reference can be checked against
//! them (`tests_issue_3988_words`).

use super::credit_link::{At, load};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::RotateState;

/// The move in, and `rotate status` while the recorded link stands.
pub fn linked(profile: &str) -> String {
    format!("credit link: {profile} folder links to the host sign-in")
}

/// The move away, or the record cleared.
pub fn ended(profile: &str) -> String {
    format!("credit link: ended for {profile}")
}

/// Point 8: a session runs on the fallback's folder and the link route
/// cannot be taken, so the fallback stays skipped as `session running`.
pub fn not_used(profile: &str, reason: &str) -> String {
    format!("credit link: not used for {profile}: {reason}")
}

/// The profile whose recorded link stands now, if any. Read before a swap,
/// so [`after_swap`] can tell a move away from an ordinary swap.
pub fn standing(rs: &RotateState) -> Option<String> {
    load(rs)
        .ok()
        .flatten()
        .filter(|r| r.at() == At::Standing)
        .map(|r| r.profile)
}

/// The line for a swap that finished: the move in when the record now
/// stands for `to`, the end when the link that stood before is gone.
pub fn after_swap(rs: &RotateState, before: Option<String>, to: &ProfileName) -> Option<String> {
    let now = standing(rs);
    if now.as_deref() == Some(to.as_str()) && before.as_deref() != Some(to.as_str()) {
        return Some(linked(to.as_str()));
    }
    match before {
        Some(p) if now.as_deref() != Some(p.as_str()) => Some(ended(&p)),
        _ => None,
    }
}

/// Logs [`after_swap`]'s line, if any.
pub fn emit_after(
    out: &mut crate::commands::profile::rotate::log::Sink,
    t: i64,
    rs: &RotateState,
    before: Option<String>,
    to: &ProfileName,
) {
    if let Some(line) = after_swap(rs, before, to) {
        out.emit(t, &line);
    }
}

/// The `rotate status` line, from the record alone: none without a record.
pub fn status_line(rs: &RotateState) -> Option<String> {
    match load(rs) {
        Ok(None) => None,
        Ok(Some(r)) => Some(match r.at() {
            At::Standing => linked(&r.profile),
            At::Plain => format!(
                "credit link: {} folder holds a newer sign-in; put back at the next cycle",
                r.profile
            ),
            At::Other => format!(
                "credit link: {} sign-in path is not the recorded link; left for hand-change handling",
                r.profile
            ),
        }),
        Err(e) => Some(format!("credit link: record unreadable ({e})")),
    }
}
