//! The run's overflow state (issue #1621): `harness-overflow.json` in the
//! run folder, written when a step runs on an overflow harness, and read by
//! each later step of the run as it starts.
//!
//! It says what the primary's limit wait would have waited for: its
//! deadline, a digest of the login it was on, and when it began. A later
//! step goes back to the primary as soon as one of those says the wait would
//! have ended ([`returns`]), and removes the file; until then it goes
//! straight to the overflow harness. Nothing watches the file and nothing
//! reads it on a clock: it is read once per step.
//!
//! The file holds no login value: `login` is a digest of the login
//! fingerprint, compared only for equality. It is private (`0600`), never
//! followed as a symlink and replaced whole, so the last writer wins.

use super::{Harness, Reason};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// The file's name in the run folder.
pub(crate) const STATE_FILE: &str = "harness-overflow.json";

/// The largest state file read.
const MAX_STATE_BYTES: u64 = 64 * 1024;

/// The schema version written.
const VERSION: u32 = 1;

/// What the primary's limit wait would have waited for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct State {
    pub(crate) v: u32,
    /// The harness the run's steps belong on.
    pub(crate) primary: String,
    /// Why they are not on it.
    pub(crate) reason: Reason,
    /// When the wait would have ended at the latest, on the real clock;
    /// `None` for a wait with no deadline.
    pub(crate) until: Option<i64>,
    /// A digest of the login fingerprint when the step left the primary.
    pub(crate) login: Option<String>,
    /// When the step left the primary, on the real clock.
    pub(crate) since: i64,
}

impl State {
    pub(crate) fn new(
        primary: Harness,
        reason: Reason,
        until: Option<i64>,
        login: Option<String>,
        since: i64,
    ) -> Self {
        Self {
            v: VERSION,
            primary: primary.as_str().to_string(),
            reason,
            until,
            login,
            since,
        }
    }
}

/// Why a step goes back to the primary harness.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Return {
    /// The wait's deadline has passed.
    Reset,
    /// The login is not the one the wait began on.
    LoginChanged,
    /// A login of the primary has room.
    LoginRoom,
}

impl Return {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Return::Reset => "reset",
            Return::LoginChanged => "login_changed",
            Return::LoginRoom => "login_room",
        }
    }
}

/// Whether a step that starts at `now` (the real clock) goes back to the
/// primary, by the events that would have ended its limit wait: the
/// deadline, a login change, a login with room. `login` is the fingerprint
/// digest now, and `room(since)` whether a login of the primary has shown
/// room since the wait began; it is asked last, and only when the other two
/// say no.
///
/// A login change counts only when both digests were read and differ, as
/// the wait's own comparison does. A rejected login returns on a login
/// change alone: a reset or a login with room says nothing about whether
/// the login is accepted.
pub(crate) fn returns(
    state: &State,
    now: i64,
    login: Option<&str>,
    room: impl FnOnce(i64) -> bool,
) -> Option<Return> {
    if let (Some(was), Some(is)) = (state.login.as_deref(), login)
        && was != is
    {
        return Some(Return::LoginChanged);
    }
    if state.reason == Reason::LoginRejected {
        return None;
    }
    if state.until.is_some_and(|until| until <= now) {
        return Some(Return::Reset);
    }
    room(state.since).then_some(Return::LoginRoom)
}

/// The state in `run_dir`; `None` when there is none, and when the file
/// cannot be read or parsed, which is reported once on stderr and counts as
/// no state.
pub(crate) fn read(run_dir: &Path) -> Option<State> {
    let path = run_dir.join(STATE_FILE);
    let bytes = match amplihack_utils::secure_files::read_bounded_nofollow(&path, MAX_STATE_BYTES) {
        Ok(Some((bytes, _))) => bytes,
        Ok(None) => return None,
        Err(_) => {
            super::record::emit(&super::record::Event::StateUnreadable);
            return None;
        }
    };
    match serde_json::from_slice::<State>(&bytes) {
        Ok(state) if state.v == VERSION => Some(state),
        _ => {
            super::record::emit(&super::record::Event::StateUnreadable);
            None
        }
    }
}

/// Writes `state` to `run_dir`, replacing any there. A failure is reported
/// and changes nothing else: later steps then start on the primary.
pub(crate) fn write(run_dir: &Path, state: &State) {
    let written = serde_json::to_vec(state)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            amplihack_utils::secure_files::write_private_atomic_nosync(run_dir, STATE_FILE, &bytes)
        });
    if written.is_err() {
        super::record::emit(&super::record::Event::StateUnwritten);
    }
}

/// Removes the state from `run_dir`, if any.
pub(crate) fn remove(run_dir: &Path) {
    let _ = std::fs::remove_file(run_dir.join(STATE_FILE));
}
