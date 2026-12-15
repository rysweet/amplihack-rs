//! Issues #3777 and #3884: after a login move, Claude Code asks a session
//! started as one account whether it may go on as another. Until someone
//! answers, the session does nothing. Claude Code keeps the answer
//! "Continue, and don't ask again" in `approvedAccountMoves` of
//! `~/.claude.json`: one key per ordered pair, `login:<account>:<org>` for
//! the account the session started as, `>`, and the same for the account
//! now signed in, with the value `true`.
//!
//! The owner gave standing approval for that answer on moves among the
//! plan logins of one organization. It is written unless the setting
//! (`settings::approve_moves`) is off, on two paths:
//! - the rotator's own move onto a plan login ([`hold`]), in the same write
//!   that puts the incoming `oauthAccount` in place (`swap_finish::finish`),
//!   when the rotator's `Settings::approve_account_moves` is on ([`approves`]);
//! - an accepted `profile login` of a plan profile ([`at_sign_in`]), under
//!   the state lock that command holds, when the setting's variable leaves
//!   it on in that process ([`enabled`]).
//!
//! Each writes both directions of every pair among the plan logins
//! recorded in the target's organization ([`Plans`]). A login in another
//! organization, a credit or API-key login and a record without both an
//! account uuid and an organization get no key. A hand switch and a
//! recovery write nothing here. A rotator move that adopts the live login
//! writes as any other: once the adopted login is a plan profile of the
//! incoming organization, it gets its pairs like any other plan profile.
//! The write itself, with its re-read, merge, daily backup
//! ([`claude_json_backup`]) and atomic replace, is in
//! `account_moves_write.rs`. The rotate log gets one line of two counts
//! per write ([`count_line`]), with no name or id. A write that adds no
//! pair because something it needs cannot be read, kept or written is one
//! warning and one rotate log line ([`Skip`]).
//!
//! Nothing here removes a key: one written here cannot be told apart from
//! the same key a person approved in Claude Code, and the pairs of a login
//! removed later stay. With `N` plan logins in one organization at most
//! `N × (N − 1)` keys are added for it.

use super::super::daemon;
use super::super::identify::Account;
use super::super::ledger::RotateState;
use super::super::observe::Snap;
use super::super::settings::approve_moves;
use super::super::swap_authorize::Mover;
use crate::commands::profile::auto_switch::config::{self, FileState};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::{expected, kind, overflow};
use serde_json::Value;
use std::path::Path;

// Declared here, not in rotate/mod.rs: that file is at the 400-line budget
// of `tests_source_scan::rotate_files_stay_within_the_line_budget`.
#[path = "claude_json_backup.rs"]
pub(in crate::commands::profile) mod claude_json_backup;
// Kept apart so this file has room under the same budget.
#[path = "account_moves_write.rs"]
mod write;

#[cfg(test)]
pub(in crate::commands::profile) use write::BEFORE_REREAD;
pub use write::{HomeJson, at_sign_in, back_up, before_reread, merge, read_home};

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

/// Whether `n` is a credit login in `s`: marked for overflow below the
/// API-key tier.
fn credit(s: &Snap, n: &ProfileName) -> bool {
    s.overflow
        .iter()
        .any(|e| &e.name == n && e.tier != overflow::PLATFORM_TIER)
}

/// Issue #3851: whether a move from `from` to `to`, seen in `s`, runs to or
/// from a credit login with no API-key login on either side: the live login
/// is not an API key, one side or both is a credit login, and each side is
/// either a credit login or a plan login. The swap record's
/// `rotator_credit_move`, which the `move-resume` hook reads beside
/// `rotator_plan_move`. Never `true` together with [`plan_move`].
pub fn credit_move(s: &Snap, from: &ProfileName, to: &ProfileName) -> bool {
    let side = |n: &ProfileName| credit(s, n) || !marked(s, n);
    !s.platform_live() && (credit(s, from) || credit(s, to)) && side(from) && side(to)
}

/// The plan profiles of a store, read fresh: valid names that are no
/// overflow entry of any tier (the API-key tier included) and no API-key
/// profile, with the state that holds their records. A profile in the
/// auto-switch `exclude` list is a plan profile here.
pub struct Plans {
    names: Vec<ProfileName>,
    /// Every profile `.auto-switch` marks for overflow, whatever its kind.
    marked: Vec<ProfileName>,
    state: State,
}

impl Plans {
    /// [`Skip::Marks`] when `.auto-switch` or its kinds cannot be trusted,
    /// and [`Skip::Root`] when the root cannot be listed or its state
    /// opened: a key once written is never removed, so a mark that cannot
    /// be read writes nothing. The caller reports it ([`skipped`]).
    pub fn load(store: &ProfileStore, home: &Path) -> Result<Self, Skip> {
        let marks = match config::read(store.root()) {
            FileState::Valid(c) => c.overflow_order(),
            FileState::Missing => Vec::new(),
            FileState::Corrupt => return Err(Skip::Marks),
        };
        let marked = marks.iter().map(|e| e.name.clone()).collect();
        let kinds = kind::Ctx::load(store, Some(home));
        if kinds.corrupt() {
            return Err(Skip::Marks);
        }
        let all = kinds.try_resolve_all(store).ok_or(Skip::Root)?;
        let keys = kind::platforms_of(&all);
        let (tiers, _) = overflow::tiers_of(marks, &keys);
        let names = all
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| !keys.contains(n) && !tiers.iter().any(|e| &e.name == n))
            .collect();
        let state = State::new(store.root()).map_err(|_| Skip::Root)?;
        Ok(Self {
            names,
            marked,
            state,
        })
    }

    pub fn contains(&self, n: &ProfileName) -> bool {
        self.names.contains(n)
    }

    /// Whether `.auto-switch` marks `n` for overflow. Unlike [`Self::contains`],
    /// this reads no kind: the incoming profile's kind is the one the swap
    /// read before the move, while its login file was still in its folder.
    fn is_marked(&self, n: &ProfileName) -> bool {
        self.marked.contains(n)
    }

    /// The sorted keys of the plan logins whose usable record names an
    /// account uuid in `org`.
    pub fn keys_in(&self, org: &str) -> Vec<String> {
        let mut keys: Vec<String> = self
            .names
            .iter()
            .filter_map(|n| expected::lookup(&self.state, n).ok().flatten())
            .filter(|r| r.org.as_deref() == Some(org))
            .filter_map(|r| key_of(&r.account, org))
            .collect();
        keys.sort();
        keys.dedup();
        keys
    }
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

/// The rotate log line for one write: the two counts and nothing else.
pub fn count_line(c: Counts) -> String {
    format!(
        "{APPROVED_MOVES}: {} pair(s) added, {} already present",
        c.added, c.present
    )
}

/// Why a write that would add pairs adds none. A key once written is
/// never removed, so what cannot be read writes nothing, and says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// `.auto-switch`, which holds the overflow marks and the kinds, cannot
    /// be trusted.
    Marks,
    /// The profile root cannot be listed, or its state opened.
    Root,
    /// `~/.claude.json` is not a readable regular file holding an object.
    Home,
    /// Its [`APPROVED_MOVES`] value is not an object.
    Moves,
    /// The day's backup of `~/.claude.json` could not be kept.
    Backup,
    /// `~/.claude.json` could not be replaced at `profile login`.
    Write,
}

/// The rotate log line for a write skipped for `s`: what could not be
/// read, and no name or id.
pub fn skip_line(s: Skip) -> String {
    let why = match s {
        Skip::Marks => ".auto-switch cannot be read",
        Skip::Root => "the profile root cannot be read",
        Skip::Home => "~/.claude.json is not a readable JSON object",
        Skip::Moves => "its value in ~/.claude.json is not a JSON object",
        Skip::Backup => "~/.claude.json could not be backed up",
        Skip::Write => "~/.claude.json could not be written",
    };
    format!("{APPROVED_MOVES}: no pair added, {why}")
}

/// One warning and one rotate log line for a write skipped for `s`.
pub fn skipped(rs: &RotateState, s: Skip) {
    let line = skip_line(s);
    eprintln!("warning: {line}");
    daemon::log_line(rs, &line);
}

/// The pairs one rotator move writes: the keys of the plan logins in the
/// incoming login's organization.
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
    pub from: &'a ProfileName,
    pub to: &'a ProfileName,
    pub outgoing: Option<&'a Account>,
    pub incoming: Option<&'a Account>,
    /// The outgoing login was an API key.
    pub key_out: bool,
}

/// The pairs for the rotator's own move `m` onto a login that is not an
/// API key, seen in `s` (the cycle's snapshot): the keys of the plan logins
/// recorded in the incoming organization, the incoming login's own, and
/// the outgoing login's when it is a plan login of that organization and
/// was not an API key. An adopted outgoing login counts as any other: its
/// new profile holds it by now. `None` when the incoming profile is marked
/// for overflow, in `s` or in `.auto-switch` read now, or its account has
/// no uuid or organization that can be keyed. `None` too when
/// [`Plans::load`] refuses, with one warning and one line in the rotate log
/// of `rs`. The caller asks only when [`approves`] the move.
pub fn hold(
    rs: &RotateState,
    store: &ProfileStore,
    home: &Path,
    s: &Snap,
    m: Move<'_>,
) -> Option<Hold> {
    if marked(s, m.to) {
        return None;
    }
    let incoming = m.incoming?;
    let (to_key, org) = (login_key(incoming)?, incoming.org()?);
    let plans = Plans::load(store, home).map_err(|e| skipped(rs, e)).ok()?;
    if plans.is_marked(m.to) {
        return None;
    }
    let mut keys = plans.keys_in(org);
    keys.push(to_key);
    let plan_out = plans.contains(m.from) && !marked(s, m.from);
    let outgoing = m.outgoing.filter(|a| a.org() == Some(org));
    if plan_out && !m.key_out && !s.platform_live() {
        keys.extend(outgoing.and_then(login_key));
    }
    keys.sort();
    keys.dedup();
    Some(Hold { keys })
}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3884_moves.rs"]
mod tests_issue_3884_moves;
