//! Issue #2909: the fixed lines about the rotator's event wake. A file of
//! its own because `log.rs` is at its line budget, following the
//! `fresh_msg`/`overflow_msg` split. See "Rotate wake" in
//! docs/reference/profile-command.md.
//!
//! Every line is fixed text with, at most, a cause word from [`cause`] or
//! the two counts of [`stored`] in it. No value a ledger writer chose ever
//! reaches a line here, and no log
//! line anywhere names a stored block reason, so a process able to write
//! the ledger cannot choose text in the rotate log.

/// Why the watch loop stopped waiting. [`Reason::line`] is what it logs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// The blocks recorded in `ledger.json` differ from those the last
    /// cycle began with: a step or hook recorded a limit, `profile overflow
    /// clear` removed one, or the last cycle recorded one itself. Also a
    /// step's limit block handed to the rotator (issue #3515).
    Ledger,
    /// The earliest recorded reset fell due, so a blocked login is back.
    Reset,
    /// `--interval` passed with neither of the above.
    Interval,
}

impl Reason {
    /// Issue #2909, item 3: whether the cycle after this wake is an event
    /// cycle, which reads the live login and takes the other logins'
    /// figures from their last reading (`cycle::event_read`). The cycle after
    /// an interval wake reads every login.
    pub fn event(self) -> bool {
        matches!(self, Self::Ledger | Self::Reset)
    }

    pub fn line(self) -> &'static str {
        match self {
            Self::Ledger => "wake: ledger changed",
            Self::Reset => "wake: reset due",
            Self::Interval => "wake: interval",
        }
    }
}

/// No watch could be made: not Linux, inotify refused, or the stop pipe
/// could not be set up. The rotator runs on with `--interval` as its only
/// wake; nothing ends. `wake: unavailable (<cause>), using --interval`.
pub fn wake_unavailable(e: &std::io::Error) -> String {
    format!("wake: unavailable ({}), using --interval", cause(e))
}

/// The wait failed after it had been working. As above: `--interval` only.
/// `wake: lost (<cause>), using --interval`.
pub fn wake_failed(e: &std::io::Error) -> String {
    format!("wake: lost ({}), using --interval", cause(e))
}

/// Issue #2909, item 3: an event cycle read `read` of the `of` logins it
/// decides on and took the others' figures from the last reading the watch
/// took of each. Issue #3716: so does any watch cycle that took a spent
/// login's figures from its stored reading. Only counts, never a name or a
/// figure:
/// `wake: read <read> of <of> logins, the others from their last reading`.
pub fn stored(read: usize, of: usize) -> String {
    format!("{READ}{read} of {of} logins, the others from their last reading")
}

/// Issue #3782: how every `wake: read ...` line ([`stored`], [`walked`])
/// begins. Both build their line from it and [`is_read`] matches on it, so
/// a change of wording cannot leave a stopped cycle without its read line.
const READ: &str = "wake: read ";

/// Issue #3782: whether `line` is a cycle's `wake: read ...` line ([`stored`]
/// or [`walked`]), the one line a cycle cut by a stop request still writes.
pub fn is_read(line: &str) -> bool {
    line.starts_with(READ)
}

/// Issue #3728: why a watch cycle's walk of the candidates read no further
/// while candidates were left. [`Unread::words`] ends the [`walked`] line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unread {
    /// A candidate read in the cycle was confirmed and the decision stood.
    Confirmed,
    /// No plan login was left to read, and the decision needed no credit
    /// login.
    Settled,
    /// Issue #3962: the live login's read answered HTTP 429 and it stays.
    LiveRefused,
    /// The cycle's one deadline for its reads passed.
    Deadline,
    /// A stop was requested.
    Stop,
}

impl Unread {
    pub fn words(self) -> &'static str {
        match self {
            Self::Confirmed => "after a confirmed candidate",
            Self::Settled => "as the decision needed no credit login",
            Self::LiveRefused => "after the live login's read answered HTTP 429",
            Self::Deadline => "after the cycle's deadline passed",
            Self::Stop => "after a stop request",
        }
    }
}

/// Issue #3728: a watch cycle read `read` of the `of` logins it could
/// decide on, took `carried` of the others' figures from the last reading
/// the watch took of each, and left `unread` unread, for the reason `why`.
/// Only counts and fixed words, never a name or a figure.
pub fn walked(read: usize, of: usize, carried: usize, unread: usize, why: Unread) -> String {
    format!(
        "{READ}{read} of {of} logins, {carried} from their last reading, \
         {unread} not read {}",
        why.words()
    )
}

/// Issue #1906: why a due swap's walk chose its target, or chose none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Won {
    /// No plan login read or kept had the room the swap needs.
    NoRoom,
    /// The target was the only plan login with that room.
    Only,
    /// The target ranked ahead of the next one by room in every model week.
    ModelRoom,
    /// By a session below `--session-at`.
    SessionBelow,
    /// By more room now.
    Room,
    /// By the lower week, at equal room.
    Week,
    /// Issue #3157: by not being recorded as live in another rotator. Of
    /// two logins with room this comes first; otherwise at equal room and
    /// week.
    NotLiveElsewhere,
    /// By name order, at equal room and week.
    Name,
    /// Issue #3977: the sign-in lifetime preference (#3808) chose the
    /// target over a login the room ranking put first, because the
    /// other's sign-in ends sooner, inside `--sign-in-end-alert-days`.
    Lifetime,
    /// A rule other than the room ranking chose the target: a reset that
    /// has passed, plan room, or the overflow rules.
    Other,
}

impl Won {
    pub fn words(self) -> &'static str {
        match self {
            Self::NoRoom => "no plan login has the session room a swap needs",
            Self::Only => "the target is the only plan login with room",
            Self::ModelRoom => "the target ranks first by room in every model week",
            Self::SessionBelow => "the target ranks first by a session below --session-at",
            Self::Room => "the target ranks first by the most room",
            Self::Week => "the target ranks first by the lower week at equal room",
            Self::NotLiveElsewhere => "the target ranks first by not being live in another rotator",
            Self::Name => "the target ranks first by name at equal room and week",
            Self::Lifetime => "the target was chosen over more room by its later sign-in end",
            Self::Other => "the target was chosen by a rule other than the room ranking",
        }
    }
}

/// Issue #1906: the counts of a due swap's walk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DueCounts {
    /// The plan logins read in the cycle.
    pub read: usize,
    /// The plan logins the cycle could decide on.
    pub of: usize,
    /// The plan logins not read because the reading the watch kept shows
    /// no session room a read could change.
    pub kept: usize,
    /// The plan logins with the room the swap needs.
    pub with_room: usize,
}

/// Issue #1906: a watch cycle with a swap due read `read` of the `of` plan
/// logins before it chose, left `kept` unread on a kept reading with no
/// session room, `with_room` of them had the room the swap needs, and `won`
/// says why the target won. Only counts and fixed words: `wake: swap due,
/// read <read> of <of> plan logins, <kept> kept without session room,
/// <with_room> with room; <why>`.
pub fn due(c: DueCounts, won: Won) -> String {
    format!(
        "wake: swap due, read {} of {} plan logins, {} kept without session room, {} with room; {}",
        c.read,
        c.of,
        c.kept,
        c.with_room,
        won.words()
    )
}

/// The watch was lost or its queue overflowed, and a new one replaced it.
pub const WAKE_REARMED: &str = "wake: watch rebuilt";

/// Fixed words for why the intake could not be made or kept, so the line
/// is evidence an operator can act on and never echoes an OS message. The
/// two inotify limits are named, because they are the likely causes on a
/// busy host and the generic words for them ("disk full", "I/O error")
/// would mislead.
pub fn cause(e: &std::io::Error) -> &'static str {
    match (e.kind(), e.raw_os_error()) {
        (std::io::ErrorKind::Unsupported, _) => "not supported here",
        (_, Some(libc::ENOSPC)) => "inotify watch limit reached",
        (_, Some(libc::EMFILE)) => "descriptor or inotify instance limit reached",
        (kind, _) => crate::commands::sessions::kind_word(kind),
    }
}
