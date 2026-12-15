//! The rotate ledger, `<root>/.auto-switch.d/rotate/ledger.json`, read
//! loosely: only `version`, `live`, `live_kind`, `alert` and
//! `last_cycle.{at,measured_at,outcome,overflow,live_room}` matter, unknown
//! fields are ignored, and a wrongly typed field reads as absent. The
//! rotator's own reader is strict; the hook must keep working across additions
//! to the ledger (#1656, #1657), so it is not reused.

use serde_json::Value;
use std::path::{Path, PathBuf};

const VERSION: u64 = 1;
/// The largest ledger read. It must hold any ledger the rotator writes:
/// amplihack-cli checks at compile time that the rotator's own limit, worked
/// out from the ledger's fields at their caps, is within it (issue #3887).
pub const MAX_LEDGER_BYTES: u64 = 1024 * 1024;
/// A cycle time this far past `now` is accepted as clock skew; later ones
/// are ignored.
pub(crate) const MAX_SKEW_SECS: i64 = 300;

/// What the hook needs from the ledger.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CycleStatus {
    /// When the last cycle was recorded (at its end), epoch seconds.
    pub at: Option<i64>,
    /// When the usage that cycle relied on was read, epoch seconds. A
    /// `stayed` cycle records when the live reading was taken: a passive
    /// reading's `observed_at`, but never later than when the cycle started
    /// measuring. Every other rotate outcome records when the cycle started
    /// measuring, and `profile switch` records the time of the switch.
    /// Absent for a cycle that measured nothing, and from rotators older
    /// than #1659.
    pub measured_at: Option<i64>,
    /// The last cycle's outcome: `swapped`, `stayed`, `switched`, `held`,
    /// `alerted`, …
    pub outcome: Option<String>,
    /// The rotator's no-capacity alert is set.
    pub alert: bool,
    /// The live profile, when it passes the profile-name rule.
    pub live: Option<String>,
    /// The last cycle's credit-backed overflow tag (issue #1606): `in` (moved
    /// onto an overflow profile), `out` (moved off one) or `on` (stayed on
    /// one). `None` for no overflow activity or any other value.
    pub overflow: Option<String>,
    /// The ledger's `live_kind` is `"platform"` (issue #1700): the live
    /// login is an API-key profile, billed per token. `false` for any other
    /// value, a wrongly typed one, or without a valid `live`.
    pub platform_live: bool,
    /// The last cycle's reading of room on the login it left live (issue
    /// #2857): below the rotator's `--session-at` on the session window and
    /// below 100% on the week. `None` for a cycle that measured nothing
    /// about that login, for a value that is not a JSON boolean, and from a
    /// rotator older than #2857. [`says_room`](CycleStatus::says_room) reads
    /// it, and reads `None` as no room for every outcome but a person's own
    /// `switched`; nothing else reads it.
    pub live_room: Option<bool>,
}

impl CycleStatus {
    /// A login with capacity is in place: no alert, and the last cycle
    /// swapped to a login, stayed on one under the threshold, or recorded a
    /// `profile switch` to one the person chose (`switched`, issue #1691;
    /// held cycles leave that record in place). Any other outcome, known or
    /// not, `held` included, is no capacity.
    ///
    /// Issue #1907: the rotator writes `stayed` only after a fresh,
    /// successful reading of the live login below 100% on both windows (or
    /// for a live API-key profile). A stay on a failed, carried or unknown
    /// probe is `stayed-unread`, which is not capacity here. A no-capacity
    /// ALERT while the live login reads below 100% is stored in
    /// `advisory_alert`, which this reader ignores, so it does not block.
    pub fn has_capacity(&self) -> bool {
        !self.alert
            && matches!(
                self.outcome.as_deref(),
                Some("swapped" | "stayed" | "switched")
            )
    }

    /// Whether this record claims room on the login it left live (issue
    /// #2857): the outcome it records is one that chose a login, and the
    /// reading it carries for that login is room.
    ///
    /// Pure. It reads the outcome and `live_room` and nothing else, no clock
    /// and no file, so [`fresh_room`](Self::fresh_room) and the usage-limit
    /// wait's own gate cannot disagree about what a record claims. It does
    /// not read `alert`; both callers take that from
    /// [`has_capacity`](Self::has_capacity) first.
    ///
    /// Fails closed. An outcome this reader does not know is never room,
    /// whatever the bit says, and a record with no outcome claims nothing.
    ///
    /// The one carve-out is `switched`, a person's own `profile switch`
    /// (issue #1691). The rotator measured nothing about the login that
    /// person chose, so there is no bit to write, and the wake #1691 gave
    /// someone unsticking a waiting run stays. It is lifted only by a record
    /// that positively says `live_room: false`. The incident of 19 November
    /// 2026 was `swapped` throughout, never `switched`, and `swapped` and
    /// `stayed` still need `Some(true)`.
    pub fn says_room(&self) -> bool {
        match self.outcome.as_deref() {
            Some("switched") => self.live_room != Some(false),
            Some("swapped" | "stayed") => self.live_room == Some(true),
            _ => false,
        }
    }

    /// [`fresh_capacity`](Self::fresh_capacity) on a login the record also
    /// claims has room (issue #2857): [`says_room`](Self::says_room).
    ///
    /// It adds a requirement and removes none: the cycle must still be a
    /// fresh one with capacity, and must also claim room. The usage limit
    /// wait wakes on the rotator's capacity only for this, because a swap
    /// onto a login at 98% of its session window is fresh capacity and is
    /// not somewhere a retry can run. The limit-resume hook keeps
    /// `fresh_capacity`, whose meaning is unchanged.
    pub fn fresh_room(&self, start: i64) -> bool {
        self.fresh_capacity(start) && self.says_room()
    }

    /// The live login runs on an overflow profile after the last cycle: it
    /// moved onto one or stayed on one. Capacity is still decided by
    /// [`Self::has_capacity`]; this only says what the capacity costs.
    pub fn on_overflow(&self) -> bool {
        matches!(self.overflow.as_deref(), Some("in" | "on"))
    }

    /// [`has_capacity`](Self::has_capacity), from a cycle whose usage probe
    /// began after a limit hit at `start`: `measured_at` later than
    /// `start`. A ledger from an older rotator has no `measured_at`; then
    /// the cycle must have been recorded more than
    /// [`FRESH_MARGIN_SECS`](super::FRESH_MARGIN_SECS) after `start`.
    pub fn fresh_capacity(&self, start: i64) -> bool {
        self.has_capacity()
            && match self.measured_at {
                Some(measured) => measured > start,
                None => self
                    .at
                    .is_some_and(|at| at > start.saturating_add(super::FRESH_MARGIN_SECS)),
            }
    }
}

/// `<root>/.auto-switch.d/rotate/ledger.json`.
pub fn ledger_path(root: &Path) -> PathBuf {
    root.join(".auto-switch.d")
        .join("rotate")
        .join("ledger.json")
}

/// Parses ledger bytes. `None` for anything over [`MAX_LEDGER_BYTES`], anything that is
/// not a JSON object, or a `version` other than the integer 1.
///
/// `at` and `measured_at` are kept only when `0 < t <= now + 300`; `live`
/// only when it passes
/// [`super::valid_live_name`]. `alert` is set by any non-null value, so a
/// wrongly typed alert still means no capacity.
pub fn parse_cycle(raw: &[u8], now: i64) -> Option<CycleStatus> {
    if raw.len() as u64 > MAX_LEDGER_BYTES {
        return None;
    }
    let value: Value = serde_json::from_slice(raw).ok()?;
    let map = value.as_object()?;
    if map.get("version").and_then(Value::as_u64) != Some(VERSION) {
        return None;
    }
    let last = map.get("last_cycle").and_then(Value::as_object);
    let time = |key| {
        last.and_then(|c| c.get(key))
            .and_then(Value::as_i64)
            .filter(|t| *t > 0 && *t <= now.saturating_add(MAX_SKEW_SECS))
    };
    let outcome = last
        .and_then(|c| c.get("outcome"))
        .and_then(Value::as_str)
        .map(str::to_string);
    let overflow = last
        .and_then(|c| c.get("overflow"))
        .and_then(Value::as_str)
        .filter(|t| matches!(*t, "in" | "out" | "on"))
        .map(str::to_string);
    let alert = map.get("alert").is_some_and(|a| !a.is_null());
    let live = map
        .get("live")
        .and_then(Value::as_str)
        .filter(|n| super::valid_live_name(n))
        .map(str::to_string);
    let platform_live =
        live.is_some() && map.get("live_kind").and_then(Value::as_str) == Some("platform");
    Some(CycleStatus {
        at: time("at"),
        measured_at: time("measured_at"),
        outcome,
        alert,
        live,
        overflow,
        platform_live,
        live_room: last
            .and_then(|c| c.get("live_room"))
            .and_then(Value::as_bool),
    })
}

/// The ledger file under `root`, as the hook sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ledger {
    Missing,
    /// Present but not a private regular file of the current user, larger
    /// than [`MAX_LEDGER_BYTES`], not JSON, or at a version other than 1.
    Unreadable,
    Read(CycleStatus),
}

/// Reads and parses the ledger under `root`. Creates nothing.
#[cfg(unix)]
pub fn read_ledger(root: &Path, now: i64) -> Ledger {
    use crate::secure_files::{owned_by_euid, read_bounded_nofollow, writable_by_others};
    match read_bounded_nofollow(&ledger_path(root), MAX_LEDGER_BYTES) {
        Ok(None) => Ledger::Missing,
        Ok(Some((raw, meta))) if owned_by_euid(&meta) && !writable_by_others(&meta) => {
            parse_cycle(&raw, now).map_or(Ledger::Unreadable, Ledger::Read)
        }
        _ => Ledger::Unreadable,
    }
}

/// Off Unix there is no rotator.
#[cfg(not(unix))]
pub fn read_ledger(_root: &Path, _now: i64) -> Ledger {
    Ledger::Missing
}

/// The ledger's last cycle; `None` unless [`read_ledger`] read it.
pub fn read_cycle(root: &Path, now: i64) -> Option<CycleStatus> {
    match read_ledger(root, now) {
        Ledger::Read(status) => Some(status),
        Ledger::Missing | Ledger::Unreadable => None,
    }
}
