//! Recovery of an interrupted swap (D10): settles it by where the recorded
//! inodes are, with fresh credential-bound authorization before completion.
//! Login movement uses renames and never deletes a login.

use super::identify::{LoginKind, login_kind};
use super::ledger::{Phase, RotateJournal, RotateState};
use super::login_identity::{Reader, UNAVAILABLE};
use super::swap::Source;
use super::swap::{
    LOGINS_MISPLACED, describe, drop_locks, finish, ino_at, remove_unused_adoption, show,
};
use super::swap_authorize::authorize;
use super::swap_check::credit_link_recover::Settled;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, move_login};
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::path::Path;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoverOutcome {
    None,
    RolledBack { from: ProfileName, to: ProfileName },
    RolledForward { from: ProfileName, to: ProfileName },
    Inconsistent(String),
}

/// Marks the journal `inconsistent`: no swap until a person resolves it.
/// Claude's refresh locks the swap took are released first (by inode), so
/// Claude can still refresh its token while the journal waits.
fn freeze(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    mut j: RotateJournal,
    reason: &str,
) -> Result<RecoverOutcome, ProfileError> {
    drop_locks(store, rs, home, &mut j)?;
    j.phase = Phase::Inconsistent;
    rs.save_journal(&j)?;
    Ok(RecoverOutcome::Inconsistent(reason.to_string()))
}

/// Settles an interrupted swap by where the recorded inodes are; the
/// phase never decides. Fresh trusted identity authorizes completion;
/// login movement uses renames and never deletes a login.
pub fn recover(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
) -> Result<RecoverOutcome, ProfileError> {
    // Issue #2218: as in a cycle, an excluded login's identity comes from
    // local files (daemon start-up recovery).
    let budget = super::identify::excluded_offline::gated_budget(store, rs, home)?;
    let read = super::login_identity::default_read();
    recover_with(
        store,
        rs,
        home,
        Reader {
            read: &read,
            budget: &budget,
        },
    )
}

pub(super) fn recover_with(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    reader: Reader<'_>,
) -> Result<RecoverOutcome, ProfileError> {
    let Some(mut j) = rs.load_journal()? else {
        return Ok(RecoverOutcome::None);
    };
    if j.phase == Phase::Inconsistent {
        return Ok(RecoverOutcome::Inconsistent(
            "an earlier swap stopped half way".into(),
        ));
    }
    // Another HOME (sudo, cron) changes nothing: the run with the journal's
    // HOME recovers it.
    if home.to_str() != Some(j.home.as_str()) {
        return Ok(RecoverOutcome::Inconsistent(
            "the journal is for another home directory".into(),
        ));
    }
    // Names were checked when the journal was loaded.
    let (from, to) = (ProfileName::parse(&j.from)?, ProfileName::parse(&j.to)?);
    if j.phase == Phase::Checking {
        // Preflight never authorizes login movement or creates adoption profiles.
        if super::swap::check_home(home).is_err() || store.verify_profile_dir(&to).is_err() {
            return Ok(RecoverOutcome::Inconsistent(
                "preflight lock paths changed".into(),
            ));
        }
        drop_locks(store, rs, home, &mut j)?;
        rs.delete_journal()?;
        return Ok(RecoverOutcome::RolledBack { from, to });
    }
    let (Ok(from_dir), Ok(to_dir)) = (
        store.verify_profile_dir(&from),
        store.verify_profile_dir(&to),
    ) else {
        return freeze(
            store,
            rs,
            home,
            j,
            "a profile directory failed the directory check",
        );
    };
    // Issue #3988: a credit link step settles first, by its own inodes.
    let settled = super::swap_check::credit_link_recover::settle(rs, home, &j, &from_dir, &to_dir)?;
    match settled {
        Settled::Freeze(why) => return freeze(store, rs, home, j, why),
        Settled::Back => {
            drop_locks(store, rs, home, &mut j)?;
            rs.delete_journal()?;
            remove_unused_adoption(store, &j);
            return Ok(RecoverOutcome::RolledBack { from, to });
        }
        Settled::Done => {
            drop_locks(store, rs, home, &mut j)?;
            rs.delete_journal()?;
            return Ok(RecoverOutcome::None);
        }
        Settled::Forward | Settled::NotLinked => {}
    }
    let l = home.join(".claude").join(CREDS);
    if !fs::symlink_metadata(&l).is_ok_and(|m| m.is_file()) {
        return freeze(store, rs, home, j, "no login in ~/.claude");
    }
    let (t, s) = (to_dir.join(CREDS), from_dir.join(CREDS));
    // A forward link step leaves the incoming profile's path a link, read as no login.
    let at_t = ino_at(&t).filter(|_| settled != Settled::Forward);
    let at_s = ino_at(&s);
    if at_t == Some(j.target_ino) && at_s.is_none() {
        drop_locks(store, rs, home, &mut j)?;
        rs.delete_journal()?;
        remove_unused_adoption(store, &j);
        return Ok(RecoverOutcome::RolledBack { from, to });
    }
    let fill = j.is_fill(); // Issue #4137: no login goes out.
    let outgoing = if fill || at_t == Some(j.live_ino) && at_s.is_none() {
        &to_dir
    } else if at_s == Some(j.live_ino) && at_t.is_none() {
        &from_dir
    } else {
        return freeze(store, rs, home, j, LOGINS_MISPLACED);
    };
    // Issue #2218: an excluded outgoing login is never read over the
    // network, whichever folder the interrupted swap left it in.
    if super::identify::excluded_offline::is_excluded(store, &from) {
        reader.budget.add_local_only(outgoing);
    }
    // Recovery may run after an earlier uncertain attempt released its
    // locks. Reacquire them before fresh evidence authorizes any action.
    let locked = (|| {
        for (dir, held) in [
            (&home.join(".claude"), &mut j.home_lock_ino),
            (&to_dir, &mut j.to_lock_ino),
        ] {
            match (
                *held,
                ino_at(&dir.join(crate::commands::profile::auto_switch::kit::REFRESH_LOCK)),
            ) {
                (Some(a), Some(b)) if a == b => {}
                (_, None) => {
                    *held = Some(super::swap::take_lock(dir)?);
                }
                _ => return Err(super::swap_authorize::refused(UNAVAILABLE)),
            }
        }
        rs.save_journal(&j)
    })();
    if let Err(e) = locked {
        let held = j.clone();
        if let Err(save) = drop_locks(store, rs, home, &mut j) {
            super::swap::release_locks(store, home, &held);
            return Err(save);
        }
        return Ok(RecoverOutcome::Inconsistent(e.to_string()));
    }
    let source = if fill {
        Source::Empty
    } else if j.adopt {
        Source::Adopt
    } else {
        Source::Profile(from.clone())
    };
    let platform_in =
        login_kind(&l) == LoginKind::NoOAuth && kind::kind_of(store, &to, home) == Kind::Platform;
    let platform_out = login_kind(&outgoing.join(CREDS)) == LoginKind::NoOAuth
        && kind::kind_of(store, &from, home) == Kind::Platform;
    let auth = match authorize(
        store,
        rs,
        &source,
        &to,
        outgoing,
        &home.join(".claude"),
        platform_in,
        platform_out,
        reader,
        if j.ended_login.is_some() {
            super::swap_authorize::Proof::EndedRecovery(&j)
        } else {
            super::swap_authorize::Proof::Recovery(j.identity.as_ref())
        },
    ) {
        Ok(auth) if auth.current(store) => auth,
        result => {
            // Uncertainty is retryable: retain the original journal phase,
            // release only operation-owned locks, and move/relabel nothing.
            drop_locks(store, rs, home, &mut j)?;
            let why = result
                .err()
                .map_or_else(|| UNAVAILABLE.to_string(), |e| e.to_string());
            return Ok(RecoverOutcome::Inconsistent(why));
        }
    };
    if !fill
        && outgoing == &to_dir
        && let Err(e) = move_login(&t, &s, &show)
    {
        let why = format!(
            "the outgoing login could not be moved to its profile: {}",
            describe(e)
        );
        return freeze(store, rs, home, j, &why);
    }
    // Moving the outgoing login does not change the incoming binding.
    // Issue #2218: no install time is recorded. The exchange happened
    // before this run, and the locks may have been released since (an
    // outgoing move that failed leaves `~/.claude` to Claude), so the login
    // may have been refreshed or replaced by hand. Its change time now
    // would read that write as the install. Without the field the proof of
    // an excluded live login falls back to `swapped_at`, the swap's start,
    // which is earlier than any such write.
    finish(rs, home, &j, &auth.incoming, None, None)?;
    super::swap_check::credit_link_recover::link_after_forward(rs, home, &j, &to_dir)?;
    drop_locks(store, rs, home, &mut j)?;
    rs.delete_journal()?;
    super::swap_expect::settle(store, &from, auth.pending);
    Ok(RecoverOutcome::RolledForward { from, to })
}
