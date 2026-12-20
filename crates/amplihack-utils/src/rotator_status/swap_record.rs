//! The swap record, `<root>/.auto-switch.d/rotate/swap.json` (issue #2085).
//!
//! The rotator (`amplihack profile rotate`) writes one after each swap it
//! makes, under its lock, with mode 0600 through a temp file and a rename.
//! The limit-resume hook waits for a new one and decides with [`judge_at`]
//! whether it resumes a session stopped by a usage limit. The stop time it
//! passes comes from [`read_stop_time`], the only transcript read here.
//!
//! The record holds login names, percentages and epoch seconds only:
//!
//! ```json
//! {"seq":7,"live_login":"spare","from_login":"work","swapped_at":1792591460,
//!  "reading":{"session":12,"week":40,"measured_at":1792591430}}
//! ```
//!
//! A swap onto a marked overflow profile (issue #3484) adds `overflow`, with
//! the profile's tier and whether it met a limit in the cycle that moved
//! onto it (`spend_block`, a name kept for the record's readers):
//!
//! ```json
//! {"seq":8,"live_login":"team-credits","from_login":"work",
//!  "swapped_at":1792591460,
//!  "reading":{"session":0,"week":100,"measured_at":1792591430},
//!  "overflow":{"tier":2,"spend_block":false}}
//! ```
//!
//! Issue #3706 adds `no_room_models` when the login made live has no room
//! for one or more models: a model week at or above `--week-at` with its
//! reset ahead, or a step's standing record of a limit on that model. It
//! holds sorted model nouns from [`LimitModel`]'s closed set:
//!
//! ```json
//! {"seq":9,"live_login":"spare","from_login":"work","swapped_at":1792591460,
//!  "reading":{"session":12,"week":40,"measured_at":1792591430},
//!  "no_room_models":["Fable"]}
//! ```
//!
//! Issue #3777 adds `"rotator_plan_move":true` when the rotator's own
//! cycle made the move between two plan logins. Issue #3867 writes it, with
//! `overflow` at tier 0, for a move onto the credit fallback for want of
//! plan room. Issue #3851 adds `"rotator_credit_move":true` when the
//! rotator's own cycle made the move to or from a credit login, with no
//! API-key login on either side.
//!
//! Unknown fields are ignored, but every field above must be present and
//! well typed. `overflow`, `no_room_models`, `rotator_plan_move` and
//! `rotator_credit_move` may be left out; when `overflow` is there, both of
//! its fields must be. Nothing here creates, changes or locks a file.

use super::ledger::MAX_SKEW_SECS;
use super::valid_live_name;
use crate::limit_model::LimitModel;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The record's file name, in the rotate directory.
pub const SWAP_FILE: &str = "swap.json";
/// A larger record is refused.
pub const MAX_SWAP_BYTES: u64 = 4096;

/// The usage of the login swapped to, as the rotator measured it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapReading {
    /// Percent used in the session window, rounded up.
    pub session: u8,
    /// Percent used in the weekly window, rounded up.
    pub week: u8,
    /// When the measurement started, epoch seconds.
    pub measured_at: i64,
}

/// [`OverflowTarget::tier`] of the API-key profile; tiers 1 to 9 are credit
/// profiles.
pub const API_KEY_TIER: u8 = 10;

/// The login made live is a marked overflow profile (issue #3484). It is
/// billed per token, so its plan figures say nothing about whether it can
/// be used: a credit profile in use is often at 100% of its plan week. What
/// decides is whether it met a limit in the cycle that moved onto it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct OverflowTarget {
    /// Its tier in `overflow=`: 1 to 9 for a credit profile, 10 for the
    /// API-key profile, and [`CREDIT_FALLBACK_TIER`] (0) for the rotator's
    /// credit fallback taken for want of plan room (issue #3867), whose
    /// `spend_block` is a spend limit or credit limit met that cycle. Only
    /// [`SwapRecord::rotator_move_between_logins`] reads it, to tell that
    /// move from a move onto a marked overflow profile.
    pub tier: u8,
    /// It met a limit in the cycle that wrote the record, so it has no room
    /// to spend. The name is kept so older and newer records read alike.
    pub spend_block: bool,
}

/// The [`OverflowTarget::tier`] of a move onto the rotator's credit
/// fallback (issue #3867). That profile is not marked overflow: the move is
/// between two subscription logins, as the swap itself treats it, and only
/// its room is judged as on credits.
pub const CREDIT_FALLBACK_TIER: u8 = 0;

/// One swap.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwapRecord {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_org: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_org: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub affinity: Option<crate::organisation_affinity::Affinity>,
    /// The previous record's `seq + 1`, or 1. Never compared for order.
    pub seq: u64,
    /// The login made live.
    pub live_login: String,
    /// The login that was live before.
    pub from_login: String,
    /// When the swap was made, epoch seconds.
    pub swapped_at: i64,
    pub reading: SwapReading,
    /// Present only when the login made live is a marked overflow profile
    /// (issue #3484). A reader without this field judges such a record on
    /// its figures, and an unknown figure is written as 100, so that reader
    /// waits rather than resuming onto a window it knows nothing about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow: Option<OverflowTarget>,
    /// Issue #3706: the models the login made live had no room for at the
    /// swap, as sorted [`LimitModel`] nouns: a model week at or above
    /// `--week-at` with its reset ahead, or a step's standing record of a
    /// limit on that model. Empty, and left out, when it had room for every
    /// model it reports. A reader without this field judges the record on
    /// its figures alone, as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_room_models: Vec<String>,
    /// Issue #3777: the rotator's own cycle made this move, and both logins
    /// are plan logins (neither an API-key login nor marked for overflow).
    /// Left out, and read as `false`, for a `profile switch`, an overflow
    /// or API-key move and a record from an older rotator. The
    /// `move-resume` hook decides on this field, which stays with the move
    /// however many cycles the rotator records after it, and not on the
    /// ledger's last cycle, which the next quiet cycle overwrites.
    ///
    /// Issue #3867: a move onto the credit fallback for want of plan room is
    /// such a move, and is written with `overflow` at
    /// [`CREDIT_FALLBACK_TIER`] as well, so its room is read as on credits.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rotator_plan_move: bool,
    /// Issue #3851: the rotator's own cycle made this move, and one side or
    /// both is a credit login (marked for overflow below the API-key tier),
    /// with no API-key login on either side. Left out, and read as `false`,
    /// for a `profile switch`, a move between plan logins (that is
    /// `rotator_plan_move`), an API-key move and a record from an older
    /// rotator. The two fields are never both `true`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub rotator_credit_move: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl SwapRecord {
    /// Whether the rotator's own cycle made this move between logins that
    /// the `move-resume` hook acts on. That is either
    /// [`Self::rotator_plan_move`] onto a login that is not a marked
    /// overflow profile (a move onto the credit fallback, `overflow` at
    /// [`CREDIT_FALLBACK_TIER`], issue #3867, is one), or, issue #3851,
    /// [`Self::rotator_credit_move`] onto a login below [`API_KEY_TIER`]. A
    /// hand switch and a move onto the API-key profile are neither.
    pub fn rotator_move_between_logins(&self) -> bool {
        let plan =
            self.rotator_plan_move && self.overflow.is_none_or(|o| o.tier == CREDIT_FALLBACK_TIER);
        let credit =
            self.rotator_credit_move && self.overflow.is_none_or(|o| o.tier < API_KEY_TIER);
        plan || credit
    }

    /// Whether the login this record made live has room. For a marked
    /// overflow profile ([`SwapRecord::overflow`]), that it met no limit in
    /// the cycle that moved onto it; for any other login, both windows under 100%. The one
    /// rule [`judge_at`] and a standing session's relaunch (issue #2912)
    /// both use.
    pub fn has_room(&self) -> bool {
        match self.overflow {
            Some(o) => !o.spend_block,
            None => self.reading.session < 100 && self.reading.week < 100,
        }
    }

    /// Issue #3706: whether the login this record made live has room for a
    /// session stopped by `model`'s own limit: [`Self::has_room`], and
    /// `model` not among [`Self::no_room_models`]. A stop that names no
    /// model is [`Self::has_room`] alone. A noun outside [`LimitModel`]'s
    /// set, as a later writer might add, names no model this reader knows.
    pub fn has_room_for(&self, model: Option<LimitModel>) -> bool {
        self.has_room()
            && model.is_none_or(|m| {
                !self
                    .no_room_models
                    .iter()
                    .any(|n| LimitModel::parse(n) == Some(m))
            })
    }
}

/// What a record means for a session stopped at `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judgement {
    /// The record is the one seen when the hook started, and it was swapped
    /// before the stop: no new swap.
    Same,
    /// The swap finished before the stop (D5). The measurement may be
    /// earlier still: the rotator measures before it swaps, and a session
    /// that stops in between stopped on the login swapped away from.
    Stale,
    /// The login swapped to has no room ([`SwapRecord::has_room`]): a
    /// window at or above 100%, or, for a marked overflow profile, a limit
    /// met in the cycle that moved onto it. Issue #3706: for a stop on one model's limit
    /// ([`judge_model_at`]), also no room for that model.
    NoRoom,
    /// A new swap after the stop, onto a login with room.
    Resume,
}

/// `<root>/.auto-switch.d/rotate`.
pub fn rotate_dir(root: &Path) -> PathBuf {
    root.join(".auto-switch.d").join("rotate")
}

/// `<root>/.auto-switch.d/rotate/swap.json`.
pub fn swap_path(root: &Path) -> PathBuf {
    rotate_dir(root).join(SWAP_FILE)
}

/// Parses record bytes read at `now`. `None` for anything over 4096 bytes,
/// anything that is not the schema, a login name that fails
/// [`valid_live_name`], or a time outside `0 < t <= now + 300`.
pub fn parse_swap(raw: &[u8], now: i64) -> Option<SwapRecord> {
    if raw.len() as u64 > MAX_SWAP_BYTES {
        return None;
    }
    let r: SwapRecord = serde_json::from_slice(raw).ok()?;
    use crate::organisation_affinity::{Affinity, valid_id};
    if ![&r.from_org, &r.to_org]
        .into_iter()
        .all(|o| o.as_deref().is_none_or(valid_id))
        || r.affinity
            .is_some_and(|a| a != Affinity::between(r.from_org.as_deref(), r.to_org.as_deref()))
    {
        return None;
    }
    let time_ok = |t: i64| t > 0 && t <= now.saturating_add(MAX_SKEW_SECS);
    let names_ok = valid_live_name(&r.live_login) && valid_live_name(&r.from_login);
    (names_ok && time_ok(r.swapped_at) && time_ok(r.reading.measured_at)).then_some(r)
}

/// Reads and parses the record under `root` at `now`. `None` when it is
/// missing, a symlink, not a regular file, not owned by the current user,
/// writable by the group or others, too large or not a valid record.
#[cfg(unix)]
pub fn read_swap(root: &Path, now: i64) -> Option<SwapRecord> {
    use crate::secure_files::{owned_by_euid, read_bounded_nofollow};
    use std::os::unix::fs::MetadataExt;
    match read_bounded_nofollow(&swap_path(root), MAX_SWAP_BYTES) {
        Ok(Some((raw, meta))) if owned_by_euid(&meta) && meta.mode() & 0o022 == 0 => {
            parse_swap(&raw, now)
        }
        _ => None,
    }
}

/// Off Unix there is no rotator.
#[cfg(not(unix))]
pub fn read_swap(_root: &Path, _now: i64) -> Option<SwapRecord> {
    None
}

/// How many whole seconds before the hook's start a swap may have finished
/// and still be after the stop, when the stop time is not known.
///
/// This is the fallback. When [`read_stop_time`] gives the stop time, the
/// threshold is the lower of the stop and `start - STOP_SLACK_SECS` (see
/// [`after_stop_at`]), so a known stop only ever widens the window.
///
/// Without a stop time the hook knows only when it started (`start`), a
/// moment after the stop. Both `start` and `swapped_at` are whole epoch
/// seconds, truncated, and the rotator takes `swapped_at` after the swap
/// has finished. A swap that finished after the stop therefore has
/// `swapped_at >= floor(stop) >= start - 1` whenever the hook started less
/// than a second after the stop: the stop and the swap can share a second
/// with `start`, or fall in the second before it. So a record counts as
/// before the stop only when `swapped_at < start - STOP_SLACK_SECS`.
///
/// The error this allows goes the cheap way. A swap that finished in that
/// second but just before the stop is read as after it, and the session is
/// sent one `continue` it may not need. Reading a swap after the stop as
/// before it would leave the session waiting for the next swap, up to the
/// hook's 7-day limit, with nothing to show why.
pub const STOP_SLACK_SECS: i64 = 1;

/// The most bytes [`read_stop_time`] reads from the end of a transcript.
pub const STOP_TAIL_BYTES: u64 = 65_536;

/// The only field read from a transcript entry.
#[derive(Deserialize)]
struct LastEntry {
    timestamp: String,
}

/// When the session stopped, in whole epoch seconds (rounded down): the
/// `timestamp` of the last complete entry in the session's transcript that
/// has one.
///
/// Only the last [`STOP_TAIL_BYTES`] of the file are read. A partial last
/// line (no newline yet) is ignored, and so is a partial first line when the
/// read starts inside the file. The complete lines are read from the last
/// one back, and the first that is JSON with an RFC 3339 `timestamp` string
/// within `0 < t <= start` gives the time. Lines without one are passed
/// over (issue #3994): current clients write untimed lines such as
/// `last-prompt` and `cost-state` after the limit error when a session
/// ends, and a print-mode session ends while its hook starts.
///
/// A time taken from an earlier timed line can be earlier than the true
/// stop, and that has two costs. For a swap record it errs the cheap way
/// (see [`STOP_SLACK_SECS`]): a swap between that line and the stop is read
/// as after the stop, and the session gets one `continue` it may not need.
/// For the block the rotator writes from the stop (`profile note-limit`),
/// the earlier time is the block's `at`, and a reading taken after that
/// `at` but before the true stop that still showed room ends the new block
/// by the #3537 room test, which asks only that a reading follow `at`. The
/// gap is the time between the last timed line and the stop, usually a
/// moment, and a session or week that is in fact full reads full after
/// the stop, but a reading inside that gap is not ruled out.
///
/// `None` when the file is missing, a symlink, not a regular file, not
/// owned by the current user or writable by the group or others, or when no
/// complete line in the tail has such a time. Nothing is logged and no error is
/// returned, so no byte of the transcript can reach a log or a message.
/// Symlinks in parent directories are followed; the checks apply to the
/// opened file. A FIFO never blocks the open.
#[cfg(unix)]
pub fn read_stop_time(transcript: &Path, start: i64) -> Option<i64> {
    use crate::secure_files::owned_by_euid;
    use std::io::{Read, Seek, SeekFrom};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(transcript)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || !owned_by_euid(&meta) || meta.mode() & 0o022 != 0 {
        return None;
    }
    let off = meta.len().saturating_sub(STOP_TAIL_BYTES);
    file.seek(SeekFrom::Start(off)).ok()?;
    // Bounded even if the file has grown since the size was read.
    let mut raw = Vec::new();
    file.take(STOP_TAIL_BYTES).read_to_end(&mut raw).ok()?;
    // Everything after the last newline is a line still being written.
    let end = raw.iter().rposition(|&b| b == b'\n')?;
    let mut complete = raw.get(..end)?;
    if off > 0 {
        // The read began inside a line: drop it.
        let first = complete.iter().position(|&b| b == b'\n')?;
        complete = complete.get(first + 1..)?;
    }
    complete.split(|&b| b == b'\n').rev().find_map(|line| {
        let entry: LastEntry = serde_json::from_slice(line).ok()?;
        let t = chrono::DateTime::parse_from_rfc3339(&entry.timestamp)
            .ok()?
            .timestamp();
        (t > 0 && t <= start).then_some(t)
    })
}

/// Off Unix there is no rotator, so no stop time is needed.
#[cfg(not(unix))]
pub fn read_stop_time(_transcript: &Path, _start: i64) -> Option<i64> {
    None
}

/// [`after_stop_at`] with no stop time.
pub fn after_stop(swapped_at: i64, start: i64, resumed_at: Option<i64>) -> bool {
    after_stop_at(swapped_at, start, None, resumed_at)
}

/// Whether a swap at `swapped_at` may have finished after a stop at `stop`
/// (from [`read_stop_time`]; `None` when unknown) whose hook started at
/// `start`, in a session last resumed at `resumed_at`.
///
/// The swap must be at or after `min(stop, start - STOP_SLACK_SECS)`, or
/// `start - STOP_SLACK_SECS` with no stop (see [`STOP_SLACK_SECS`]). Taking
/// the lower of the two means a known stop never makes the rule stricter
/// than the fallback; it only lets a hook that started late still see a
/// swap made between the stop and its start.
///
/// A swap at or before the session's last resume is always before the
/// stop: the session ran again after that resume, so it stopped later. This
/// is what keeps the allowance from waking a session twice on one swap
/// when, once resumed, it hits a limit again soon after.
pub fn after_stop_at(
    swapped_at: i64,
    start: i64,
    stop: Option<i64>,
    resumed_at: Option<i64>,
) -> bool {
    let fallback = start.saturating_sub(STOP_SLACK_SECS);
    let threshold = stop.map_or(fallback, |s| s.min(fallback));
    swapped_at >= threshold && resumed_at.is_none_or(|r| swapped_at > r)
}

/// Whether `record`, seen when the hook started at `start`, may be a swap
/// made between the stop and that start: dated no later than `start` and
/// after the stop by [`after_stop_at`]. Such a snapshot is not `Same`
/// ([`judge_at`]). Without a stop time, [`stopped_on_outgoing`] uses this
/// rule for the event key.
pub fn noted_after_stop(
    record: &SwapRecord,
    start: i64,
    stop: Option<i64>,
    resumed_at: Option<i64>,
) -> bool {
    record.swapped_at <= start && after_stop_at(record.swapped_at, start, stop, resumed_at)
}

/// Whether a session stopped at `stop` (`None` when unknown), whose hook
/// started at `start` and noted `record`, stopped on `record.from_login`
/// rather than on the live login (#2235). The hook's event key names that
/// login.
///
/// With a stop time the swap must fall between one second before the stop
/// and the hook's start: `stop - STOP_SLACK_SECS <= swapped_at <= start`.
/// The lower bound depends on the stop alone, never on `start` (when this
/// copy of the hook happened to run) or on the session's resumes, so every
/// delivery of one stop gets the same key, whenever it starts and before or
/// after the stop is resumed. A repeat delivery is therefore always a
/// `duplicate`; it never waits for a later swap and resumes the session a
/// second time.
///
/// The one-second allowance is the same one [`STOP_SLACK_SECS`] gives the
/// resume decision when the hook starts in the stop's second: the stop and
/// a swap that finished just after it can be truncated into adjacent whole
/// seconds. A session resumed on a swap one second before its stop, through
/// that allowance, therefore has its event named for `from_login`, and a
/// later stop on the new login with the same text is not a `duplicate`: its
/// own stop is later, so the old swap is below its bound and it keys on the
/// live login.
///
/// This is not the same predicate as the resume decision, and does not try
/// to be. [`after_stop_at`] uses `min(stop, start - STOP_SLACK_SECS)`, which
/// depends on `start`. They differ only when the hook starts two or more
/// seconds after the stop and the swap is in the second before the stop:
/// the key names `from_login`, while the resume decision reads that swap as
/// before the stop (`Same`) and waits for the next one. Naming the login
/// the swap left is the reading that keeps repeat deliveries together; it
/// costs nothing but the event's name, since the hook still resumes only on
/// a later swap. The same reading has one cost: a session resumed on that
/// very swap in the second before its next stop, which stops again with
/// the same text, and whose hook then starts two or more seconds late, gets
/// the earlier event's key and is a `duplicate`. That needs a resume, a
/// fresh limit and a late hook all within about two seconds; the session is
/// left stopped rather than sent keys twice.
///
/// Without a stop time this is [`noted_after_stop`], whose
/// [`STOP_SLACK_SECS`] window and last-resume bound are all the hook has.
pub fn stopped_on_outgoing(
    record: &SwapRecord,
    start: i64,
    stop: Option<i64>,
    resumed_at: Option<i64>,
) -> bool {
    match stop {
        Some(s) => {
            s.saturating_sub(STOP_SLACK_SECS) <= record.swapped_at && record.swapped_at <= start
        }
        None => noted_after_stop(record, start, None, resumed_at),
    }
}

/// [`judge_at`] with no stop time.
pub fn judge(
    snapshot: Option<&SwapRecord>,
    record: &SwapRecord,
    start: i64,
    resumed_at: Option<i64>,
) -> Judgement {
    judge_at(snapshot, record, start, None, resumed_at)
}

/// Whether `record` resumes a session stopped at `stop` (`None` when
/// unknown) whose hook started at `start` and saw `snapshot` then, for a
/// session last resumed at `resumed_at` (from the hook's guard; `None` when
/// it was never resumed). Checked in the order Same, Stale, NoRoom, then
/// Resume. `seq` is never compared for order: a record that differs from
/// the snapshot and is newer than the stop is a new swap, so a reset `seq`
/// still resumes and a replayed old record is stale.
///
/// A snapshot that may itself be after the stop and is not later than
/// `start` ([`noted_after_stop`]) is not `Same`: a swap can finish between the stop
/// and the hook's start, and the hook then notes it at once. That record is
/// judged on room like any other, so the session stopped on the outgoing
/// login still resumes. A snapshot dated after `start` cannot be such a
/// swap (it was already on disk when the hook started), so a clock that
/// runs ahead never makes a noted record resume.
pub fn judge_at(
    snapshot: Option<&SwapRecord>,
    record: &SwapRecord,
    start: i64,
    stop: Option<i64>,
    resumed_at: Option<i64>,
) -> Judgement {
    judge_model_at(snapshot, record, start, stop, resumed_at, None)
}

/// Issue #3706: [`judge_at`] for a session stopped by `model`'s own limit
/// (`None` for a stop that names no model). The order is the same; the
/// room test is [`SwapRecord::has_room_for`], so a session stopped by the
/// Fable limit is not resumed onto a login the record lists as without room
/// for Fable, and waits for the next swap as on any `NoRoom`. With `None`
/// this is [`judge_at`] exactly.
pub fn judge_model_at(
    snapshot: Option<&SwapRecord>,
    record: &SwapRecord,
    start: i64,
    stop: Option<i64>,
    resumed_at: Option<i64>,
    model: Option<LimitModel>,
) -> Judgement {
    let after = after_stop_at(record.swapped_at, start, stop, resumed_at);
    if snapshot == Some(record) && !noted_after_stop(record, start, stop, resumed_at) {
        Judgement::Same
    } else if !after {
        Judgement::Stale
    } else if !record.has_room_for(model) {
        Judgement::NoRoom
    } else {
        Judgement::Resume
    }
}
