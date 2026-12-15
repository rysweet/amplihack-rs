//! Issues #3777 and #3884: after a login move, Claude Code asks a session
//! started as one account whether it may go on as another. Until someone
//! answers, the session does nothing. Claude Code keeps the answer
//! "Continue, and don't ask again" in `approvedAccountMoves` of
//! `~/.claude.json`: one key per ordered pair, `login:<account>:<org>` for
//! the account the session started as, `>`, and the same for the account
//! now signed in, with the value `true`.
//!
//! The owner gave standing approval for that answer on moves among the
//! plan logins of one organization. It is written unless [`SETTING_VAR`]
//! is `0` ([`enabled`]), on two paths:
//! - the rotator's own move onto a plan login ([`hold`]), in the same write
//!   that puts the incoming `oauthAccount` in place (`swap_finish::finish`);
//! - an accepted `profile login` of a plan profile ([`at_sign_in`]), under
//!   the state lock that command holds.
//!
//! Each writes both directions of every pair among the plan logins
//! recorded in the target's organization ([`Plans`]). A login in another
//! organization, a credit or API-key login and a record without both an
//! account uuid and an organization get no key. A hand switch, a recovery
//! and an adoption write nothing here. Each write reads the file again
//! after the pairs are known, merges into that content, adds only missing
//! keys and replaces the file atomically. Before a write that adds a pair
//! to an existing file, the bytes read are kept as that day's backup
//! ([`claude_json_backup`]). The rotate log gets one line of two counts per
//! write ([`count_line`]), with no name or id.
//!
//! Nothing here removes a key: one written here cannot be told apart from
//! the same key a person approved in Claude Code. With `N` plan logins in
//! one organization at most `N × (N − 1)` keys are added for it.

use super::super::daemon;
use super::super::identify::Account;
use super::super::ledger::RotateState;
use super::super::observe::Snap;
use crate::commands::profile::auto_switch::config::{self, FileState};
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, MAX_CLAUDE_JSON, State, now, read_bounded_nofollow, write_atomic_keep_mode,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use crate::commands::profile::{expected, kind, overflow};
use serde_json::Value;
use std::path::Path;

// Declared here, not in rotate/mod.rs: that file is at the 400-line budget
// of `tests_source_scan::rotate_files_stay_within_the_line_budget`.
#[path = "claude_json_backup.rs"]
pub(in crate::commands::profile) mod claude_json_backup;

/// The key in `~/.claude.json` where Claude Code keeps the choice.
pub const APPROVED_MOVES: &str = "approvedAccountMoves";

/// The setting that turns the write off. Only the value `0` turns it off;
/// unset, empty or any other value leaves it on.
pub const SETTING_VAR: &str = "AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES";

/// Whether [`SETTING_VAR`] leaves the write on in this process. Read at
/// each rotator swap and each accepted `profile login`.
pub fn enabled() -> bool {
    std::env::var_os(SETTING_VAR).is_none_or(|v| v != "0")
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

/// The plan profiles of a store, read fresh: valid names that are no
/// overflow entry of any tier (the API-key tier included) and no API-key
/// profile, with the state that holds their records.
pub struct Plans {
    names: Vec<ProfileName>,
    state: State,
}

impl Plans {
    /// `None` when `.auto-switch` or its kinds cannot be trusted, or the
    /// root cannot be listed: a key once written is never removed, so a
    /// mark that cannot be read writes nothing.
    pub fn load(store: &ProfileStore, home: &Path) -> Option<Self> {
        let marks = match config::read(store.root()) {
            FileState::Valid(c) => c.overflow_order(),
            FileState::Missing => Vec::new(),
            FileState::Corrupt => return None,
        };
        let kinds = kind::Ctx::load(store, Some(home));
        if kinds.corrupt() {
            return None;
        }
        let all = kinds.try_resolve_all(store)?;
        let keys = kind::platforms_of(&all);
        let (tiers, _) = overflow::tiers_of(marks, &keys);
        let names = all
            .into_iter()
            .map(|(n, _)| n)
            .filter(|n| !keys.contains(n) && !tiers.iter().any(|e| &e.name == n))
            .collect();
        let state = State::new(store.root()).ok()?;
        Some(Self { names, state })
    }

    pub fn contains(&self, n: &ProfileName) -> bool {
        self.names.contains(n)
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

    /// The organization of the record of plan login `n`, when the record
    /// can be keyed.
    fn org_of(&self, n: &ProfileName) -> Option<String> {
        if !self.contains(n) {
            return None;
        }
        let r = expected::lookup(&self.state, n).ok().flatten()?;
        let org = r.org?;
        key_of(&r.account, &org).map(|_| org)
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

/// One rotator move, as `swap_with` sees it once the logins moved.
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
/// was not an API key. `None` when the setting is off, the incoming
/// profile is marked or no plan login, or its account has no uuid or
/// organization that can be keyed.
pub fn hold(store: &ProfileStore, home: &Path, s: &Snap, m: Move<'_>) -> Option<Hold> {
    if !enabled() || marked(s, m.to) {
        return None;
    }
    let incoming = m.incoming?;
    let (to_key, org) = (login_key(incoming)?, incoming.org()?);
    let plans = Plans::load(store, home)?;
    if !plans.contains(m.to) {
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

/// `~/.claude.json` as read for one write.
pub enum HomeJson {
    Missing,
    /// Not a regular file of at most `MAX_CLAUDE_JSON` bytes holding a
    /// JSON object, or not readable.
    Unreadable,
    /// The bytes read and the object parsed from them.
    Found(Vec<u8>, Value),
}

/// Reads `home`'s `.claude.json` for one write: bounded, never through a
/// symlink.
pub fn read_home(home: &Path) -> HomeJson {
    match read_bounded_nofollow(&home.join(CLAUDE_JSON), MAX_CLAUDE_JSON) {
        Ok(None) => HomeJson::Missing,
        Ok(Some((raw, _))) => match serde_json::from_slice::<Value>(&raw) {
            Ok(v) if v.is_object() => HomeJson::Found(raw, v),
            _ => HomeJson::Unreadable,
        },
        Err(_) => HomeJson::Unreadable,
    }
}

/// Merges the pairs among `keys` into `v`, read from `raw` (`None` for a
/// file that did not exist). When a pair is missing from an existing file,
/// `raw` is first kept as the backup for the UTC day of `at`. `None`, with
/// `v` unchanged, when `v` cannot take the pairs or the backup failed (one
/// warning, naming no account).
pub fn merge(
    rs: &RotateState,
    v: &mut Value,
    raw: Option<&[u8]>,
    keys: &[String],
    at: i64,
) -> Option<Counts> {
    let lacking = !missing(v, keys)?.pairs.is_empty();
    if let Some(raw) = raw.filter(|_| lacking)
        && let Err(e) = claude_json_backup::keep(rs, raw, at)
    {
        eprintln!(
            "warning: ~/.claude.json was not backed up ({e}); no account-move approval was added"
        );
        return None;
    }
    add_pairs(v, keys)
}

/// Issue #3884: after an accepted `profile login` of `name`, while that
/// command holds the state lock, adds to `home`'s `.claude.json` the pairs
/// among the plan logins recorded in the organization of `name`'s new
/// record. Nothing is written when the setting is off, `name` is no plan
/// login or its record cannot be keyed, the file is missing, unreadable or
/// not an object, or no pair is missing. A write that fails is one warning:
/// the login stands.
pub fn at_sign_in(store: &ProfileStore, home: &Path, name: &ProfileName) {
    if !enabled() {
        return;
    }
    let Some(plans) = Plans::load(store, home) else {
        return;
    };
    let Some(org) = plans.org_of(name) else {
        return;
    };
    let keys = plans.keys_in(&org);
    before_reread(home);
    let HomeJson::Found(raw, mut v) = read_home(home) else {
        return;
    };
    let rs = RotateState::new(store.root());
    let Some(counts) = merge(&rs, &mut v, Some(&raw), &keys, now()) else {
        return;
    };
    if counts.added == 0 {
        return;
    }
    let written = serde_json::to_vec_pretty(&v)
        .map_err(std::io::Error::other)
        .and_then(|bytes| write_atomic_keep_mode(home, CLAUDE_JSON, &bytes));
    match written {
        Ok(()) => daemon::log_line(&rs, &count_line(counts)),
        Err(e) => eprintln!(
            "warning: Claude Code's account-move approvals were not added to ~/.claude.json: {e}"
        ),
    }
}

#[cfg(test)]
thread_local! {
    /// Run on both paths once the pairs are known, just before
    /// `~/.claude.json` is read again for the write, with `$HOME`. Unset
    /// outside the test that sets it.
    pub(in crate::commands::profile) static BEFORE_REREAD:
        std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// Runs [`BEFORE_REREAD`] when a test set it; nothing otherwise.
pub fn before_reread(home: &Path) {
    #[cfg(test)]
    if let Some(f) = BEFORE_REREAD.with(std::cell::Cell::get) {
        f(home);
    }
    #[cfg(not(test))]
    let _ = home;
}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3884_moves.rs"]
mod tests_issue_3884_moves;
