//! Issue #3988: the credit link. When the host goes to the named credit
//! fallback while a session runs on that profile's own folder, the swap still
//! moves the fallback's login file to `~/.claude/.credentials.json` (`L`), as
//! every swap does, and leaves a symbolic link to it at the profile's path
//! (`P`). The sessions on the host path and the session on the profile's
//! folder then read one file. A renewal on the host side renames at `L`, and
//! the link still resolves. A renewal by the session on the profile's folder
//! replaces the link with a plain file holding the renewed login, so that
//! session never loses its sign-in; the rotator puts that file back at `L`
//! and the link again at `P` (`credit_link_back`).
//!
//! No step leaves `L` or `P` without a readable login, and no login is
//! copied: every new name is made with `link(2)` or `symlink(2)` under a
//! temporary name in the folder of its final path, then renamed over it.
//!
//! The rotator follows only the link it made and recorded in
//! `rotate/credit-link.json` (never in the shared ledger, as with
//! `pointer::rotator`). A link counts as the rotator's only when the record
//! exists, `readlink` gives the recorded target byte for byte, and `lstat`
//! gives the recorded device and inode. Any other link is not followed.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{REFRESH_LOCK, fsync_dir};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::{
    HeldLock, LinkJournal, LinkKind, LockAt, RotateJournal, RotateState,
};
use crate::commands::profile::store::ProfileStore;
use serde::{Deserialize, Serialize};
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// The record's file name in the rotate state folder.
pub const RECORD: &str = "credit-link.json";
/// The host side's temporary name for the login on its way to `L`.
pub const IN_TMP: &str = ".credentials.json.amplihack-in";
/// The profile side's temporary name for a new link.
pub const LINK_TMP: &str = ".credentials.json.amplihack-link";
/// The profile side's temporary name for the login on its way back to `P`.
pub const OUT_TMP: &str = ".credentials.json.amplihack-out";
/// The agent CLI's write lock for its sign-in store, per config folder.
pub const STORAGE_LOCK: &str = crate::commands::profile::usage_direct::STORAGE_LOCK;
/// The two locks the agent CLI takes before it writes its sign-in store.
pub const LOCKS: [&str; 2] = [REFRESH_LOCK, STORAGE_LOCK];
/// The refusal when the link changed under a step.
pub const LINK_CHANGED: &str = "the credit link is not as the rotator recorded it";

const VERSION: u32 = 1;

/// The rotator's record of the link it made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub version: u32,
    /// The linked profile: the login last moved in.
    pub profile: String,
    /// The profile's sign-in path, where the link is.
    pub path: String,
    /// The link's target: exactly the host sign-in path, absolute.
    pub target: String,
    pub dev: u64,
    pub ino: u64,
}

/// What stands at the record's profile path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum At {
    /// The rotator's link, as recorded.
    Standing,
    /// A plain file: a write on the profile's side replaced the link.
    Plain,
    /// Nothing, or something the rotator did not make.
    Other,
}

impl Record {
    /// The record for the link now at `p`, which points at `l`.
    pub fn of(profile: &str, p: &Path, l: &Path) -> std::io::Result<Self> {
        let m = fs::symlink_metadata(p)?;
        let text = |x: &Path| x.to_str().map(str::to_string).ok_or_else(not_utf8);
        Ok(Self {
            version: VERSION,
            profile: profile.to_string(),
            path: text(p)?,
            target: text(l)?,
            dev: m.dev(),
            ino: m.ino(),
        })
    }

    pub fn path(&self) -> &Path {
        Path::new(&self.path)
    }

    pub fn at(&self) -> At {
        let Ok(m) = fs::symlink_metadata(self.path()) else {
            return At::Other;
        };
        if m.file_type().is_file() {
            return At::Plain;
        }
        let read = fs::read_link(self.path()).ok();
        let same = read.is_some_and(|t| t.as_os_str().as_bytes() == self.target.as_bytes());
        if m.file_type().is_symlink() && same && m.dev() == self.dev && m.ino() == self.ino {
            At::Standing
        } else {
            At::Other
        }
    }

    /// The record is this profile's and its link stands.
    pub fn stands_for(&self, name: &str) -> bool {
        self.profile == name && self.at() == At::Standing
    }
}

fn not_utf8() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "path is not UTF-8")
}

pub(in crate::commands::profile::rotate) fn refused(msg: impl Into<String>) -> ProfileError {
    ProfileError::RotateRefused(msg.into())
}

pub(in crate::commands::profile::rotate) fn inconsistent(msg: impl Into<String>) -> ProfileError {
    ProfileError::RotateInconsistent(msg.into())
}

/// The record, if any. A record that cannot be read or parsed is an error.
pub fn load(rs: &RotateState) -> Result<Option<Record>, ProfileError> {
    const WHAT: &str = "credit link record";
    let Some(raw) = rs.read(&rs.dir.join(RECORD), WHAT)? else {
        return Ok(None);
    };
    let r: Record =
        serde_json::from_slice(&raw).map_err(|_| inconsistent(format!("{WHAT}: not valid")))?;
    if r.version != VERSION || ProfileName::parse(&r.profile).is_err() {
        return Err(inconsistent(format!("{WHAT}: not valid")));
    }
    Ok(Some(r))
}

pub fn save(rs: &RotateState, r: &Record) -> Result<(), ProfileError> {
    let bytes = serde_json::to_vec_pretty(r).map_err(|e| inconsistent(e.to_string()))?;
    rs.write(RECORD, &bytes)
}

pub fn clear(rs: &RotateState) -> Result<(), ProfileError> {
    match fs::remove_file(rs.dir.join(RECORD)) {
        Ok(()) => fsync_dir(&rs.dir).map_err(ProfileError::Io),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Whether the login path `path` (`<root>/<profile>/.credentials.json`)
/// holds the rotator's recorded, standing link: that profile's folder holds
/// no login of its own, and its login is the host file. Only such a link is
/// followed; a record that cannot be read is none.
pub fn linked(path: &Path) -> bool {
    if !fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    let Some(root) = path.parent().and_then(Path::parent) else {
        return false;
    };
    let rs = RotateState::new(root);
    load(&rs).ok().flatten().is_some_and(|r| {
        (r.path() == path || canonical(r.path()).is_some_and(|c| Some(c) == canonical(path)))
            && r.at() == At::Standing
    })
}

fn canonical(p: &Path) -> Option<PathBuf> {
    let parent = p.parent()?.canonicalize().ok()?;
    Some(parent.join(p.file_name()?))
}

/// Takes the agent CLI's write lock in the host folder and in the linked
/// profile's folder, and for a move through both of its locks in the
/// outgoing profile's folder, beyond the refresh locks the swap already
/// holds; for a put back, the linked folder's refresh lock as well. Each is
/// recorded in the journal as it is taken.
pub(in crate::commands::profile::rotate) fn lock(
    rs: &RotateState,
    home: &Path,
    pdir: &Path,
    j: &mut RotateJournal,
    kind: LinkKind,
    profile: &str,
) -> Result<(), ProfileError> {
    j.link = Some(LinkJournal {
        kind,
        profile: profile.to_string(),
        locks: Vec::new(),
    });
    let mut wanted = vec![
        (LockAt::Home, STORAGE_LOCK),
        (LockAt::Profile, STORAGE_LOCK),
    ];
    // The swap's own refresh lock is in the incoming profile's folder; the
    // outgoing linked profile's folder needs both.
    match kind {
        LinkKind::In | LinkKind::Fill => {}
        LinkKind::Through => {
            wanted.push((LockAt::From, STORAGE_LOCK));
            wanted.push((LockAt::From, REFRESH_LOCK));
        }
        LinkKind::Out | LinkKind::Back => wanted.push((LockAt::Profile, REFRESH_LOCK)),
    }
    let from = pdir.parent().map(|root| root.join(&j.from));
    for (at, name) in wanted {
        let dir = match at {
            LockAt::Home => home.join(".claude"),
            LockAt::Profile => pdir.to_path_buf(),
            LockAt::From => from.clone().ok_or_else(|| refused("no outgoing folder"))?,
        };
        let ino = take_named(&dir, name)?;
        if let Some(link) = j.link.as_mut() {
            link.locks.push(HeldLock {
                at,
                name: name.to_string(),
                ino,
            });
        }
        rs.save_journal(j)?;
    }
    Ok(())
}

/// Takes `<dir>/<name>` with a non-blocking `mkdir`, as the agent CLI does.
fn take_named(dir: &Path, name: &str) -> Result<u64, ProfileError> {
    let path = dir.join(name);
    let mut b = fs::DirBuilder::new();
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    match b.create(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(refused(
                "Claude holds its sign-in locks; the swap waits for the next cycle",
            ));
        }
        Err(e) => return Err(refused(format!("a sign-in lock could not be taken: {e}"))),
    }
    match fs::symlink_metadata(&path) {
        Ok(m) => Ok(m.ino()),
        Err(e) => {
            let _ = fs::remove_dir(&path);
            Err(e.into())
        }
    }
}

/// Releases the link locks the journal records, each only by its inode.
pub(in crate::commands::profile::rotate) fn release(
    store: &ProfileStore,
    home: &Path,
    j: &RotateJournal,
) {
    let Some(link) = &j.link else { return };
    for held in &link.locks {
        let dir = match held.at {
            LockAt::Home => home.join(".claude"),
            LockAt::Profile => store.root().join(&link.profile),
            LockAt::From => store.root().join(&j.from),
        };
        if !LOCKS.contains(&held.name.as_str()) {
            continue;
        }
        let path = dir.join(&held.name);
        if fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir() && m.ino() == held.ino)
            && let Err(e) = fs::remove_dir(&path)
        {
            eprintln!("warning: could not remove a sign-in lock ({e})");
        }
    }
}

pub(in crate::commands::profile::rotate) fn ino_at(p: &Path) -> Option<u64> {
    fs::symlink_metadata(p).ok().map(|m| m.ino())
}

pub(in crate::commands::profile::rotate) fn sync(p: &Path) -> std::io::Result<()> {
    fsync_dir(p.parent().unwrap_or(Path::new(".")))
}

/// Removes a temporary name left by an earlier step: a link, or a second
/// name of a file that keeps another. Never the last name of a login.
pub(in crate::commands::profile::rotate) fn remove_spare(tmp: &Path) -> std::io::Result<()> {
    match fs::symlink_metadata(tmp) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(m) if m.file_type().is_symlink() || (m.is_file() && m.nlink() > 1) => {
            fs::remove_file(tmp)?;
            sync(tmp)
        }
        Ok(_) => Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "a temporary name holds a login",
        )),
    }
}

/// Gives `src`'s file a second name `tmp` beside `dst`, then renames it over
/// `dst`: `dst` holds the old file or the new one at every moment.
pub(in crate::commands::profile::rotate) fn put(
    src: &Path,
    tmp: &Path,
    dst: &Path,
) -> std::io::Result<()> {
    remove_spare(tmp)?;
    fs::hard_link(src, tmp)?;
    if let Err(e) = fs::rename(tmp, dst) {
        let _ = fs::remove_file(tmp);
        return Err(e);
    }
    sync(dst)
}

/// Makes a link to `target` under a temporary name beside `at`, then renames
/// it over `at`.
pub(in crate::commands::profile::rotate) fn make_link(
    target: &Path,
    at: &Path,
) -> std::io::Result<()> {
    let tmp = at.with_file_name(LINK_TMP);
    remove_spare(&tmp)?;
    std::os::unix::fs::symlink(target, &tmp)?;
    if let Err(e) = fs::rename(&tmp, at) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    sync(at)
}
