//! Completion writes display and ledger identity from the incoming evidence.
use super::identify::{Account, LoginKind, login_kind};
use super::ledger::{LIVE_KIND_PLATFORM, Phase, RotateJournal, RotateState};
use super::swap::{HOME_JSON_UNREADABLE, step};
use super::swap_authorize::refused;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{
    CLAUDE_JSON, CREDS, exists, now, write_atomic_keep_mode,
};
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

#[path = "account_moves.rs"]
pub(in crate::commands::profile) mod account_moves;

/// Write `s3` and `s4`; the caller releases its locks before deleting the journal.
///
/// `live_login_at` is recorded as the ledger's field of that name (issue
/// #2218): the install time of the login now in `~/.claude`, which the
/// swap reads with [`installed_at`] right after its exchange. Recovery
/// passes `None`, which clears any earlier value: it runs after the
/// exchange, so a refresh or `claude login` may already have written the
/// login, and a time read then would hide that write.
///
/// Issues #3777, #3884 and #3916: `hold` is given only for the rotator's own
/// move onto a login that is no API key (`account_moves::hold`). The same
/// write of `~/.claude.json` then adds Claude Code's "don't ask again"
/// choice for every pair among the known accounts, whatever their kind or
/// organization, and the rotate log records one line of counts. Every other
/// caller passes `None`.
pub(super) fn finish(
    rs: &RotateState,
    home: &Path,
    j: &RotateJournal,
    incoming: &super::login_identity::Bound,
    live_login_at: Option<i64>,
    hold: Option<account_moves::Hold>,
) -> Result<(), ProfileError> {
    let mut j = j.clone();
    if !incoming.current() {
        return Err(ProfileError::RotateInconsistent(
            super::login_identity::UNAVAILABLE.into(),
        ));
    }
    let block = incoming.account().map(Account::block);
    if let Some(c) = patch_home_account(rs, home, block.as_ref(), hold.as_ref())? {
        super::daemon::log_line(rs, &account_moves::count_line(c));
    }
    step(rs, &mut j, Phase::S3)?;
    let mut l = rs.load_ledger()?.unwrap_or_default();
    l.live = Some(j.to.clone());
    l.previous = (!j.is_fill()).then(|| j.from.clone());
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
/// byte for byte as it was. With `hold` (issues #3884 and #3916) the day's
/// backup is kept first when a pair of known accounts is missing
/// (`account_moves::back_up`), then the file is read again, the missing
/// pairs go into the same write, and the counts are returned for the rotate
/// log. `None` when the write carried no pairs or nothing was written. This
/// write is not left out when another process changes the file after the
/// read, as a folder's is (`account_moves::write_folder`): the move has to
/// put the incoming `oauthAccount` in place.
fn patch_home_account(
    rs: &RotateState,
    home: &Path,
    block: Option<&serde_json::Value>,
    hold: Option<&account_moves::Hold>,
) -> Result<Option<account_moves::Counts>, ProfileError> {
    use account_moves::{HomeJson, Skip};
    let Some(block) = block else {
        return Ok(None);
    };
    let at = now();
    let hold = hold.filter(|h| account_moves::back_up(rs, home, h.keys(), at));
    if hold.is_some() {
        account_moves::before_reread(home);
    }
    let (mut v, raw) = match account_moves::read_home(home) {
        HomeJson::Found(raw, v) => (v, Some(raw)),
        HomeJson::Missing => (serde_json::json!({}), None),
        // `swap` refuses this before J0; only a file damaged since then,
        // during recovery, gets here.
        HomeJson::Unreadable => {
            eprintln!("warning: {HOME_JSON_UNREADABLE}; its account was not updated");
            if hold.is_some() {
                super::daemon::log_line(rs, &account_moves::skip_line(Skip::Home));
            }
            return Ok(None);
        }
    };
    let counts = hold.and_then(|h| account_moves::merge(rs, &mut v, raw.as_deref(), h.keys(), at));
    if v.get("oauthAccount") == Some(block) && counts.is_none_or(|c| c.added == 0) {
        return Ok(None);
    }
    v["oauthAccount"] = block.clone();
    let bytes = serde_json::to_vec_pretty(&v).map_err(|e| refused(e.to_string()))?;
    write_atomic_keep_mode(home, CLAUDE_JSON, &bytes).map_err(ProfileError::Io)?;
    Ok(counts)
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
