//! Issues #3777, #3884 and #3916: after a login move, Claude Code asks a
//! session started as one account whether it may go on as another. Until
//! someone answers, the session does nothing. Claude Code keeps the answer
//! "Continue, and don't ask again" in `approvedAccountMoves` of the
//! `.claude.json` in the session's config folder: one key per ordered pair,
//! `login:<account>:<org>` for the account the session started as, `>`, and
//! the same for the account now signed in, with the value `true`.
//!
//! The owner gave standing approval for that answer on every move among the
//! known accounts (issue #3916). An account is known when a profile in the
//! store has a usable record of it ([`known_keys`]), plan, credit, excluded
//! and other-organization profiles alike, or when a config folder's
//! `.claude.json` names it ([`config_keys`]). An account without both an
//! account uuid and an organization gives no key. The approvals are written unless
//! the setting (`settings::approve_moves`) is off:
//! - in the rotator's own move ([`hold`]), into `$HOME/.claude.json`, in the
//!   same write that puts the incoming `oauthAccount` in place
//!   (`swap_finish::finish`), when its `Settings::approve_account_moves` is
//!   on ([`approves`]);
//! - into every config folder ([`sync`]): `$HOME` and each profile's folder,
//!   after an accepted `profile login` ([`at_sign_in`]), a `profile add` and
//!   a hand `profile switch` ([`after_command`]), and after every rotator
//!   cycle that is not a dry run ([`after_cycle`]), the first one at start
//!   among them. A pair a running session drops when it rewrites its file
//!   comes back at the next cycle.
//!
//! Each folder's write has its own re-read, merge, daily backup
//! ([`claude_json_backup`]) and atomic replace (`account_moves_write.rs`).
//! The rotate log gets one line of two counts per folder written
//! ([`count_line`]), naming the folder as `$HOME` or by its profile name and
//! no account. A folder whose write adds no pair because something it needs
//! cannot be read, kept or written is one warning and one rotate log line
//! ([`Skip`]); the other folders are still written.
//!
//! Nothing here removes a key: one written here cannot be told apart from
//! the same key a person approved in Claude Code, and the pairs of a login
//! removed later stay. With `N` known accounts at most `N × (N − 1)` keys
//! are added to each folder.

use super::super::daemon;
use super::super::identify::Account;
use super::super::ledger::RotateState;
use super::super::observe::Snap;
use super::super::settings::approve_moves;
use super::super::swap_authorize::Mover;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use serde_json::Value;
use std::path::{Path, PathBuf};

// Declared here, not in rotate/mod.rs: that file is at the 400-line budget
// of `tests_source_scan::rotate_files_stay_within_the_line_budget`.
#[path = "claude_json_backup.rs"]
pub(in crate::commands::profile) mod claude_json_backup;
// Kept apart so this file has room under the same budget.
#[path = "account_moves_write.rs"]
mod write;
// Issue #3916: the write into every config folder, and its triggers.
#[path = "account_moves_sync.rs"]
mod sync;
// Issue #3916: the accounts the store and the config folders know.
#[path = "account_moves_known.rs"]
mod known;

pub use known::{config_keys, known_keys};
pub use sync::{after_command, after_cycle, at_sign_in};
#[cfg(test)]
pub use sync::{folders, sync};
#[cfg(test)]
pub(in crate::commands::profile) use write::BEFORE_REREAD;
pub use write::{HomeJson, back_up, before_reread, config_keys_in, merge, read_home, write_folder};

/// The key in `~/.claude.json` where Claude Code keeps the choice.
pub const APPROVED_MOVES: &str = "approvedAccountMoves";

/// The variable of the setting that turns the write off
/// (`settings::approve_moves`).
#[cfg(test)]
pub const SETTING_VAR: &str = approve_moves::FLAG.1;

/// Whether the setting's variable leaves the write on in this process.
/// Read at each accepted `profile login`; a rotator reads its `Settings`.
pub fn enabled() -> bool {
    approve_moves::from_env(&|k| std::env::var_os(k))
}

/// Whether the swap of `mover` may add pairs: a rotator move with its
/// `Settings::approve_account_moves` on. A hand move never does.
pub fn approves(mover: Mover) -> bool {
    matches!(
        mover,
        Mover::Rotator {
            approve_moves: true,
            ..
        }
    )
}

/// How many pairs one merge added and how many were already there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub present: usize,
}

/// The `login:<account>:<org>` half of a key, for an account uuid and an
/// organization that are not empty and hold no `:`, `>` or `@`: an e-mail
/// is never a key.
pub fn key_of(account: &str, org: &str) -> Option<String> {
    let plain = |s: &str| !s.is_empty() && !s.contains([':', '>', '@']);
    (plain(account) && plain(org)).then(|| format!("login:{account}:{org}"))
}

/// [`key_of`] for an account with a uuid and an organization.
pub fn login_key(a: &Account) -> Option<String> {
    key_of(a.uuid()?, a.org()?)
}

/// Whether `n` is marked for overflow, ignored or an unmarked API-key
/// profile in `s`: not a plan login.
fn marked(s: &Snap, n: &ProfileName) -> bool {
    s.overflow.iter().any(|e| &e.name == n) || s.ignored.contains(n) || s.unmarked.contains(n)
}

/// Whether a move from `from` to `to`, seen in `s`, runs between plan
/// logins: the live login is not an API key and neither side is marked.
/// The one test for the swap record's `rotator_plan_move`, which the
/// `move-resume` hook reads.
pub fn plan_move(s: &Snap, from: &ProfileName, to: &ProfileName) -> bool {
    !s.platform_live() && !marked(s, from) && !marked(s, to)
}

/// The pairs among some keys that a file lacks, and how many it has.
struct Missing {
    pairs: Vec<String>,
    present: usize,
}

/// `None` when `v` or its [`APPROVED_MOVES`] value is not an object.
fn missing(v: &Value, keys: &[String]) -> Option<Missing> {
    let moves = match v.as_object()?.get(APPROVED_MOVES) {
        None => None,
        Some(m) => Some(m.as_object()?),
    };
    let mut keys = keys.to_vec();
    keys.sort();
    keys.dedup();
    let mut out = Missing {
        pairs: Vec::new(),
        present: 0,
    };
    for from in &keys {
        for to in keys.iter().filter(|to| *to != from) {
            let pair = format!("{from}>{to}");
            if moves.is_some_and(|m| m.contains_key(&pair)) {
                out.present += 1;
            } else {
                out.pairs.push(pair);
            }
        }
    }
    Some(out)
}

/// Inserts `m.pairs` as `true`. The object is made only for a pair.
fn insert(v: &mut Value, m: Missing) -> Option<Counts> {
    let present = m.present;
    if m.pairs.is_empty() {
        return Some(Counts { added: 0, present });
    }
    let moves = v
        .as_object_mut()?
        .entry(APPROVED_MOVES)
        .or_insert_with(|| Value::Object(serde_json::Map::new()))
        .as_object_mut()?;
    let added = m.pairs.len();
    for pair in m.pairs {
        moves.insert(pair, Value::Bool(true));
    }
    Some(Counts { added, present })
}

/// Adds to `v` (a parsed `.claude.json`) every ordered pair among `keys`
/// that it lacks, as `true`. A key already there keeps its value, whatever
/// it is, and counts as present; nothing is removed and no other key is
/// touched. `None`, with `v` unchanged, when `v` or its
/// [`APPROVED_MOVES`] value is not an object.
pub fn add_pairs(v: &mut Value, keys: &[String]) -> Option<Counts> {
    let m = missing(v, keys)?;
    insert(v, m)
}

/// Issue #3916: one Claude config folder the approvals are written into.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Folder {
    /// `$HOME`, whose file is `$HOME/.claude.json`.
    Home(PathBuf),
    /// A profile's own config folder, whose file is `<dir>/.claude.json`.
    Profile(ProfileName, PathBuf),
}

impl Folder {
    pub fn dir(&self) -> &Path {
        match self {
            Self::Home(d) | Self::Profile(_, d) => d,
        }
    }

    /// The profile whose folder this is; `None` for `$HOME`.
    pub fn profile(&self) -> Option<&ProfileName> {
        match self {
            Self::Home(_) => None,
            Self::Profile(n, _) => Some(n),
        }
    }
}

/// The start of a line about the folder of `profile`, or of `$HOME`.
fn head(profile: Option<&ProfileName>) -> String {
    match profile {
        None => format!("{APPROVED_MOVES}:"),
        Some(n) => format!("{APPROVED_MOVES} in profile {n}:"),
    }
}

/// The rotate log line for one write into `$HOME/.claude.json`: the two
/// counts and nothing else.
pub fn count_line(c: Counts) -> String {
    count_line_in(None, c)
}

/// [`count_line`] for the folder of `profile`, named by the profile.
pub fn count_line_in(profile: Option<&ProfileName>, c: Counts) -> String {
    format!(
        "{} {} pair(s) added, {} already present",
        head(profile),
        c.added,
        c.present
    )
}

/// Why a write that would add pairs adds none. A key once written is
/// never removed, so what cannot be read writes nothing, and says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// The profile root cannot be listed, or its state opened.
    Root,
    /// The state lock is held by another process; the next cycle tries
    /// again.
    Busy,
    /// `.claude.json` is not a readable regular file holding an object.
    Home,
    /// `.claude.json` is not owned by the current user, or others may
    /// write it.
    Unsafe,
    /// Its [`APPROVED_MOVES`] value is not an object.
    Moves,
    /// The day's backup of `.claude.json` could not be kept.
    Backup,
    /// `.claude.json` could not be replaced.
    Write,
}

/// The rotate log line for a write into `$HOME/.claude.json` skipped for
/// `s`: what could not be read, and no name or id.
pub fn skip_line(s: Skip) -> String {
    skip_line_in(None, s)
}

/// [`skip_line`] for the folder of `profile`, named by the profile.
pub fn skip_line_in(profile: Option<&ProfileName>, s: Skip) -> String {
    let file = if profile.is_some() {
        "its .claude.json"
    } else {
        "~/.claude.json"
    };
    let why = match s {
        Skip::Root => "the profile root cannot be read".to_string(),
        Skip::Busy => "the state lock is busy; the next cycle tries again".to_string(),
        Skip::Home => format!("{file} is not a readable JSON object"),
        Skip::Unsafe => format!("{file} is not the user's own private file"),
        Skip::Moves => format!("its value in {file} is not a JSON object"),
        Skip::Backup => format!("{file} could not be backed up"),
        Skip::Write => format!("{file} could not be written"),
    };
    format!("{} no pair added, {why}", head(profile))
}

/// One warning and one rotate log line for a write skipped for `s`.
pub fn skipped(rs: &RotateState, s: Skip) {
    skipped_in(rs, None, s);
}

/// [`skipped`] for the folder of `profile`.
pub fn skipped_in(rs: &RotateState, profile: Option<&ProfileName>, s: Skip) {
    let line = skip_line_in(profile, s);
    eprintln!("warning: {line}");
    daemon::log_line(rs, &line);
}

/// The pairs one rotator move writes into `$HOME/.claude.json`.
pub struct Hold {
    keys: Vec<String>,
}

impl Hold {
    pub fn keys(&self) -> &[String] {
        &self.keys
    }
}

/// One rotator move, as `swap_with` sees it once the logins moved. The
/// swap gives one only for an incoming profile that its kind, read before
/// the move, did not find to be an API-key profile.
pub struct Move<'a> {
    pub outgoing: Option<&'a Account>,
    pub incoming: Option<&'a Account>,
    /// The outgoing login was an API key.
    pub key_out: bool,
}

/// Issue #3916: the pairs for the rotator's own move `m`, seen in `s` (the
/// cycle's snapshot): the [`known_keys`], the incoming login's own, and the
/// outgoing login's when it was no API key, whatever their kind or
/// organization. An account without a uuid or an organization gives no key.
/// `None` when fewer than two keys make no pair, or the root cannot be read,
/// with one warning and one line in the rotate log of `rs`. The caller asks
/// only when [`approves`] the move.
pub fn hold(rs: &RotateState, store: &ProfileStore, s: &Snap, m: Move<'_>) -> Option<Hold> {
    let mut keys = known_keys(store).map_err(|e| skipped(rs, e)).ok()?;
    keys.extend(m.incoming.and_then(login_key));
    if !m.key_out && !s.platform_live() {
        keys.extend(m.outgoing.and_then(login_key));
    }
    keys.sort();
    keys.dedup();
    (keys.len() > 1).then_some(Hold { keys })
}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3884_moves.rs"]
mod tests_issue_3884_moves;
#[cfg(test)]
#[path = "tests_issue_3916_fixture.rs"]
mod tests_issue_3916_fixture;
#[cfg(test)]
#[path = "tests_issue_3916_folders.rs"]
mod tests_issue_3916_folders;
#[cfg(test)]
#[path = "tests_issue_3916_triggers.rs"]
mod tests_issue_3916_triggers;
