//! The limit a failed agent step met on the login it ran under (issues
//! #2890, #2911, #3997).
//!
//! The rotator's `/usage` probe cannot see an individual spend limit, and it
//! learns of a session or weekly limit only on its own cycle, minutes after
//! the step that met one. The step is the first witness either way, so it
//! tells the rotator: [`note_limit`] writes one hand-off file
//! (`step_handoff`) and one rotate-log line naming the login and the limit
//! kind. The next cycle reads the file, counts the login as having no room
//! for that cycle only, and removes it. Nothing is stored in the ledger and
//! no lock is taken: a later cycle decides on its own readings and events.
//!
//! Issues #3277 and #3627: for a `$HOME/.claude` step, the event names the
//! login the attempt started on, read in `~/.claude` at its launch
//! ([`refused_login`]). A limit the attempt meets after the rotator swapped
//! `~/.claude` is still that login's. When the starting login cannot be
//! told, nothing is handed on and the reason is `live login unknown`.
//!
//! Issue #3537: a session, week or credits limit met on a credit login (a
//! login in the overflow order that is not an API-key profile,
//! [`credit::is_credit_login`]) that the ledger does not record as live is
//! that login's own probe's to judge: a full window is its normal state while
//! it serves overflow, so no event is handed on, with one line. Issue #3568:
//! on the live credit login such a limit is an event, as on a plan login.
//! Issue #3627: a spend limit is an event on any credit login. A limit on one
//! model, such as the Fable limit ([`note_model_limit`]), leaves the login
//! free for every other model; issue #3706: it is recorded per login and
//! model instead (`step_model.rs`).
//!
//! This is data the rotator reads, not a gate. [`note_limit`] returns `()`
//! so that no caller can branch on the outcome: whatever happens here, the
//! step goes on to plan its wait exactly as it would have. A host with no
//! rotate ledger under the root the caller gave, which callers take from
//! [`ledger_root`] (issue #3663), writes nothing to any rotate log: a step
//! never creates the rotator's state, and its stderr says so, with no path.

pub use super::control::ledger_root;
use super::ledger::RotateState;
use super::log::msg;
use super::spend_blocks::{
    CREDIT_LIMIT, KEY_REASONS, LIVE_KIND_PLATFORM, SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT,
    kind_label,
};
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

/// Issues #3515 and #3997: the hand-off folder a step's limit event and a
/// model record go through to the rotator. Wired from here rather than from
/// `rotate/mod.rs`, which is at its 400-line budget.
#[path = "step_handoff.rs"]
pub(in crate::commands::profile) mod handoff;

/// Issue #3277: which login a `$HOME/.claude` step's limit was met on.
#[path = "step_attribution.rs"]
mod attribution;
pub(crate) use attribution::login_moved;
pub use attribution::no_store_line;
pub use attribution::{note_unattributed, refused_login, started_on_credit_login};

/// Issues #3537 and #3706: a limit on one model is no event for the login;
/// it is recorded per login and model, and never dropped without a line.
#[path = "step_model.rs"]
pub(super) mod model;
/// Issue #3768: the marker a step holds while it waits on a limit naming a model.
pub(in crate::commands::profile) use super::spend_blocks::model_wait::hold as hold_model_wait;
pub use model::{no_store_model_line, note_credit_model_limit, note_model_limit};
pub use model::{note_model_no_login, note_unattributed_model, spend};

#[path = "step_logged.rs"]
mod logged;
/// Issue #3755: the lines for a limit with no login or no kind to name.
/// Issue #3763: on stderr only. Issue #3392: logged for `note-limit`.
#[path = "step_no_login.rs"]
mod no_login;
pub use logged::every_outcome_logged;
#[cfg(test)]
pub(super) use no_login::SAID;
pub use no_login::{note_no_kind, note_no_login};

/// Issue #3537: credit logins, on which a step's limit is no event unless
/// the login is live.
#[path = "step_credit.rs"]
pub(super) mod credit;
pub use credit::note_window_limit;

/// Issue #3981: the stored reading of a login that shows no room now.
#[path = "step_room.rs"]
pub(crate) mod room;
pub(crate) use room::full_reading;

/// Why a model record was not stored. A closed set of fixed strings: the
/// lines interpolate one of these, a parsed [`ProfileName`], a model's own
/// noun and a formatted time, and nothing else. No limit-message text, no
/// reset as read, no process output and no path can reach the log through
/// them.
const OUT_OF_RANGE: &str = "stated reset out of range";
const ALREADY_PASSED: &str = "stated reset already passed";
const BUSY: &str = "rotator busy";
const UNREADABLE: &str = "ledger unreadable";
const NOT_WRITTEN: &str = "ledger not written";
/// Issue #3997: the hand-off file for a limit event could not be written.
pub(super) const NOT_HANDED_ON: &str = "hand-off not written";

/// Issue #3997: hands the limit of `kind` that a step met on `login` at
/// `at` (the real clock) to the next rotate cycle under `root`, with one
/// line on stderr and in the rotate log naming the login and the kind.
/// `until` is the reset the message stated, moved onto the same clock, or
/// `None` when it stated none; the hand-off keeps it only so older readers
/// parse the file.
///
/// Never ends, delays or refuses the run, and never panics. The return type
/// is what enforces that; there is nothing for a caller to branch on.
pub fn note_limit(root: &Path, login: &ProfileName, at: i64, until: Option<i64>, kind: LimitKind) {
    let rs = RotateState::new(root);
    let token = kind_token(kind);
    // No ledger: the rotator has never run under this root, so nothing reads
    // an event and nothing is created. Issue #3663: stderr says so, with no
    // path.
    if !exists(&rs.ledger) {
        return no_login::stderr_line(&attribution::no_ledger_line(login, kind));
    }
    // Issues #3537, #3568 and #3627: a credit login meets an event only while
    // it is live, or for a spend limit.
    let home = home_dir();
    let credit = kind != LimitKind::Spend && credit::is_credit_login(root, home.as_deref(), login);
    if credit && !credit::live_in(&rs, login) {
        return report(&rs, at, &msg::limit_on_credit_login(login, token));
    }
    note_event(&rs, login, at, until, token);
}

/// Issues #1700 and #3997: hands the API-key error `token` (one of
/// `KEY_REASONS`) that a step met at `at` to the next rotate cycle under
/// `root`, as a one-time event on the API-key profile: `login` when the step
/// named it, else the login the ledger records live when that is the API-key
/// profile. With neither, the line is logged and nothing is handed on.
/// `until` is the reset a rate-limit error gave. Never fails the caller.
pub(in crate::commands::profile) fn note_key_limit(
    root: &Path,
    login: Option<&ProfileName>,
    at: i64,
    until: Option<i64>,
    token: &'static str,
) {
    debug_assert!(KEY_REASONS.contains(&token));
    let rs = RotateState::new(root);
    if !exists(&rs.ledger) {
        let line = format!(
            "amplihack: {} not handed to the rotator (no rotate ledger)",
            kind_label(token)
        );
        return no_login::stderr_line(&line);
    }
    let live = || {
        let l = rs.load_ledger().ok()??;
        let key = l.live_kind.as_deref() == Some(LIVE_KIND_PLATFORM);
        l.live
            .filter(|_| key)
            .and_then(|n| ProfileName::parse(&n).ok())
    };
    match login.cloned().or_else(live) {
        Some(n) => note_event(&rs, &n, at, until, token),
        None => report(&rs, at, &msg::key_limit_unattributed(token)),
    }
}

/// Issue #3997: writes the one-time event for `token`, a limit kind token,
/// on `login` at `at`, and its line: [`msg::limit_noted`] when the hand-off
/// was written, [`msg::limit_not_noted`] when it was not.
pub(in crate::commands::profile) fn note_event(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    token: &'static str,
) {
    let line = if handoff::hand_on(rs, login, at, until, token) {
        msg::limit_noted(login, token)
    } else {
        msg::limit_not_noted(login, token, NOT_HANDED_ON)
    };
    report(rs, at, &line);
}

/// The token a limit kind is handed on with (`spend_blocks`).
fn kind_token(kind: LimitKind) -> &'static str {
    match kind {
        LimitKind::Session => SESSION_LIMIT,
        LimitKind::Weekly => WEEK_LIMIT,
        LimitKind::Spend => SPEND_LIMIT,
        LimitKind::Credits => CREDIT_LIMIT,
    }
}

/// One line on stderr, where the step's own output goes, and one in the
/// rotate log. A log that cannot be written is a warning and nothing more.
pub(in crate::commands::profile) fn report(rs: &RotateState, at: i64, line: &str) {
    eprintln!("{line}");
    let wrote = rs.ensure().map_err(|e| e.to_string()).and_then(|()| {
        let mut log = super::log::RotateLog::open(&rs.log, &rs.log1).map_err(|e| e.to_string())?;
        log.write(at, line).map_err(|e| e.to_string())
    });
    if let Err(e) = wrote {
        eprintln!("warning: could not write the rotate log: {e}");
    }
}
