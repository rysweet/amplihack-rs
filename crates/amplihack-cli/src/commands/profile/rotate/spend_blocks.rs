//! Blocks on a login (issues #1606, #2909, #2910): when one ends and which
//! are still in force. The records live in the rotate ledger
//! (`RotateLedger::overflow_blocked`).
//!
//! The `reason` field holds a limit kind. The ledger admits any short token
//! ([`valid_kind`]) rather than a closed list, so a kind written by a newer
//! writer still keeps its login out of the rotator's choices until the
//! recorded reset; [`kind_label`] keeps a stored token out of every log line.
//! The rule and the constants are the ones on the issue #2909 branch, word
//! for word, so the two branches agree.
//!
//! Issue #3505: a block a failed step writes also states, in `kind`, the
//! limit it was written for, while `reason` stays `spend_limit` (#2950).
//! `window_reset` reads it to end a session or week block once a later
//! reading shows that window has reset, and (issue #3537) to end a step's
//! block of any kind on a plan login once a later reading shows both
//! windows below 100%.

use super::decide::Probed;
use super::ledger::{MAX_BLOCK_SECS, MAX_BLOCKS, OVERFLOW_TAGS, RotateLedger, SPEND_LIMIT};
use crate::commands::profile::limit_wait::plan::window;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[path = "window_reset.rs"]
pub(super) mod window_reset;

/// Issue #3568: the accepted-call check on a blocked credit login.
#[path = "call_check.rs"]
pub(super) mod call_check;

/// Issue #3627: the accepted-call check before a move to a credit login.
#[path = "credit_entry.rs"]
pub(super) mod credit_entry;

/// A login not used from `at` until `until`, or until `profile overflow
/// clear`: an overflow profile that reported the organisation's spend limit
/// (until the 1st of the next month, 00:00 UTC), an API-key block, or a
/// block a failed agent step wrote (issues #2890, #2911). Unknown fields are
/// ignored, as they have been since the struct was added (#1695), so a later
/// binary can add one without making this ledger unreadable here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverflowBlock {
    pub at: i64,
    pub until: i64,
    pub reason: String,
    /// Issue #3505: the limit a failed step met (`session_limit`,
    /// `week_limit`, `spend_limit` or `credit_limit`). Absent from every
    /// block the rotator writes itself and from every block written before
    /// this field existed; such a block is never ended by a reading.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

impl OverflowBlock {
    /// An API-key block for `reason`, from `at` until `until`.
    pub fn key(reason: &str, at: i64, until: i64) -> Self {
        Self {
            at,
            until,
            reason: reason.to_string(),
            kind: None,
        }
    }

    /// A spend-limit block recorded at `at`, ending at the inferred monthly
    /// reset. [`OverflowBlock::spend_limit_until`] takes a stated end instead.
    pub fn spend_limit(at: i64) -> Self {
        Self::spend_limit_until(at, spend_reset(at))
    }

    /// The limit the block was written for: its `kind` when it states one,
    /// else its `reason`.
    pub fn limit(&self) -> &str {
        self.kind.as_deref().unwrap_or(&self.reason)
    }
}

/// `live_kind` while an API-key profile is live (issue #1700).
pub const LIVE_KIND_PLATFORM: &str = "platform";
/// The API-key block reasons (issue #1700).
pub const KEY_EXHAUSTED: &str = "key_exhausted";
pub const KEY_REVOKED: &str = "key_revoked";
pub const KEY_RATE_LIMITED: &str = "key_rate_limited";
pub const KEY_REASONS: [&str; 3] = [KEY_EXHAUSTED, KEY_REVOKED, KEY_RATE_LIMITED];

impl OverflowBlock {
    /// A spend-limit block recorded at `at` that ends at the time the limit
    /// message stated (issue #2890), rather than at the inferred monthly
    /// reset of [`OverflowBlock::spend_limit`]. The reason is the same, so
    /// every reader, [`valid_overflow`] included, is unchanged. The caller
    /// checks the span with [`valid_span`].
    pub fn spend_limit_until(at: i64, until: i64) -> Self {
        Self {
            at,
            until,
            reason: SPEND_LIMIT.to_string(),
            kind: None,
        }
    }
}

/// The time rule every stored block obeys: recorded at a positive time,
/// ending after it, and within [`MAX_BLOCK_SECS`] of it, so no block can be
/// made to last for ever. An end that cannot be computed counts as invalid.
///
/// The one expression, shared by the loader's [`valid_overflow`] and by
/// `step_block`, which applies it *before* inserting so that a block a step
/// writes can never make the whole ledger unreadable.
pub(super) fn valid_span(b: &OverflowBlock) -> bool {
    b.at > 0
        && b.at < b.until
        && b.at
            .checked_add(MAX_BLOCK_SECS)
            .is_some_and(|max| b.until <= max)
}

/// The overflow fields of a loaded ledger: a known tag, at most
/// [`MAX_BLOCKS`] blocks, each keyed by a profile name, for a spend limit,
/// recorded at a positive time and ending after it but within
/// [`MAX_BLOCK_SECS`], so no block can be made to last for ever. Issue
/// #2909: the reason is any limit kind [`valid_kind`] admits, not only a spend
/// limit. An end that cannot be computed counts as invalid. Issue #1700: `live_kind` is
/// absent or `platform` with a `live`, and `platform_block` has a key
/// reason and the same time rules. Issue #3505: a block's `kind`, when
/// present, passes [`valid_kind`] too.
pub(super) fn valid_overflow(l: &RotateLedger) -> bool {
    let live_kind_ok = l
        .live_kind
        .as_deref()
        .is_none_or(|k| k == LIVE_KIND_PLATFORM && l.live.is_some());
    let platform_block_ok = l.platform_block.as_ref().is_none_or(|b| {
        KEY_REASONS.contains(&b.reason.as_str()) && valid_span(b) && valid_stated_kind(b)
    });
    let tag_ok = l
        .last_cycle
        .as_ref()
        .and_then(|c| c.overflow.as_deref())
        .is_none_or(|t| OVERFLOW_TAGS.contains(&t));
    tag_ok
        && live_kind_ok
        && platform_block_ok
        && l.overflow_blocked.len() <= MAX_BLOCKS
        && l.overflow_blocked.iter().all(|(name, b)| {
            ProfileName::parse(name).is_ok()
                && valid_kind(&b.reason)
                && valid_span(b)
                && valid_stated_kind(b)
        })
}

/// Issue #3505: a block's `kind` is absent or a token [`valid_kind`] admits,
/// the rule `reason` follows. A well-formed token this binary does not know
/// loads, and no reading ends its block.
fn valid_stated_kind(b: &OverflowBlock) -> bool {
    b.kind.as_deref().is_none_or(valid_kind)
}

/// The five-hour session window ran out (issue #2909).
pub const SESSION_LIMIT: &str = "session_limit";
/// The seven-day window ran out.
pub const WEEK_LIMIT: &str = "week_limit";
/// The account's credit balance ran out.
pub const CREDIT_LIMIT: &str = "credit_limit";

/// The longest limit-kind token a stored block may carry.
const MAX_KIND: usize = 32;

/// Whether `kind` is a limit-kind token a stored block may carry:
/// `^[a-z0-9_]{1,32}$`, checked on bytes, so no case folding, no Unicode
/// and no separator can smuggle a path, a newline or a NUL through.
///
/// A token this binary does not recognise still blocks its login and, for
/// a watching rotator (issue #2909), still contributes a wake time, which is
/// the point: the rotator must honour a limit a newer writer recorded rather
/// than refuse the whole ledger. Every other rule on a block is unchanged:
/// the key is a [`ProfileName`], the span passes [`valid_span`], and a
/// ledger holds at most [`MAX_BLOCKS`].
pub fn valid_kind(kind: &str) -> bool {
    !kind.is_empty()
        && kind.len() <= MAX_KIND
        && kind
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Fixed text for a stored limit kind, for a log line or an ALERT. The
/// return type is `&'static str`, so no byte a writer chose can reach the
/// rotate log: a token outside the kinds this binary knows is labelled, not
/// quoted.
pub fn kind_label(kind: &str) -> &'static str {
    match kind {
        SPEND_LIMIT => "spend limit",
        SESSION_LIMIT => "session limit",
        WEEK_LIMIT => "week limit",
        CREDIT_LIMIT => "credit limit",
        KEY_EXHAUSTED => "API key exhausted",
        KEY_REVOKED => "API key revoked",
        KEY_RATE_LIMITED => "API key rate limited",
        _ => "a recorded limit",
    }
}

/// When an organisation's monthly spend resets, as assumed for a block
/// recorded at `at`: the 1st of the next calendar month, 00:00 UTC. Claude's
/// message gives no reset time, so this is the documented assumption.
pub fn spend_reset(at: i64) -> i64 {
    use chrono::{Datelike, TimeZone, Utc};
    let Some(t) = chrono::DateTime::from_timestamp(at, 0) else {
        return at;
    };
    let (y, m) = if t.month() == 12 {
        (t.year() + 1, 1)
    } else {
        (t.year(), t.month() + 1)
    };
    Utc.with_ymd_and_hms(y, m, 1, 0, 0, 0)
        .single()
        .map_or(at, |d| d.timestamp())
}

/// The blocks still in force at `now` (`now < until`).
pub fn active_blocks(l: &RotateLedger, now: i64) -> BTreeMap<String, OverflowBlock> {
    l.overflow_blocked
        .iter()
        .filter(|(_, b)| now < b.until)
        .map(|(n, b)| (n.clone(), b.clone()))
        .collect()
}

/// Drops the blocks that ended at or before `now`, the API-key block
/// (issue #1700) included.
pub fn prune_blocks(l: &mut RotateLedger, now: i64) {
    l.overflow_blocked.retain(|_, b| now < b.until);
    if l.platform_block.as_ref().is_some_and(|b| now >= b.until) {
        l.platform_block = None;
    }
}

/// Why a cycle blocks an overflow profile, which sets when the block ends
/// and what its ALERT says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockCause {
    /// Claude reported the organisation's spend limit: until [`spend_reset`].
    SpendLimit,
    /// Issue #3504: the live credit login's session window is full, so it
    /// has met its individual spend limit: until the session resets.
    SessionFull,
}

impl BlockCause {
    /// Fixed text for the `--dry-run` line.
    pub fn label(self) -> &'static str {
        match self {
            Self::SpendLimit => "spend limit",
            Self::SessionFull => "session window full",
        }
    }
}

/// The block a cycle at `t` records on overflow profile `name`, and why.
/// `live` is the live login with the probe the decision read for it, or
/// `None` when the cycle kept no probe.
///
/// The overflow decision blocks the live login for a full session window
/// only when its probe reports no spend limit (issue #3504), so that case is
/// told apart here, from the same probe, with no new field on the verdict.
/// Its block ends at the session window's stated reset, held to one session
/// window from `t`, the bound `step_block` applies to a session block, or
/// one session window from `t` when no reset is stated. The reason stays
/// `spend_limit`, which every reader of the ledger, older ones included,
/// already accepts. Every other block ends at the monthly [`spend_reset`].
pub fn planned_block(
    name: &ProfileName,
    live: Option<(&ProfileName, &Probed)>,
    t: i64,
) -> (OverflowBlock, BlockCause) {
    match live {
        Some((n, p)) if n == name && !p.spend_limit => {
            let bound = window(LimitKind::Session).map_or(t, |w| t.saturating_add(w));
            let reset = p.windows.session.and_then(|w| w.resets_at);
            let end = reset.map_or(bound, |r| r.min(bound));
            let block = OverflowBlock::spend_limit_until(t, end);
            (block, BlockCause::SessionFull)
        }
        _ => (OverflowBlock::spend_limit(t), BlockCause::SpendLimit),
    }
}

#[cfg(test)]
#[path = "tests_issue_2909.rs"]
mod tests_issue_2909;

#[cfg(test)]
#[path = "tests_issue_2910_kind.rs"]
mod tests_issue_2910_kind;
