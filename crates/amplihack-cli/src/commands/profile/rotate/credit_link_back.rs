//! Issue #3988, point 3: the put back. A write to the sign-in store by the
//! session on the linked fallback's folder renames a new file over the link
//! at `P`, so that session keeps its login and the host file at `L` goes
//! stale. Each cycle, after swap recovery and before the live refresh, the
//! rotator gives that newer file its second name at the host path and makes
//! the link again, under the agent CLI's locks in both folders:
//!
//! 1. `link(P, <host>/.credentials.json.amplihack-in)`, renamed over `L`;
//! 2. a fresh link to `L` under a temporary name, renamed over `P`.
//!
//! No reader ever finds either path without a login, and no login is
//! copied. A write on the host side renames at `L` and leaves the link
//! standing, so nothing is done for it; nor for a writer that changes the
//! file in place through the link. A missing link, or one the rotator did
//! not make, is logged and left for hand-change handling.
//!
//! A plain file at `P` is put back only when it holds the fallback's
//! account. Before any lock is taken, the account the file signs in to is
//! read (the cycle's identity reader, which never refreshes) and compared
//! with the account the ledger authorised for the host when the link was
//! made, and with the profile's recorded account when one is kept. A file
//! of any other account (a sign-in in that folder to another account, or a
//! file restored by hand) is not moved: the put back is `NotActed` with
//! [`other_account_line`]. A read that fails defers the put back.

use super::credit_link::{
    At, IN_TMP, LINK_TMP, Record, ino_at, load, make_link, put, remove_spare, save,
};
use super::credit_link_recover::Settled;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, abort_point, movable_login};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::ledger::{LinkKind, Phase, RotateJournal, RotateState};
use crate::commands::profile::store::ProfileStore;
use std::fs;
use std::path::Path;

/// What the put back did this cycle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Outcome {
    /// No record, or the recorded link stands.
    Nothing,
    /// The profile's newer login went to the host and the link is back.
    PutBack(String),
    /// The record names a path that holds no link of the rotator's and no
    /// plain login; nothing is done. The text is the log line.
    NotActed(String),
    /// The put back could not run this cycle; the text says why.
    Deferred(String),
}

/// The log line for a put back.
pub fn put_back_line(profile: &str) -> String {
    format!("credit link: put back {profile} link after a write in its folder")
}

/// The log line for a record the put back does not act on.
pub fn not_acted_line(profile: &str) -> String {
    format!(
        "credit link: {profile} sign-in path is not the recorded link; left for hand-change handling"
    )
}

/// The log line for a file at the profile's path that signs in to an
/// account other than the profile's.
pub fn other_account_line(profile: &str) -> String {
    format!(
        "credit link: {profile} sign-in file holds another account; left for hand-change handling"
    )
}

/// The log line for a plain file at the profile's path that is not private
/// to this user or has another name, so it is not put in front of the host.
pub fn not_movable_line(profile: &str) -> String {
    format!(
        "credit link: {profile} sign-in file is not private or has another name; left for hand-change handling"
    )
}

/// What the put back did under the locks.
enum Done {
    Moved,
    NotMovable,
    Changed,
}

/// Whether `found`, the account of the file at the profile's path, is the
/// account the ledger authorised for the host while `profile` is live, and
/// the profile's recorded account when one is kept. No evidence is no match.
fn is_profiles_account(
    store: &ProfileStore,
    rs: &RotateState,
    profile: &str,
    found: &Account,
) -> Result<bool, ProfileError> {
    let Some(ledger) = rs.load_ledger()? else {
        return Ok(false);
    };
    let authorised = ledger.live.as_deref() == Some(profile)
        && ledger
            .login_identity
            .as_ref()
            .is_some_and(|i| i.names(found));
    let recorded = ProfileName::parse(profile).ok().is_some_and(|name| {
        super::super::cred_identity::record_of(store, &name).is_none_or(|r| r.names(found))
    });
    Ok(authorised && recorded)
}

/// Runs the put back for the record in `rs`, if one stands. `home` is
/// `$HOME`; `now` is the journal's start time; `read` reads the account of
/// the login in a folder, without a refresh.
pub(in crate::commands::profile::rotate) fn run(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    now: i64,
    read: &dyn Fn(&Path) -> Result<Account, &'static str>,
) -> Result<Outcome, ProfileError> {
    let Some(rec) = load(rs)? else {
        return Ok(Outcome::Nothing);
    };
    let l = home.join(".claude").join(CREDS);
    match rec.at() {
        At::Standing => return Ok(Outcome::Nothing),
        At::Other => return Ok(Outcome::NotActed(not_acted_line(&rec.profile))),
        At::Plain => {}
    }
    if Path::new(&rec.target) != l || rec.path().file_name() != Some(CREDS.as_ref()) {
        return Ok(Outcome::NotActed(not_acted_line(&rec.profile)));
    }
    let p = rec.path().to_path_buf();
    let Some(pdir) = p.parent() else {
        return Ok(Outcome::NotActed(not_acted_line(&rec.profile)));
    };
    let (Some(live_ino), Some(target_ino)) = (ino_at(&l), ino_at(&p)) else {
        return Ok(Outcome::NotActed(not_acted_line(&rec.profile)));
    };
    if live_ino == target_ino {
        // An earlier put back stopped after its host step: only the link
        // is left to make.
        make_link(&l, &p)?;
        save(rs, &Record::of(&rec.profile, &p, &l)?)?;
        return Ok(Outcome::PutBack(put_back_line(&rec.profile)));
    }
    // The file goes in front of every host session: it must be the
    // fallback's account, as a swap's incoming login must be. The read is
    // made before any lock, and the inodes are checked again under them.
    let found = match read(pdir) {
        Ok(found) => found,
        Err(cause) => {
            return Ok(Outcome::Deferred(format!(
                "the account in the {} sign-in file could not be read: {cause}",
                rec.profile
            )));
        }
    };
    if ino_at(&p) != Some(target_ino) {
        return Ok(Outcome::Deferred(
            "the profile's login changed during the put back".into(),
        ));
    }
    if !is_profiles_account(store, rs, &rec.profile, &found)? {
        return Ok(Outcome::NotActed(other_account_line(&rec.profile)));
    }
    let mut j = RotateJournal {
        version: 1,
        from: rec.profile.clone(),
        to: rec.profile.clone(),
        adopt: false,
        phase: Phase::Checking,
        home: home
            .to_str()
            .ok_or_else(|| super::credit_link::refused("HOME is not UTF-8"))?
            .into(),
        live_ino,
        target_ino,
        target_dev: None,
        ended_login: None,
        home_lock_ino: None,
        to_lock_ino: None,
        started_at: now,
        pid: std::process::id(),
        identity: None,
        link: None,
    };
    rs.save_journal(&j)?;
    let locked = (|| {
        j.home_lock_ino = Some(super::super::swap::take_lock(&home.join(".claude"))?);
        rs.save_journal(&j)?;
        super::credit_link::lock(rs, home, pdir, &mut j, LinkKind::Back, &rec.profile)
    })();
    if let Err(e) = locked {
        let reason = e.to_string();
        let _ = super::super::swap::abandon(store, rs, home, &mut j, e);
        return Ok(Outcome::Deferred(reason));
    }
    let done = (|| {
        // A write that came after the cycle read the path wins: its file
        // is the one the next cycle puts back.
        if ino_at(&p) != Some(target_ino) || ino_at(&l) != Some(live_ino) || rec.at() != At::Plain {
            return Ok(Done::Changed);
        }
        // The file goes to the host as a move in's incoming login does:
        // owned by this user, private to it, and with no other name.
        if !movable_login(&p) {
            return Ok(Done::NotMovable);
        }
        put(&p, &l.with_file_name(IN_TMP), &l)?;
        j.phase = Phase::S1;
        rs.save_journal(&j)?;
        abort_point("rotate-link-back-host");
        make_link(&l, &p)?;
        save(rs, &Record::of(&rec.profile, &p, &l)?)?;
        Ok::<Done, ProfileError>(Done::Moved)
    })();
    match done {
        Ok(done) => {
            super::super::swap::drop_locks(store, rs, home, &mut j)?;
            rs.delete_journal()?;
            Ok(match done {
                Done::Moved => Outcome::PutBack(put_back_line(&rec.profile)),
                Done::NotMovable => Outcome::NotActed(not_movable_line(&rec.profile)),
                Done::Changed => {
                    Outcome::Deferred("the profile's login changed during the put back".into())
                }
            })
        }
        Err(e) => {
            // The journal stays; recovery settles it by its inodes.
            let held = j.clone();
            if super::super::swap::drop_locks(store, rs, home, &mut j).is_err() {
                super::super::swap::release_locks(store, home, &held);
            }
            Err(e)
        }
    }
}

/// Recovery of a put back that stopped half way. Every state it can leave
/// is whole for both readers; only the link may be left to make.
pub(in crate::commands::profile::rotate) fn settle(
    rs: &RotateState,
    home: &Path,
    j: &RotateJournal,
    pdir: &Path,
) -> Result<Settled, ProfileError> {
    let l = home.join(".claude").join(CREDS);
    let p = pdir.join(CREDS);
    let tmp = l.with_file_name(IN_TMP);
    // The host's temporary name is removed only as a second name of `P`.
    if fs::symlink_metadata(&tmp).is_ok() {
        if ino_at(&tmp) == ino_at(&p) && ino_at(&p).is_some() {
            remove_spare(&tmp)?;
        } else {
            return Ok(Settled::Freeze(super::credit_link_recover::MISPLACED));
        }
    }
    let spare = p.with_file_name(LINK_TMP);
    if fs::symlink_metadata(&spare).is_ok_and(|m| m.file_type().is_symlink()) {
        remove_spare(&spare)?;
    }
    let Some(rec) = load(rs)?.filter(|r| r.profile == j.from) else {
        return Ok(Settled::Freeze(super::credit_link_recover::MISPLACED));
    };
    match rec.at() {
        At::Standing => Ok(Settled::Done),
        At::Plain if ino_at(&p).is_some() && ino_at(&p) == ino_at(&l) => {
            make_link(&l, &p)?;
            save(rs, &Record::of(&rec.profile, &p, &l)?)?;
            Ok(Settled::Done)
        }
        // The host step never ran: the next cycle's put back runs again.
        At::Plain if ino_at(&l) == Some(j.live_ino) => Ok(Settled::Done),
        _ => Ok(Settled::Freeze(super::credit_link_recover::MISPLACED)),
    }
}

/// The put back as a cycle runs it, in the prelude after swap recovery and
/// before the live refresh. Never in a read-only run. Its line goes to the
/// rotate log; a put back that fails is logged and left for the next cycle.
pub(in crate::commands::profile::rotate) fn in_cycle(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
    out: &mut crate::commands::profile::rotate::log::Sink,
) {
    if ctx.read_only {
        return;
    }
    let t = crate::commands::profile::auto_switch::kit::now();
    let read = |dir: &Path| ctx.identity_budget.read(&ctx.identity, dir);
    match run(&ctx.store, &ctx.rs, &ctx.home, (ctx.now)(), &read) {
        Ok(Outcome::Nothing) => {}
        Ok(Outcome::PutBack(line) | Outcome::NotActed(line)) => out.emit(t, &line),
        Ok(Outcome::Deferred(why)) => {
            out.emit(t, &format!("credit link: put back waits: {why}"));
        }
        Err(e) => out.emit(t, &format!("credit link: put back failed: {e}")),
    }
}
