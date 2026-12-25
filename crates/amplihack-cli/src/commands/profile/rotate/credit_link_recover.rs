//! Issue #3988: recovery of a credit link step that stopped half way. It
//! decides by where the journal's inodes are, never by the phase, as the
//! swap's recovery does. A step whose incoming login is already at its
//! destination goes forward to the whole state, and the swap's recovery
//! then finishes it as a swap; a step that has not got so far goes back.
//! Only a temporary name whose file also has a real name is removed, never
//! the last name of a login. Anything else freezes the journal.
//!
//! The whole states: before the move in; the link standing (the moved-in
//! login at the host path, the outgoing login in its folder). A move through
//! goes from one standing link to the next.

use super::credit_link::{
    At, IN_TMP, LINK_TMP, OUT_TMP, Record, clear, ino_at, load, make_link, remove_spare, save,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::ledger::{LinkKind, Phase, RotateJournal, RotateState};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// What the link recovery left for the swap's recovery.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Settled {
    /// No link step: the swap's recovery runs as before.
    NotLinked,
    /// The logins are where a finished exchange leaves them; the swap's
    /// recovery finishes forward.
    Forward,
    /// Nothing moved for good: the swap's recovery rolls back.
    Back,
    /// The inodes are nowhere the steps leave them.
    Freeze(&'static str),
    /// A put back settled: both readers have a login, and no swap is
    /// pending.
    Done,
}

pub(in crate::commands::profile::rotate) const MISPLACED: &str =
    "the credit link's logins are not where the journal expects";

fn nlink(p: &Path) -> u64 {
    fs::symlink_metadata(p).map_or(0, |m| m.nlink())
}

fn plain(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// Removes `tmp` when it is a link, or a second name of `ino` while
/// `real` also holds `ino`.
fn tidy(tmp: &Path, ino: u64, real: &Path) -> std::io::Result<()> {
    let m = match fs::symlink_metadata(tmp) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if m.file_type().is_symlink() || (m.ino() == ino && ino_at(real) == Some(ino)) {
        return remove_spare(tmp);
    }
    Ok(())
}

/// Settles the link step of `j`, if it has one. `from_dir` and `to_dir` are
/// the journal's profile folders, both checked.
pub(in crate::commands::profile::rotate) fn settle(
    rs: &RotateState,
    home: &Path,
    j: &RotateJournal,
    from_dir: &Path,
    to_dir: &Path,
) -> Result<Settled, ProfileError> {
    let Some(link) = &j.link else {
        return Ok(Settled::NotLinked);
    };
    let l = home.join(".claude").join(CREDS);
    let (t, s) = (to_dir.join(CREDS), from_dir.join(CREDS));
    match link.kind {
        LinkKind::In => settle_in(rs, j, (&l, &t, &s)),
        LinkKind::Out => settle_out(rs, j, (&l, &t, &s)),
        LinkKind::Through => settle_through(rs, j, (&l, &t, &s)),
        LinkKind::Back => super::credit_link_back::settle(rs, home, j, to_dir),
        LinkKind::Fill => Ok(settle_fill(j, (&l, &t))),
    }
}

/// Issue #4137: `l` the host path and `p` the path the login is moved from.
/// The move is one rename, so the login is at one of them. Back: `p` still
/// has it, and a login that a person made at `l` meanwhile stays. Forward:
/// it is at `l` (perhaps renewed there since), and `p` holds nothing or the
/// link.
fn settle_fill(j: &RotateJournal, (l, p): (&Path, &Path)) -> Settled {
    let (at_l, at_p) = (ino_at(l), ino_at(p));
    if plain(p) && (at_l.is_none() || (at_p == Some(j.target_ino) && at_l != at_p)) {
        return Settled::Back;
    }
    if plain(l) && (at_p.is_none() || fs::read_link(p).is_ok_and(|x| x == l)) {
        return Settled::Forward;
    }
    Settled::Freeze(MISPLACED)
}

/// `l` the host path, `p` the fallback's path, `s` the outgoing plan
/// login's path in its folder.
fn settle_in(
    rs: &RotateState,
    j: &RotateJournal,
    (l, p, s): (&Path, &Path, &Path),
) -> Result<Settled, ProfileError> {
    let (live, target) = (j.live_ino, j.target_ino);
    tidy(&l.with_file_name(IN_TMP), target, p)?;
    tidy(&p.with_file_name(LINK_TMP), 0, p)?;
    let (at_l, at_s) = (ino_at(l), ino_at(s));
    if at_l == Some(live) && plain(p) && ino_at(p) == Some(target) {
        // Before the host step: only the plan login's second name may exist.
        if at_s == Some(live) && nlink(l) > 1 {
            fs::remove_file(s)?;
        } else if at_s.is_some() {
            return Ok(Settled::Freeze(MISPLACED));
        }
        return Ok(Settled::Back);
    }
    // The host step is recorded done (phase `S1` or later is written only
    // after it), and Claude has since renewed the incoming login at the host
    // path by its own rename: `p` keeps the older second name, which the
    // link replaces. As the exchange's recovery tolerates a refresh in
    // `~/.claude` after the exchange (issue #1592).
    let refreshed = j.phase != Phase::J0
        && at_l.is_some_and(|i| i != live && i != target)
        && plain(l)
        && plain(p)
        && ino_at(p) == Some(target)
        && nlink(p) == 1;
    if refreshed && at_s == Some(live) && plain(s) {
        // Claude renewed the incoming login at the host path: `p` keeps the
        // older file's last name. The swap's recovery checks the host
        // login's identity first; the link replaces that name only once it
        // finishes ([`link_after_forward`]).
        return forward(rs, j, l, p);
    }
    if at_l == Some(target) && at_s == Some(live) && plain(s) {
        // The host reads the incoming login: the link replaces its second
        // name now, as the identity read trusts a file with one name only.
        // Nothing is lost: `p` named the host file.
        second_name_to_link(l, p, target)?;
        return forward(rs, j, l, p);
    }
    Ok(Settled::Freeze(MISPLACED))
}

/// Replaces `p`, a second name of the host file `l` (inode `target`), by the
/// link to `l`.
fn second_name_to_link(l: &Path, p: &Path, target: u64) -> std::io::Result<()> {
    if plain(p) && ino_at(p) == Some(target) && ino_at(l) == Some(target) {
        make_link(l, p)?;
    }
    Ok(())
}

/// Forward, when the incoming folder holds the incoming login's second name
/// (the link is still to make) or a link to the host path; frozen otherwise.
/// A link to the host path there without its record gets the record, so
/// the identity read of the incoming profile follows it.
fn forward(
    rs: &RotateState,
    j: &RotateJournal,
    l: &Path,
    p: &Path,
) -> Result<Settled, ProfileError> {
    let standing = load(rs)?.is_some_and(|r| r.profile == j.to && r.at() == At::Standing);
    if standing || (plain(p) && ino_at(p) == Some(j.target_ino)) {
        return Ok(Settled::Forward);
    }
    if fs::read_link(p).is_ok_and(|x| x == l) {
        save(rs, &Record::of(&j.to, p, l)?)?;
        return Ok(Settled::Forward);
    }
    Ok(Settled::Freeze(MISPLACED))
}

/// After the swap's recovery finished a link step forward, its identity
/// checks passed: the incoming folder gets its link and record if it does
/// not hold them yet. It may still hold the incoming login's second name,
/// an older one when Claude renewed that login at the host path before
/// recovery (issue #1592's tolerated refresh).
pub(in crate::commands::profile::rotate) fn link_after_forward(
    rs: &RotateState,
    home: &Path,
    j: &RotateJournal,
    to_dir: &Path,
) -> Result<(), ProfileError> {
    if !matches!(
        j.link.as_ref().map(|k| k.kind),
        Some(LinkKind::In | LinkKind::Through | LinkKind::Fill)
    ) {
        return Ok(());
    }
    if load(rs)?.is_some_and(|r| r.profile == j.to && r.at() == At::Standing) {
        return Ok(());
    }
    let (l, p) = (home.join(".claude").join(CREDS), to_dir.join(CREDS));
    // The incoming login's second name: with the host path still, or alone
    // after Claude renewed the host file.
    let second = plain(&p)
        && ino_at(&p) == Some(j.target_ino)
        && (nlink(&p) == 1 || ino_at(&l) == Some(j.target_ino));
    if second && plain(&l) {
        make_link(&l, &p)?;
    }
    if j.is_fill() && plain(&l) && ino_at(&p).is_none() {
        super::credit_link_move::link_where_none(&l, &p)?;
    }
    if fs::read_link(&p).is_ok_and(|x| x == l) {
        save(rs, &Record::of(&j.to, &p, &l)?)?;
    }
    Ok(())
}

/// `l` the host path, `t` the incoming plan login's path, `p` the linked
/// fallback's path.
fn settle_out(
    rs: &RotateState,
    j: &RotateJournal,
    (l, t, p): (&Path, &Path, &Path),
) -> Result<Settled, ProfileError> {
    let (live, target) = (j.live_ino, j.target_ino);
    tidy(&p.with_file_name(OUT_TMP), live, l)?;
    tidy(&p.with_file_name(LINK_TMP), 0, p)?;
    let (at_l, at_t, at_p) = (ino_at(l), ino_at(t), ino_at(p));
    if at_l == Some(live) && at_t == Some(target) {
        let record = load(rs)?.filter(|r| r.profile == j.from);
        match record.as_ref().map(Record::at) {
            Some(At::Standing) => return Ok(Settled::Back),
            // The credit login has its second name back at `p`: the link
            // is made again, and the host stays on the credit login.
            _ if plain(p) && at_p == Some(live) => {
                make_link(l, p)?;
                save(rs, &Record::of(&j.from, p, l)?)?;
                return Ok(Settled::Back);
            }
            _ => return Ok(Settled::Freeze(MISPLACED)),
        }
    }
    if at_l == Some(target) && at_t.is_none() && at_p == Some(live) && plain(p) {
        clear(rs)?;
        return Ok(Settled::Forward);
    }
    Ok(Settled::Freeze(MISPLACED))
}

/// `l` the host path, `p` the incoming login's path, `s` the outgoing
/// linked login's path. Back: the outgoing link is made again if step (i)
/// replaced it. Forward: the incoming login is at the host, so its folder
/// gets the link and the record.
fn settle_through(
    rs: &RotateState,
    j: &RotateJournal,
    (l, p, s): (&Path, &Path, &Path),
) -> Result<Settled, ProfileError> {
    let (live, target) = (j.live_ino, j.target_ino);
    tidy(&l.with_file_name(IN_TMP), target, p)?;
    tidy(&p.with_file_name(LINK_TMP), 0, p)?;
    tidy(&s.with_file_name(OUT_TMP), live, l)?;
    tidy(&s.with_file_name(LINK_TMP), 0, s)?;
    let (at_l, at_s) = (ino_at(l), ino_at(s));
    if at_l == Some(live) && plain(p) && ino_at(p) == Some(target) {
        let record = load(rs)?.filter(|r| r.profile == j.from);
        match record.as_ref().map(Record::at) {
            Some(At::Standing) => return Ok(Settled::Back),
            _ if plain(s) && at_s == Some(live) => {
                make_link(l, s)?;
                save(rs, &Record::of(&j.from, s, l)?)?;
                return Ok(Settled::Back);
            }
            _ => return Ok(Settled::Freeze(MISPLACED)),
        }
    }
    if at_l == Some(target) && at_s == Some(live) && plain(s) {
        second_name_to_link(l, p, target)?;
        return forward(rs, j, l, p);
    }
    Ok(Settled::Freeze(MISPLACED))
}
