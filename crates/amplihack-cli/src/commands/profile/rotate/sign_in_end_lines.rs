//! Issue #3750: the rotator's lines that show a login's sign-in end time:
//! the `skip:` line and the cycle line entry for a login left out within
//! `--sign-in-end-margin`, and the `sign-in ends:` lines of
//! `profile rotate status`.

use super::identify::Skip;
use super::observe::Snap;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::sign_in_end::{Claude, Place, Reader, SignInEnd, timeout, utc};

/// The `skip:` line that gives a left-out login's end time.
pub(super) fn skip_line(name: &ProfileName, snap: &Snap) -> Option<String> {
    let end = snap.sign_in_ends.get(name.as_str())?;
    Some(format!("skip: {name} sign-in ends {}", utc(Some(*end))))
}

/// The cycle line's entries for the candidates left out within the margin,
/// as ` <name>:sign-in ends <UTC>`, appended after the measured logins.
pub(super) fn cycle_entries(snap: &Snap) -> String {
    snap.skips
        .iter()
        .filter(|(_, s)| *s == Skip::SignInEnd)
        .map(|(n, _)| {
            let end = snap.sign_in_ends.get(n.as_str()).copied();
            format!(" {n}:sign-in ends {}", utc(end))
        })
        .collect()
}

/// The `sign-in ends:` lines of `profile rotate status`, one for each
/// profile in the store: the live one (the ledger's) read in `~/.claude`.
/// A time that could not be read shows `unknown (<cause>)` with the kept
/// cause. A profile in the auto-switch `exclude` list is never read:
/// `unknown`.
pub(super) fn status_lines(
    store: &crate::commands::profile::store::ProfileStore,
    home: Option<&std::path::Path>,
    live: Option<&str>,
    claude: Claude,
) -> Vec<String> {
    let Some(home) = home else {
        return Vec::new();
    };
    let mut r = Reader::new(store, home, claude, timeout());
    let names = store.list().unwrap_or_default();
    // An unreadable exclude list excludes every profile, as it does for a read.
    let excluded = crate::commands::profile::usage_cmd::exclude_list(store.root(), |_| {});
    let ledger = super::ledger::RotateState::new(store.root())
        .load_ledger()
        .ok()
        .flatten();
    let kinds = crate::commands::profile::kind::Ctx::load(store, Some(home));
    let now = chrono::Utc::now().timestamp();
    let lines = names
        .iter()
        .filter_map(|n| ProfileName::parse(n).ok())
        .map(|n| {
            let place = if live == Some(n.as_str()) {
                Place::Live
            } else {
                Place::Parked
            };
            let file = crate::commands::profile::sign_in_end::login_file(store, home, &n, place);
            let dir = file.parent().expect("login file has a directory");
            // A preserved or retained signed-out OAuth login can look like
            // an API-key file. Consult its recorded evidence before kind.
            let read = excluded.as_ref().is_ok_and(|x| !x.contains(&n))
                && (super::needs_sign_in::recorded_ended(ledger.as_ref(), n.as_str(), dir)
                    || kinds.kind(store, &n) != crate::commands::profile::kind::Kind::Platform);
            let end = if read {
                r.end(&n, place)
            } else {
                SignInEnd::default()
            };
            let ended = read
                && (end.end.is_some_and(|at| at <= now)
                    || super::needs_sign_in::ended(ledger.as_ref(), n.as_str(), dir));
            let state = if ended { " (sign-in ended)" } else { "" };
            format!("sign-in ends: {n} {}{state}", end.text())
        })
        .collect();
    if let Err(line) = r.save() {
        eprintln!("{line}");
    }
    lines
}
