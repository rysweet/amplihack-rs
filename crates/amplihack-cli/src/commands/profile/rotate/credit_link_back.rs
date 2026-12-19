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

use super::credit_link::{
    At, IN_TMP, LINK_TMP, Record, ino_at, load, make_link, put, remove_spare, save,
};
use super::credit_link_recover::Settled;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{CREDS, abort_point};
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

/// Runs the put back for the record in `rs`, if one stands. `home` is
/// `$HOME`; `now` is the journal's start time.
pub(in crate::commands::profile::rotate) fn run(
    store: &ProfileStore,
    rs: &RotateState,
    home: &Path,
    now: i64,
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
            return Ok(false);
        }
        put(&p, &l.with_file_name(IN_TMP), &l)?;
        j.phase = Phase::S1;
        rs.save_journal(&j)?;
        abort_point("rotate-link-back-host");
        make_link(&l, &p)?;
        save(rs, &Record::of(&rec.profile, &p, &l)?)?;
        Ok::<bool, ProfileError>(true)
    })();
    match done {
        Ok(moved) => {
            super::super::swap::drop_locks(store, rs, home, &mut j)?;
            rs.delete_journal()?;
            Ok(if moved {
                Outcome::PutBack(put_back_line(&rec.profile))
            } else {
                Outcome::Deferred("the profile's login changed during the put back".into())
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
    match run(&ctx.store, &ctx.rs, &ctx.home, (ctx.now)()) {
        Ok(Outcome::Nothing) => {}
        Ok(Outcome::PutBack(line) | Outcome::NotActed(line)) => out.emit(t, &line),
        Ok(Outcome::Deferred(why)) => {
            out.emit(t, &format!("credit link: put back waits: {why}"));
        }
        Err(e) => out.emit(t, &format!("credit link: put back failed: {e}")),
    }
}
