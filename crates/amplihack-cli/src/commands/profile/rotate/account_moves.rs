//! Issues #3777 and #3884: account moves approved for Claude Code.
//! Stub for the tests of issue #3884; the behaviour follows.
// The stubs do nothing until the next commit.
#![allow(dead_code)]

use super::super::identify::Account;
use super::super::observe::Snap;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

#[path = "claude_json_backup.rs"]
pub(in crate::commands::profile) mod claude_json_backup;

/// The key in `~/.claude.json` where Claude Code keeps the choice.
pub const APPROVED_MOVES: &str = "approvedAccountMoves";

/// The setting that turns the write off when it is `0`.
pub const SETTING_VAR: &str = "AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES";

/// Whether the write is on.
pub fn enabled() -> bool {
    false
}

/// How many pairs one merge added and found already there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub added: usize,
    pub present: usize,
}

/// The `login:<account>:<org>` half of a key.
pub fn key_of(_account: &str, _org: &str) -> Option<String> {
    None
}

/// [`key_of`] for an account.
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

/// Adds the pairs among `keys` that `v` lacks.
pub fn add_pairs(_v: &mut serde_json::Value, _keys: &[String]) -> Option<Counts> {
    None
}

/// The rotate log line for one write.
pub fn count_line(_c: Counts) -> String {
    String::new()
}

/// The pairs one rotator move writes.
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
    pub key_out: bool,
}

/// The pairs for the rotator's own move `m`, seen in `s`.
pub fn hold(_store: &ProfileStore, _home: &Path, _s: &Snap, _m: Move<'_>) -> Option<Hold> {
    None
}

/// `~/.claude.json` as read for one write.
pub enum HomeJson {
    Missing,
    Unreadable,
    Found(Vec<u8>, serde_json::Value),
}

/// Reads `home`'s `.claude.json` for one write.
pub fn read_home(_home: &Path) -> HomeJson {
    HomeJson::Unreadable
}

/// Merges the pairs among `keys` into `v`.
pub fn merge(
    _rs: &super::super::ledger::RotateState,
    _v: &mut serde_json::Value,
    _raw: Option<&[u8]>,
    _keys: &[String],
    _at: i64,
) -> Option<Counts> {
    None
}

/// After an accepted `profile login` of `name`.
pub fn at_sign_in(_store: &ProfileStore, _home: &Path, _name: &ProfileName) {}

#[cfg(test)]
thread_local! {
    /// Run before `~/.claude.json` is read again for a write.
    pub(in crate::commands::profile) static BEFORE_REREAD:
        std::cell::Cell<Option<fn(&Path)>> = const { std::cell::Cell::new(None) };
}

/// Runs [`BEFORE_REREAD`] when a test set it.
pub fn before_reread(_home: &Path) {}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3884_moves.rs"]
mod tests_issue_3884_moves;
