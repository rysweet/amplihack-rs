//! Issue #3777: after a login move, Claude Code asks a session started as
//! one account whether it may go on as another. Until someone answers, the
//! session says that nothing was sent. Claude Code keeps the answer
//! "Continue, and don't ask again" in `approvedAccountMoves` of
//! `~/.claude.json`: one key per pair, `login:<account>:<org>` for the
//! account the session started as, `>`, and the same for the account now
//! signed in, with the value `true`.
//!
//! The owner gave standing approval for that answer on moves between plan
//! logins. The write is off unless [`OPT_IN_VAR`] is `1` in the rotator's
//! environment ([`opted_in`]): the key format is inferred from strings in
//! the Claude Code binary, no run has shown that a session reads the pair,
//! and a pair once written is never removed (below), so nothing is added to
//! a file the user owns until the user asks for it. With the variable set,
//! the rotator's own swap between plan logins writes the pair in
//! the same write that puts the incoming `oauthAccount` in place
//! (`swap_finish::finish`), and the rotate log records one line for it.
//! Nothing is typed into any pane. Whether a running session reads the
//! pair before it refuses to send has not been shown (see the reference's
//! "Account moves held for Claude Code"); the log line is what ties a
//! stalled session to a pair that was written.
//!
//! A session may have started on a login several moves ago. For each
//! approved pair that ends at the outgoing login and starts at a plan login
//! (one with an expected record that is not marked for overflow), the pair
//! from that start to the incoming login is approved too. A pair that
//! starts anywhere else, such as an overflow login a person approved by
//! hand, is kept and never extended. A value that is not an object is never
//! replaced. A hand switch, an overflow or API-key move and a recovery write
//! nothing here.
//!
//! Nothing here removes a pair. Every pair added runs between two plan
//! logins, so with `N` distinct plan logins at most `N × (N − 1)` keys are
//! ever added. They are not pruned because a pair written here cannot be
//! told apart from the same pair a person approved in Claude Code.

use super::super::identify::Account;
use super::super::identity_claims;
use super::super::observe::Snap;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;

/// The key in `~/.claude.json` where Claude Code keeps the choice.
pub const APPROVED_MOVES: &str = "approvedAccountMoves";

/// The variable that turns the write on. Only the value `1` turns it on;
/// unset, empty or any other value leaves `~/.claude.json` without a pair.
pub const OPT_IN_VAR: &str = "AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES";

/// Whether [`OPT_IN_VAR`] is `1` in this process's environment. Read at
/// each swap, so a rotator started without it writes nothing.
pub fn opted_in() -> bool {
    std::env::var_os(OPT_IN_VAR).is_some_and(|v| v == "1")
}

/// The choice to hold for one rotator move: the outgoing account and the
/// plan logins whose earlier approved pairs may be carried on.
#[derive(Clone, Copy)]
pub struct Hold<'a> {
    pub from: &'a Account,
    pub plan_starts: &'a [String],
}

/// The `login:<account>:<org>` half of a key, for an account that names one
/// user in one organization with no `:` or `>` in either id.
pub fn login_key(a: &Account) -> Option<String> {
    half(a.uuid()?, a.org()?)
}

fn half(account: &str, org: &str) -> Option<String> {
    let plain = |s: &str| !s.is_empty() && !s.contains([':', '>']);
    (plain(account) && plain(org)).then(|| format!("login:{account}:{org}"))
}

/// The keys of the plan logins in `s` for a move from `from` to `to`, or
/// `None` when the move is not between plan logins: the live login is an
/// API key, or either side is marked for overflow (which includes the
/// API-key profile). A plan login is a profile of `store` that is not
/// marked for overflow, ignored or an unmarked API-key profile, and whose
/// expected record names an account and an organization.
pub fn plan_starts(
    store: &ProfileStore,
    s: &Snap,
    from: &ProfileName,
    to: &ProfileName,
) -> Option<Vec<String>> {
    if !plan_move(s, from, to) {
        return None;
    }
    let marked = |n: &ProfileName| marked(s, n);
    let state = State::new(store.root()).ok();
    let names = store.list().unwrap_or_default();
    let keys = names
        .iter()
        .filter_map(|raw| ProfileName::parse(raw).ok())
        .filter(|n| !marked(n))
        .filter_map(|n| identity_claims::record(state.as_ref()?, &n).ok().flatten())
        .filter_map(|r| half(&r.account, r.org.as_deref()?))
        .collect();
    Some(keys)
}

/// Whether `n` is marked for overflow, ignored or an unmarked API-key
/// profile in `s`: not a plan login.
fn marked(s: &Snap, n: &ProfileName) -> bool {
    s.overflow.iter().any(|e| &e.name == n) || s.ignored.contains(n) || s.unmarked.contains(n)
}

/// Whether a move from `from` to `to`, seen in `s`, runs between plan
/// logins: the live login is not an API key and neither side is marked.
/// The one test for [`plan_starts`] and for the swap record's
/// `rotator_plan_move`, which the `move-resume` hook reads.
pub fn plan_move(s: &Snap, from: &ProfileName, to: &ProfileName) -> bool {
    !s.platform_live() && !marked(s, from) && !marked(s, to)
}

/// Whether `n` is a credit login in `s`: marked for overflow below the
/// API-key tier.
fn credit(s: &Snap, n: &ProfileName) -> bool {
    s.overflow
        .iter()
        .any(|e| &e.name == n && e.tier != crate::commands::profile::overflow::PLATFORM_TIER)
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

/// Adds to `v` (a parsed `.claude.json`) the approval for a move from
/// `hold.from` to `to`, and for every approved start in `hold.plan_starts`
/// that reached `hold.from`. Returns how many pairs were added. A value of
/// `v` or of the key that is not an object, an account without a usable
/// key, or a move onto the same login adds nothing.
pub fn approve(v: &mut serde_json::Value, hold: Hold<'_>, to: &Account) -> usize {
    let (Some(from), Some(to)) = (login_key(hold.from), login_key(to)) else {
        return 0;
    };
    if from == to {
        return 0;
    }
    let Some(root) = v.as_object_mut() else {
        return 0;
    };
    let moves = root
        .entry(APPROVED_MOVES)
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(moves) = moves.as_object_mut() else {
        return 0;
    };
    let ends_at_from = format!(">{from}");
    let mut starts: Vec<String> = moves
        .iter()
        .filter(|(_, approved)| approved.as_bool() == Some(true))
        .filter_map(|(k, _)| k.strip_suffix(&ends_at_from))
        .filter(|start| *start != to && hold.plan_starts.iter().any(|p| p == start))
        .map(str::to_string)
        .collect();
    starts.push(from);
    let mut added = 0;
    for start in starts {
        let key = format!("{start}>{to}");
        if moves.get(&key).and_then(serde_json::Value::as_bool) != Some(true) {
            moves.insert(key, serde_json::Value::Bool(true));
            added += 1;
        }
    }
    added
}

/// The rotate log line for `added` pairs written on a move from profile
/// `from` to profile `to`. It names only the profiles, as every log line
/// does, and says the pairs were written, not held: the file is not read
/// again, and Claude Code, which rewrites `~/.claude.json` from the copy a
/// running session loaded, can drop a pair after this write (issue #3777).
pub fn held_line(from: &str, to: &str, added: usize) -> String {
    format!(
        "wrote Claude Code's account-move approval: {from} -> {to} \
         ({added} new pair(s) in approvedAccountMoves; not re-read)"
    )
}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
