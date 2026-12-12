//! `<root>/.auto-switch.d/rotate/`: the rotate ledger and journal, the pid
//! file and the log (D7), versioned, capped at 64 KiB and written privately
//! and atomically. The journal rejects unknown fields; the ledger ignores
//! them (#1659). A file that fails to parse is reported, never overwritten.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    check_root_private, ensure_private_dir, euid, fsync_dir, now, parse_position as position,
    read_bounded_nofollow, writable_by_others, write_private_atomic,
};
use crate::commands::profile::name::ProfileName;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::alert::valid_alerts;
pub use super::hand_fields::{HandSuspect, MAX_GUIDANCE_LINE, MAX_GUIDANCE_LINES, unprintable};
use super::hand_fields::{valid_guidance, valid_hand_suspect, valid_lost_login, valid_name};
pub use super::older_readers::for_older_readers;
#[path = "high_water.rs"]
pub mod high_water;
/// Issue #3706: a step's limit on one model, recorded per login and model.
#[path = "model_limit.rs"]
pub mod model_limit;
use super::plan_room::no_room::{self, NoRoom};
#[cfg(test)]
pub use super::spend_blocks::KEY_REASONS;
use super::spend_blocks::valid_overflow;
pub use super::spend_blocks::{
    KEY_EXHAUSTED, KEY_RATE_LIMITED, KEY_REVOKED, LIVE_KIND_PLATFORM, OverflowBlock, active_blocks,
    prune_blocks, spend_reset,
};
const VERSION: u32 = 1;
const MAX_STATE: u64 = 64 * 1024;
/// The longest account value accepted (an e-mail address is at most 320).
pub const MAX_ACCOUNT: usize = 320;

/// The `last_cycle.outcome` written by `profile switch NAME` (issue #1691):
/// the person vouches for NAME's login, so the limit-resume hook counts it as
/// capacity measured at the switch. A held cycle never replaces it.
pub const SWITCHED: &str = "switched";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LastCycle {
    /// When the cycle was recorded, at its end.
    pub at: i64,
    /// When the usage the cycle relied on was read (issue #1659): a waiting
    /// limit-resume hook trusts only a measurement taken after its limit.
    /// A `stayed` cycle records when the live reading was taken: a passive
    /// reading's `observed_at`, but never later than when the cycle started
    /// measuring (see `capacity::recorded_at`). Every other rotate outcome
    /// records when the cycle started measuring. [`SWITCHED`] records the
    /// time of the switch. Absent for a cycle that measured nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_at: Option<i64>,
    pub outcome: String,
    /// The credit-backed overflow tag (issue #1606): `in`, `out` or `on`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overflow: Option<String>,
    /// Room on the login live after this cycle, by `plan_room::room_under`
    /// (issue #2857). Absent when nothing was measured; the wait reads that
    /// as no room.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_room: Option<bool>,
}

/// The tags `LastCycle.overflow` may hold.
pub const OVERFLOW_TAGS: [&str; 3] = ["in", "out", "on"];
/// The only reason an overflow profile is blocked.
pub const SPEND_LIMIT: &str = "spend_limit";
/// The most overflow blocks a ledger may hold.
pub const MAX_BLOCKS: usize = 256;
/// The longest a loaded block may last. The writer uses the next spend
/// reset, at most 31 days away; the slack lets a later change take the
/// reset from Claude's message without invalidating older ledgers.
pub const MAX_BLOCK_SECS: i64 = 62 * 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RotateLedger {
    pub version: u32,
    /// The profile whose login is in `~/.claude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,
    /// That login's account (`accountUuid`, else `emailAddress`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// Full credential-bound identity; a legacy key alone cannot prove ownership.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub login_identity: Option<super::login_identity::Identity>,
    /// Issue #3808: incoming file proof from the last completed swap only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_credentials: Option<super::swap_provenance::LiveCredentials>,
    /// Ended logins preserved by rename, ineligible until replaced.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub needs_sign_in: BTreeMap<String, super::needs_sign_in::Login>,
    /// Last conclusively ended live file. Display evidence only, never ownership
    /// or last-swap provenance. Replacement material supersedes this observation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_observation: Option<super::needs_sign_in::Login>,
    /// When `live` last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swapped_at: Option<i64>,
    /// When the last swap installed the live login: `swap_finish` (#2218).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_login_at: Option<i64>,
    /// The profile swapped out by the last swap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// The ALERT de-duplication key, `<kind>:<live or ->`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alert: Option<String>,
    /// Issue #1907: a no-capacity ALERT's key while the live login still
    /// read below 100%, so it does not block a resume; never with `alert`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub advisory_alert: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_cycle: Option<LastCycle>,
    /// Overflow profiles blocked by a spend limit, by profile name.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overflow_blocked: BTreeMap<String, OverflowBlock>,
    /// The current hand-change note, or ALERT and `fix` lines (#1693, #1886).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guidance: Option<Vec<String>>,
    /// The open hand-change suspicion (issue #1886); no reading, no account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_suspect: Option<HandSuspect>,
    /// When `~/.claude.json` was first found with no readable account under a
    /// ledger-named live profile; after [`HOME_UNREADABLE_GRACE`] the
    /// `home-unreadable` ALERT gets `fix` lines (#1702 review).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_unreadable_since: Option<i64>,
    /// Profiles recorded as live that lost their login to a manual `/login`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lost_login: Vec<String>,
    /// `"platform"` for API-key profiles, absent for subscriptions (#1700).
    /// Repaired each cycle for readers that cannot detect kinds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_kind: Option<String>,
    /// The API-key block (issue #1700): it covers every API-key profile.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub platform_block: Option<OverflowBlock>,
    /// The logins the last measuring cycle found with no room (issue
    /// #1804), for auto-switch, which cannot read the login in `~/.claude`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_room: Option<NoRoom>,
    /// Logins left while full, by name, at the swap's epoch seconds (#1870).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub swapped_away: BTreeMap<String, i64>,
    /// Issue #3181: the highest reading of each login in its window.
    #[serde(default, skip_serializing_if = "high_water::HighWater::is_empty")]
    pub high_water: high_water::HighWater,
    /// Issue #3706: a step's limit on one model, by login and model. Never a block.
    #[serde(default, skip_serializing_if = "model_limit::ModelLimits::is_empty")]
    pub model_limits: model_limit::ModelLimits,
    /// Issue #3750: the sign-in end ALERTs written, by login. Entries it
    /// cannot use are dropped on load, never refusing the ledger.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "super::sign_in_end_record::lenient"
    )]
    pub sign_in_end_alerts: BTreeMap<String, super::sign_in_end::SignInEndAlert>,
    /// Previous login metadata and key presence detect lost OAuth tokens (#3748).
    /// Unusable entries are dropped on load without refusing the ledger.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "super::login_files::lenient"
    )]
    pub login_files: super::login_files::LoginFiles,
    /// Last switch time, until a later cycle rereads the live login (#3774).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub switch_reread: Option<i64>,
}

#[path = "ledger_default.rs"]
mod default_impl;

#[path = "swap_journal.rs"]
mod journal;
pub use journal::{Phase, RotateJournal};

/// Paths of the rotate state.
#[derive(Debug, Clone)]
pub struct RotateState {
    pub root: PathBuf,
    pub dir: PathBuf,
    pub ledger: PathBuf,
    pub journal: PathBuf,
    /// The rotation pin written by `profile switch NAME` (issue #1691); read
    /// and written only by `pin.rs`.
    pub pin: PathBuf,
    pub pid: PathBuf,
    pub log: PathBuf,
    pub log1: PathBuf,
    /// The background process's own stdout and stderr.
    pub err: PathBuf,
}

/// A state file amplihack may act on: this user's, and not writable by the group or others.
pub(super) fn trusted(m: &std::fs::Metadata) -> bool {
    m.uid() == euid() && !writable_by_others(m)
}

fn inconsistent(msg: impl Into<String>) -> ProfileError {
    ProfileError::RotateInconsistent(msg.into())
}

/// Issue #1947: fixed field refusal reasons from [`RotateState::load_ledger`].
/// Safe for the unreadable-ledger stop and `status`; never stored values.
const FIELD_REFUSALS: [&str; 10] = [
    "unknown version",
    "invalid profile name",
    "invalid account or alert",
    "invalid overflow field",
    "invalid no_room",
    "invalid hand-change field",
    "invalid login_identity",
    "invalid live_credentials",
    "invalid needs_sign_in",
    "invalid ended_observation",
];

/// The load error for a refused field; `reason` is one of [`FIELD_REFUSALS`].
fn refuse(reason: &'static str) -> ProfileError {
    debug_assert!(FIELD_REFUSALS.contains(&reason), "{reason}");
    inconsistent(format!("rotate ledger: {reason}"))
}

/// The fixed reason a failed ledger load gave when it refused a field. `None`
/// for every other failure, such as a read or parse error, whose text may
/// hold a path or a position and is not shown.
pub fn refused_field(e: &ProfileError) -> Option<&'static str> {
    let ProfileError::RotateInconsistent(m) = e else {
        return None;
    };
    let reason = m.strip_prefix("rotate ledger: ")?;
    FIELD_REFUSALS.iter().copied().find(|r| *r == reason)
}

/// An account value amplihack may store: non-empty, at most 320 bytes, no
/// control or bidirectional-override characters ([`unprintable`]).
pub fn safe_account(v: &str) -> bool {
    !v.is_empty() && v.len() <= MAX_ACCOUNT && !v.chars().any(unprintable)
}

impl RotateState {
    /// `root` is canonicalised when it exists.
    pub fn new(root: &Path) -> Self {
        let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let dir = root.join(".auto-switch.d").join("rotate");
        Self {
            ledger: dir.join("ledger.json"),
            journal: dir.join("journal.json"),
            pin: dir.join("pin"),
            pid: dir.join("rotate.pid"),
            log: dir.join("rotate.log"),
            log1: dir.join("rotate.log.1"),
            err: dir.join("rotate.err"),
            dir,
            root,
        }
    }

    /// Checks the root and creates the state directories, private.
    pub fn ensure(&self) -> Result<(), ProfileError> {
        let refuse =
            |what: &str, e: std::io::Error| ProfileError::RotateRefused(format!("{what} {e}"));
        check_root_private(&self.root).map_err(|e| refuse("profile root", e))?;
        let parent = self.dir.parent().unwrap_or(&self.root);
        ensure_private_dir(parent).map_err(|e| refuse(".auto-switch.d", e))?;
        ensure_private_dir(&self.dir).map_err(|e| refuse(".auto-switch.d/rotate", e))
    }

    /// A state file: `None` when missing; an error for a symlink, a file
    /// over 64 KiB, or one that is someone else's or writable by others.
    pub(super) fn read(&self, path: &Path, what: &str) -> Result<Option<Vec<u8>>, ProfileError> {
        match read_bounded_nofollow(path, MAX_STATE) {
            Ok(None) => Ok(None),
            Ok(Some((raw, m))) if trusted(&m) => Ok(Some(raw)),
            Ok(Some(_)) => Err(inconsistent(format!("{what}: not a private file"))),
            Err(e) => Err(inconsistent(format!("{what}: {e}"))),
        }
    }

    pub(super) fn write(&self, name: &str, bytes: &[u8]) -> Result<(), ProfileError> {
        self.ensure()?;
        write_private_atomic(&self.dir, name, bytes).map_err(ProfileError::Io)
    }

    pub fn load_ledger(&self) -> Result<Option<RotateLedger>, ProfileError> {
        const WHAT: &str = "rotate ledger";
        let Some(raw) = self.read(&self.ledger, WHAT)? else {
            return Ok(None);
        };
        let mut l: RotateLedger = serde_json::from_slice(&raw)
            .map_err(|e| inconsistent(format!("{WHAT}: {}", position(&e))))?;
        if l.version != VERSION {
            return Err(refuse("unknown version"));
        }
        if !valid_name(l.live.as_deref()) || !valid_name(l.previous.as_deref()) {
            return Err(refuse("invalid profile name"));
        }
        if l.account.as_deref().is_some_and(|a| !safe_account(a)) || !valid_alerts(&l) {
            return Err(refuse("invalid account or alert"));
        }
        if !valid_overflow(&l) {
            return Err(refuse("invalid overflow field"));
        }
        if !no_room::valid(l.no_room.as_ref()) {
            return Err(refuse("invalid no_room"));
        }
        if !valid_guidance(l.guidance.as_deref())
            || !valid_lost_login(&l.lost_login)
            || !valid_hand_suspect(l.hand_suspect.as_ref())
        {
            return Err(refuse("invalid hand-change field"));
        }
        if l.login_identity.as_ref().is_some_and(|i| !i.valid()) {
            return Err(refuse("invalid login_identity"));
        }
        if l.live_credentials
            .as_ref()
            .is_some_and(|p| ProfileName::parse(&p.profile).is_err() || p.ino == 0)
        {
            return Err(refuse("invalid live_credentials"));
        }
        if l.needs_sign_in
            .iter()
            .any(|(name, file)| ProfileName::parse(name).is_err() || !file.valid())
        {
            return Err(refuse("invalid needs_sign_in"));
        }
        if l.ended_observation
            .as_ref()
            .is_some_and(|file| !file.valid())
        {
            return Err(refuse("invalid ended_observation"));
        }
        high_water::on_load(&mut l, now());
        Ok(Some(l))
    }

    /// Writes the ledger. While a rotator from another amplihack binary
    /// runs ([`Self::foreign_rotator`]), it is written as that binary reads
    /// it ([`for_older_readers`]).
    pub fn save_ledger(&self, l: &RotateLedger) -> Result<(), ProfileError> {
        let older = self.foreign_rotator().is_some();
        let bytes = serde_json::to_vec_pretty(&for_older_readers(l, older))
            .map_err(|e| inconsistent(e.to_string()))?;
        self.write("ledger.json", &bytes)
    }

    /// The pid of a running `profile rotate watch` whose executable is not
    /// this process's, for example one started before an upgrade.
    pub fn foreign_rotator(&self) -> Option<u32> {
        self.foreign_rotator_at(
            &super::daemon::proc_root(),
            std::env::current_exe().ok().as_deref(),
        )
    }

    /// [`Self::foreign_rotator`] against another `/proc` and executable.
    pub fn foreign_rotator_at(&self, proc_root: &Path, exe: Option<&Path>) -> Option<u32> {
        amplihack_utils::rotator_status::foreign_rotator(&self.pid, proc_root, exe)
    }

    pub fn load_journal(&self) -> Result<Option<RotateJournal>, ProfileError> {
        const WHAT: &str = "rotate journal";
        let Some(raw) = self.read(&self.journal, WHAT)? else {
            return Ok(None);
        };
        let j: RotateJournal = serde_json::from_slice(&raw)
            .map_err(|e| inconsistent(format!("{WHAT}: {}", position(&e))))?;
        if j.version != VERSION {
            return Err(inconsistent(format!("{WHAT}: unknown version")));
        }
        if ProfileName::parse(&j.from).is_err() || ProfileName::parse(&j.to).is_err() {
            return Err(inconsistent(format!("{WHAT}: invalid profile name")));
        }
        if j.ended_login.as_ref().is_some_and(|file| {
            !file.valid()
                || file.ino != j.live_ino
                || j.adopt
                || j.identity
                    .as_ref()
                    .and_then(|i| i.outgoing.as_ref())
                    .is_none_or(|i| !i.valid())
        }) {
            return Err(inconsistent(format!("{WHAT}: invalid ended login proof")));
        }
        Ok(Some(j))
    }

    pub fn save_journal(&self, j: &RotateJournal) -> Result<(), ProfileError> {
        let bytes = serde_json::to_vec_pretty(j).map_err(|e| inconsistent(e.to_string()))?;
        self.write("journal.json", &bytes)
    }

    pub fn delete_journal(&self) -> Result<(), ProfileError> {
        match std::fs::remove_file(&self.journal) {
            Ok(()) => fsync_dir(&self.dir).map_err(ProfileError::Io),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }
}
