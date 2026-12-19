//! Issue #3988: recovery of a credit link step that stopped half way. It
//! decides by where the journal's inodes are, never by the phase, as the
//! swap's recovery does. A step whose incoming login is already at its
//! destination goes forward to the whole state, and the swap's recovery
//! then finishes it as a swap; a step that has not got so far goes back.
//! Only a temporary name whose file also has a real name is removed, never
//! the last name of a login. Anything else freezes the journal.
//!
//! The whole states: before the move in; the link standing (the credit
//! login at the host path, the plan login in its folder); after the move
//! away (the plan login at the host path, the credit login in its folder).

use super::credit_link::{
    At, IN_TMP, LINK_TMP, OUT_TMP, Record, clear, ino_at, load, make_link, remove_spare, save,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::ledger::{LinkKind, RotateJournal, RotateState};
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
        LinkKind::Back => super::credit_link_back::settle(rs, home, j, to_dir),
    }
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
    if at_l == Some(target) && at_s == Some(live) && plain(s) {
        // The host reads the credit login: the link goes forward.
        if plain(p) && ino_at(p) == Some(target) {
            make_link(l, p)?;
        }
        let standing = load(rs)?.filter(|r| r.profile == j.to && r.at() == At::Standing);
        if standing.is_none() {
            let linked = fs::read_link(p).is_ok_and(|x| x == l);
            if !linked {
                return Ok(Settled::Freeze(MISPLACED));
            }
            save(rs, &Record::of(&j.to, p, l)?)?;
        }
        return Ok(Settled::Forward);
    }
    Ok(Settled::Freeze(MISPLACED))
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
