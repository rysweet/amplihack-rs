//! Issue #3777: after a login move, Claude Code asks a session started as
//! one account whether it may go on as another. Until someone answers, the
//! session says that nothing was sent. Claude Code keeps the answer
//! "Continue, and don't ask again" in `approvedAccountMoves` of
//! `~/.claude.json`: one key per pair, `login:<account>:<org>` for the
//! account the session started as, `>`, and the same for the account now
//! signed in, with the value `true`.
//!
//! The owner gave standing approval for that answer on moves between plan
//! logins. So the rotator's own swap between plan logins writes the pair in
//! the same write that puts the incoming `oauthAccount` in place
//! (`swap_finish::finish`). Nothing is typed into any pane.
//!
//! A session may have started on a login several moves ago. For each
//! approved pair that ends at the outgoing login, the pair from the same
//! start to the incoming login is approved too, so a session that the
//! rotator has moved more than once goes on as well. Keys that are not
//! well formed are left as they are and never extended. A value that is not
//! an object is never replaced. A hand switch, an overflow or API-key move
//! and a recovery write nothing here.

use super::super::identify::Account;

/// The key in `~/.claude.json` where Claude Code keeps the choice.
pub const APPROVED_MOVES: &str = "approvedAccountMoves";

/// The `login:<account>:<org>` half of a key, for an account that names one
/// user in one organization with no `:` or `>` in either id.
pub fn login_key(a: &Account) -> Option<String> {
    let (uuid, org) = (a.uuid()?, a.org()?);
    let plain = |s: &str| !s.contains([':', '>']);
    (plain(uuid) && plain(org)).then(|| format!("login:{uuid}:{org}"))
}

/// Adds to `v` (a parsed `.claude.json`) the approval for a move from `from`
/// to `to`, and for every approved start that reached `from`. Returns
/// whether `v` changed. A value of `v` or of the key that is not an object,
/// an account without a usable key, or a move onto the same login changes
/// nothing.
pub fn approve(v: &mut serde_json::Value, from: &Account, to: &Account) -> bool {
    let (Some(from), Some(to)) = (login_key(from), login_key(to)) else {
        return false;
    };
    if from == to {
        return false;
    }
    let Some(root) = v.as_object_mut() else {
        return false;
    };
    let moves = root
        .entry(APPROVED_MOVES)
        .or_insert_with(|| serde_json::Value::Object(serde_json::Map::new()));
    let Some(moves) = moves.as_object_mut() else {
        return false;
    };
    let ends_at_from = format!(">{from}");
    let mut starts: Vec<String> = moves
        .iter()
        .filter(|(_, approved)| approved.as_bool() == Some(true))
        .filter_map(|(k, _)| k.strip_suffix(&ends_at_from))
        .filter(|start| well_formed(start) && *start != to)
        .map(str::to_string)
        .collect();
    starts.push(from);
    let mut changed = false;
    for start in starts {
        let key = format!("{start}>{to}");
        if moves.get(&key).and_then(serde_json::Value::as_bool) != Some(true) {
            moves.insert(key, serde_json::Value::Bool(true));
            changed = true;
        }
    }
    changed
}

/// Whether `s` is one `login:<account>:<org>` half, as [`login_key`] makes.
fn well_formed(s: &str) -> bool {
    let mut parts = s.split(':');
    matches!(
        (parts.next(), parts.next(), parts.next(), parts.next()),
        (Some("login"), Some(a), Some(o), None) if !a.is_empty() && !o.is_empty() && !a.contains('>') && !o.contains('>')
    )
}

#[cfg(test)]
#[path = "tests_issue_3777_moves.rs"]
mod tests;
