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

/// A session runs in a profile's folder on a host where a move cannot
/// leave a link, so the profile is skipped as `link not possible`.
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

/// Issue #4007: the profile and state of the recorded link, whether it
/// stands intact ([`At::Standing`]) or a write on the profile's side
/// replaced it ([`At::Plain`]). `None` without a record, with an unreadable
/// record, or with something else at the profile path ([`At::Other`]).
pub fn recorded(rs: &RotateState) -> Option<(String, At)> {
    match load(rs) {
        Ok(Some(r)) => match r.at() {
            at @ (At::Standing | At::Plain) => Some((r.profile, at)),
            At::Other => None,
        },
        _ => None,
    }
}

/// `rotate status` while a write on the profile's side replaced the link
/// and a rotator runs to put it back.
pub fn replaced(profile: &str) -> String {
    format!("credit link: {profile} folder holds a newer sign-in; put back at the next cycle")
}

/// Issue #4007: `rotate status` while the link is replaced, auto-switch is
/// on and no rotator runs to put it back.
pub fn replaced_needs_rotator(profile: &str) -> String {
    format!(
        "credit link: {profile} folder holds a newer sign-in; the put back waits for a running rotator, and none is running; 'amplihack profile rotate start' starts one"
    )
}

/// Issue #4007: `rotate status` while the link is replaced and auto-switch
/// is off, so no rotator cycle runs to put it back.
pub fn replaced_waits(profile: &str) -> String {
    format!(
        "credit link: {profile} folder holds a newer sign-in; the put back waits for a rotator cycle"
    )
}

/// The lines for a swap that finished: the end when the link that stood
/// before is gone, then the move in when the record now stands for `to`.
pub fn after_swap(rs: &RotateState, before: Option<String>, to: &ProfileName) -> Vec<String> {
    let now = standing(rs);
    let mut lines = Vec::new();
    if let Some(p) = before.as_deref().filter(|p| now.as_deref() != Some(*p)) {
        lines.push(ended(p));
    }
    if now.as_deref() == Some(to.as_str()) && before.as_deref() != Some(to.as_str()) {
        lines.push(linked(to.as_str()));
    }
    lines
}

/// Logs [`after_swap`]'s lines.
pub fn emit_after(
    out: &mut crate::commands::profile::rotate::log::Sink,
    t: i64,
    rs: &RotateState,
    before: Option<String>,
    to: &ProfileName,
) {
    for line in after_swap(rs, before, to) {
        out.emit(t, &line);
    }
}

/// The `rotate status` line, from the record alone: none without a record.
pub fn status_line(rs: &RotateState) -> Option<String> {
    match load(rs) {
        Ok(None) => None,
        Ok(Some(r)) => Some(match r.at() {
            At::Standing => linked(&r.profile),
            At::Plain => replaced(&r.profile),
            At::Other => format!(
                "credit link: {} sign-in path is not the recorded link; left for hand-change handling",
                r.profile
            ),
        }),
        Err(e) => Some(format!("credit link: record unreadable ({e})")),
    }
}
