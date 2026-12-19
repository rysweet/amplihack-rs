//! The limit kinds a login can meet, the checks a cycle makes on credit
//! logins, and the overflow fields of a loaded ledger.
//!
//! Issue #3997: no limit is stored as a mark that keeps a login out. A limit
//! a step, the stop hook, `profile note-limit` or an API-key error meets is
//! one event, handed to the next cycle, which counts the login as having no
//! room for that cycle only. The kind tokens below name the limit in that
//! event and in its log lines; [`kind_label`] keeps a token out of every log
//! line.

use super::ledger::{OVERFLOW_TAGS, RotateLedger};

/// Issue #3627: the one call a cycle makes on a credit login.
#[path = "call_check.rs"]
pub(super) mod call_check;

/// Issue #3627: the accepted-call check before a move to a credit login.
#[path = "credit_entry.rs"]
pub(super) mod credit_entry;

/// Issue #3818: the call naming the host's model before a move onto a login with no week for it.
#[path = "model_entry.rs"]
pub(super) mod model_entry;

/// Issue #3768: the model check on a credit login's record of a limit on one model.
#[path = "model_check.rs"]
pub(super) mod model_check;

/// Issue #3768: a move onto a credit login passes over one whose record names a waited model.
#[path = "model_avoid.rs"]
pub(super) mod model_avoid;

/// Issue #3768: the models a running step on this host waits on.
#[path = "model_wait.rs"]
pub(super) mod model_wait;

/// `live_kind` while an API-key profile is live (issue #1700).
pub const LIVE_KIND_PLATFORM: &str = "platform";
/// The API-key errors (issue #1700), as limit kinds.
pub const KEY_EXHAUSTED: &str = "key_exhausted";
pub const KEY_REVOKED: &str = "key_revoked";
pub const KEY_RATE_LIMITED: &str = "key_rate_limited";
pub const KEY_REASONS: [&str; 3] = [KEY_EXHAUSTED, KEY_REVOKED, KEY_RATE_LIMITED];

/// The overflow fields of a loaded ledger: a known `last_cycle.overflow`
/// tag, and (issue #1700) a `live_kind` that is absent or `platform` with a
/// `live`.
pub(super) fn valid_overflow(l: &RotateLedger) -> bool {
    let live_kind_ok = l
        .live_kind
        .as_deref()
        .is_none_or(|k| k == LIVE_KIND_PLATFORM && l.live.is_some());
    let tag_ok = l
        .last_cycle
        .as_ref()
        .and_then(|c| c.overflow.as_deref())
        .is_none_or(|t| OVERFLOW_TAGS.contains(&t));
    tag_ok && live_kind_ok
}

/// The five-hour session window ran out (issue #2909).
pub const SESSION_LIMIT: &str = "session_limit";
/// The seven-day window ran out.
pub const WEEK_LIMIT: &str = "week_limit";
/// The organisation's spend limit was reached.
pub const SPEND_LIMIT: &str = "spend_limit";
/// The account's credit balance ran out.
pub const CREDIT_LIMIT: &str = "credit_limit";

/// Fixed text for a limit kind token, for a log line. The return type is
/// `&'static str`, so no byte a writer chose can reach the rotate log: a
/// token outside the kinds this binary knows is labelled, not quoted.
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        SPEND_LIMIT => "spend limit",
        SESSION_LIMIT => "session limit",
        WEEK_LIMIT => "week limit",
        CREDIT_LIMIT => "credit limit",
        KEY_EXHAUSTED => "API key exhausted",
        KEY_REVOKED => "API key revoked",
        KEY_RATE_LIMITED => "API key rate limited",
        _ => "a limit",
    }
}

#[cfg(test)]
#[path = "tests_issue_2909.rs"]
mod tests_issue_2909;

#[cfg(test)]
#[path = "tests_issue_2910_kind.rs"]
mod tests_issue_2910_kind;
