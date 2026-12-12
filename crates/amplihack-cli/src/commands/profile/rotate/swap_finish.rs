//! Completion writes display and ledger identity from the incoming evidence.
use super::identify::{Account, LoginKind, login_kind};
use super::ledger::{LIVE_KIND_PLATFORM, Phase, RotateJournal, RotateState};
use super::swap::{HOME_JSON_UNREADABLE, step};
use super::swap_authorize::refused;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, CREDS, exists, read_claude_json, write_atomic_keep_mode,
};
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[path = "account_moves.rs"]
pub(super) mod account_moves;

/// Write `s3` and `s4`; the caller releases its locks before deleting the journal.
///
/// `live_login_at` is recorded as the ledger's field of that name (issue
/// #2218): the install time of the login now in `~/.claude`, which the
/// swap reads with [`installed_at`] right after its exchange. Recovery
/// passes `None`, which clears any earlier value: it runs after the
/// exchange, so a refresh or `claude login` may already have written the
/// login, and a time read then would hide that write.
///
/// Issue #3777: `hold` is given only for the rotator's own move between
/// plan logins. The same write of `~/.claude.json` then holds Claude Code's
/// "don't ask again" choice for the move (`account_moves::approve`), and
/// the rotate log records one line naming the two profiles. Every other
/// caller passes `None`.
pub(super) fn finish(
    rs: &RotateState,
    home: &Path,
    j: &RotateJournal,
    incoming: &super::login_identity::Bound,
    live_login_at: Option<i64>,
    hold: Option<account_moves::Hold<'_>>,
) -> Result<(), ProfileError> {
    let mut j = j.clone();
    if !incoming.current() {
        return Err(ProfileError::RotateInconsistent(
            super::login_identity::UNAVAILABLE.into(),
        ));
    }
    let block = incoming.account().map(Account::block);
    let approve = hold.zip(incoming.account());
    let added = patch_home_account(home, block.as_ref(), approve)?;
    if added > 0 {
        let line = account_moves::held_line(&j.from, &j.to, added);
        super::daemon::log_line(rs, &line);
    }
    step(rs, &mut j, Phase::S3)?;
    let mut l = rs.load_ledger()?.unwrap_or_default();
    l.live = Some(j.to.clone());
    l.previous = Some(j.from.clone());
    l.account = incoming.account().map(|a| a.key().to_string());
    l.login_identity = incoming.account().map(super::login_identity::Identity::new);
    l.live_credentials = super::swap_provenance::completed(&j, incoming);
    if let Some(file) = &j.ended_login {
        l.needs_sign_in.insert(j.from.clone(), file.clone());
    }
    // The incoming file passed identity authorization and superseded any
    // old marker before movement. Its old profile marker is now obsolete.
    l.needs_sign_in.remove(&j.to);
    // Issue #1700: the incoming login is now in `~/.claude`; one without
    // OAuth is only ever an API-key profile's (`swap` checks that).
    l.live_kind = (login_kind(&home.join(".claude").join(CREDS)) != LoginKind::OAuth)
        .then(|| LIVE_KIND_PLATFORM.to_string());
    l.since = Some(j.started_at);
    l.swapped_at = Some(j.started_at);
    l.live_login_at = live_login_at;
    super::alert::clear_alert(&mut l);
    rs.save_ledger(&l)?;
    step(rs, &mut j, Phase::S4)?;
    Ok(())
}

/// Issue #2218: the change time of the login in `~/.claude`, read by
/// `lstat`. The swap reads it right after the exchange that moved the
/// login in, while it still holds Claude's refresh locks. `swapped_at` is
/// the swap's start time, so it is earlier than this whenever the swap
/// crossed a second boundary; only this value says whether a later write
/// (a token refresh or a `claude login`) has touched the file since.
/// `None` when the file cannot be stat'd, which leaves the proof on
/// `swapped_at`.
///
/// The change time is in whole seconds. A write in the same second as the
/// exchange has a change time no later than this value, and so does a write
/// made between the exchange and this read by a process that ignores the
/// refresh lock. The proof reads the file as untouched after either.
pub(super) fn installed_at(home: &Path) -> Option<i64> {
    fs::symlink_metadata(home.join(".claude").join(CREDS))
        .ok()
        .map(|m| m.ctime())
}

/// `s3`: replaces only `oauthAccount` in `$HOME/.claude.json`, keeping
/// every other key and the file's mode. A missing file is created. With no
/// block (an API-key profile without `oauthAccount`) the file is left
/// byte for byte as it was. With `approve` (issue #3777) the approved
/// moves from the outgoing to the incoming account are added in the same
/// write. Returns how many pairs were written.
fn patch_home_account(
    home: &Path,
    block: Option<&serde_json::Value>,
    approve: Option<(account_moves::Hold<'_>, &Account)>,
) -> Result<usize, ProfileError> {
    let Some(block) = block else {
        return Ok(0);
    };
    let mut v = match read_claude_json(home) {
        Some((v, _)) => v,
        None if !exists(&home.join(CLAUDE_JSON)) => serde_json::json!({}),
        // `swap` refuses this before J0; only a file damaged since then,
        // during recovery, gets here.
        None => {
            eprintln!("warning: {HOME_JSON_UNREADABLE}; its account was not updated");
            return Ok(0);
        }
    };
    let added = approve.map_or(0, |(hold, to)| account_moves::approve(&mut v, hold, to));
    if v.get("oauthAccount") == Some(block) && added == 0 {
        return Ok(0);
    }
    v["oauthAccount"] = block.clone();
    let bytes = serde_json::to_vec_pretty(&v).map_err(|e| refused(e.to_string()))?;
    write_atomic_keep_mode(home, CLAUDE_JSON, &bytes).map_err(ProfileError::Io)?;
    Ok(added)
}

/// Removes a profile the swap adopted that still holds no login: nothing
/// but the copied `oauthAccount` block is in it.
pub(super) fn remove_unused_adoption(store: &ProfileStore, j: &RotateJournal) {
    let dir = store.root().join(&j.from);
    if j.adopt
        && !exists(&dir.join(CREDS))
        && let Err(e) = fs::remove_dir_all(&dir)
    {
        eprintln!("warning: unused profile {} was not removed: {e}", j.from);
    }
}
