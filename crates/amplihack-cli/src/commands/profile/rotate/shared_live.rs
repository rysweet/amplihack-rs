//! Issue #3157: a shared record of each rotator's live login.
//!
//! Rotators on several hosts may serve the same set of logins. Two hosts on
//! one login spend it about twice as fast, so a rotator that knows where the
//! others are live ranks those logins after every other candidate of their
//! kind, in their organisation group, with room (`target::order`). It never
//! excludes them: such a login is chosen when no other of its kind has room.
//!
//! The setting is `--shared-live-dir DIR`, then `AMPLIHACK_ROTATE_SHARED_LIVE_DIR`
//! (empty counts as unset), then off. It is carried in `Settings`, so a
//! rotator started by `start` or by autostart passes it to its background
//! `watch` as the flag. Off, nothing is read or written. On, each rotator
//! writes one file in DIR as soon as the rotate lock is released after each
//! cycle's ledger record, and once when the watch starts ([`start`]), named
//! by a stable id of its profile root and the host it runs on, holding
//! `{"version":1,"live":"<profile>","at":<epoch>}`. Before a cycle's usage
//! reads it lists DIR, skips its own file and takes each other file's
//! `live`. For a swap it lists DIR again after those reads and the live
//! step, before the confirming read, and decides again when the set changed
//! ([`read_again`]). That narrows the span in which two rotators whose cycles
//! overlap take the same login to the confirming read and the swap; an
//! exclusive claim on a target is issue #3890's. A missing or unreadable
//! directory, an unreadable file and malformed content all count as "not
//! live elsewhere", each with a `skip:` line naming the folder or file and
//! the reason. A failed write is logged and never stops rotation, and with
//! the host name unreadable no record is written. Each `skip:` line is
//! written once per change, as the cycle's other repeated notes are.
//! `--dry-run` writes nothing and prints its `skip:` lines.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::daemon::log_line;
use crate::commands::profile::rotate::decide::Measured;
use crate::commands::profile::rotate::log::Sink;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The flag and its variable.
pub const FLAG: &str = "--shared-live-dir";
pub const VAR: &str = "AMPLIHACK_ROTATE_SHARED_LIVE_DIR";
/// The record format this rotator writes and reads.
const VERSION: u64 = 1;
/// The most bytes read of one record; a longer file is malformed.
const MAX_BYTES: u64 = 4096;
const EXT: &str = "json";

/// The flag, then the variable (empty counts as unset), then off. An empty
/// flag or a path that is not absolute is a config error naming its source.
pub fn resolve(
    flag: Option<&str>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<Option<PathBuf>, ProfileError> {
    let (source, raw) = match flag {
        Some(f) => (FLAG, OsString::from(f)),
        None => match env(VAR).filter(|v| !v.is_empty()) {
            Some(v) => (VAR, v),
            None => return Ok(None),
        },
    };
    let dir = PathBuf::from(&raw);
    if raw.is_empty() || !dir.is_absolute() {
        let shown = crate::commands::profile::rotate::settings::shown(&raw.to_string_lossy());
        return Err(ProfileError::RotateConfig(format!(
            "invalid rotate setting {source} {shown}: expected an absolute directory path"
        )));
    }
    Ok(Some(dir))
}

/// The setting as `Settings` carries it: the directory, leaked once when the
/// settings are resolved so `Settings` stays `Copy`, or `None` when off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SharedLive(Option<&'static Path>);

impl SharedLive {
    /// [`resolve`], for `settings::resolve`.
    pub fn resolve(
        flag: Option<&str>,
        env: &dyn Fn(&str) -> Option<OsString>,
    ) -> Result<Self, ProfileError> {
        Ok(Self(
            resolve(flag, env)?.map(|d| &*Box::leak(d.into_boxed_path())),
        ))
    }

    /// The directory, or `None` when off.
    pub fn dir(self) -> Option<&'static Path> {
        self.0
    }

    /// The explicit flag for the background process, or nothing when off.
    pub fn args(self) -> Vec<String> {
        self.0
            .map(|d| vec![FLAG.to_string(), d.to_string_lossy().into_owned()])
            .unwrap_or_default()
    }

    /// The setting naming `dir`, or off, for tests.
    #[cfg(test)]
    pub fn of(dir: Option<&Path>) -> Self {
        Self(dir.map(|d| &*Box::leak(d.to_path_buf().into_boxed_path())))
    }
}

/// What a rotator keeps between its reads and writes of the folder: the
/// record a cycle's ledger write leaves to write once the rotate lock is
/// released ([`stage`], [`flush`]), and the `skip:` lines last written for a
/// read and for a write, so each is written once per change ([`say_new`]).
#[derive(Debug, Default)]
pub struct Pending {
    record: Mutex<Option<(Option<String>, i64)>>,
    read_lines: Mutex<Vec<String>>,
    write_lines: Mutex<Vec<String>>,
}

/// The line a cycle writes when it decides again because the set of logins
/// live elsewhere changed during its usage reads ([`read_again`]).
pub const AGAIN: &str =
    "shared live: logins live elsewhere changed during the cycle's reads; decided again";

/// This rotator's record file name: a hash of its profile root and the name
/// of the host it runs on, so a restarted rotator finds its own record and
/// two rotators never write the same file.
pub fn own_file(root: &Path, host: &str) -> String {
    let mut h = Sha256::new();
    h.update(root.as_os_str().as_encoded_bytes());
    h.update([0]);
    h.update(host.as_bytes());
    let hex: String = h.finalize()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    format!("{hex}.{EXT}")
}

/// The host's name, read at run time; empty when it cannot be read.
pub(in crate::commands::profile::rotate) fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: `buf` is a valid, writable buffer of the length passed, and
    // gethostname writes at most that many bytes into it.
    let rc = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    if rc != 0 {
        return String::new();
    }
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// Writes `line` to the rotate log, or prints it in `--dry-run`, which
/// writes nothing.
fn say(ctx: &Ctx, line: &str) {
    if ctx.read_only {
        #[cfg(test)]
        PRINTED.with(|p| p.borrow_mut().push(line.to_string()));
        Sink::new(None, true, false).emit(0, line);
    } else {
        log_line(&ctx.rs, line);
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static LISTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The lines [`say`] printed in `--dry-run`, for tests.
    pub(in crate::commands::profile::rotate) static PRINTED: std::cell::RefCell<Vec<String>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Writes each of `lines` not in `last`, then keeps `lines` as `last`: a
/// `skip:` line is written once per change, not once a cycle.
fn say_new(ctx: &Ctx, last: &Mutex<Vec<String>>, lines: Vec<String>) {
    if let Ok(mut last) = last.lock() {
        for line in lines.iter().filter(|l| !last.contains(l)) {
            say(ctx, line);
        }
        *last = lines;
    }
}

/// When the watch starts: one line saying whether the record is on, and,
/// when it is, this rotator's record of the live login its ledger last
/// noted, so the other rotators see it before this one's first cycle ends.
pub fn start(ctx: &Ctx) {
    let Some(dir) = ctx.settings.shared_live.dir() else {
        say(ctx, "shared live: off");
        return;
    };
    let shown =
        crate::commands::profile::usage_cmd::sanitize_display(&dir.to_string_lossy(), false);
    say(ctx, &format!("shared live: on, folder {shown}"));
    // An unreadable ledger names no login: the record is left as it is.
    if let Ok(l) = ctx.rs.load_ledger() {
        record(ctx, l.and_then(|l| l.live).as_deref(), (ctx.now)());
    }
}

/// When a cycle's ledger record is written: keeps this rotator's live login
/// for [`flush`], which writes it once the rotate lock is released.
pub fn stage(ctx: &Ctx, live: Option<&str>, at: i64) {
    if let Ok(mut p) = ctx.shared_pending.record.lock() {
        *p = Some((live.map(str::to_string), at));
    }
}

/// Releases the rotate `lock`, then writes at once the record [`stage`]
/// kept (ruling B of round 11), before anything else the cycle does.
pub fn release<L>(ctx: &Ctx, lock: L) {
    drop(lock);
    flush(ctx);
}

/// Writes the record [`stage`] kept, if any, with the rotate lock released.
/// A later call with nothing kept does nothing.
pub fn flush(ctx: &Ctx) {
    let staged = (ctx.shared_pending.record.lock())
        .ok()
        .and_then(|mut p| p.take());
    if let Some((live, at)) = staged {
        record(ctx, live.as_deref(), at);
    }
}

/// Writes this rotator's live login, or removes its record when it knows
/// none. Does nothing when off or in `--dry-run`, and writes nothing, with
/// one line, when the host name cannot be read. A failure is logged and
/// changes nothing else.
pub fn record(ctx: &Ctx, live: Option<&str>, at: i64) {
    let Some(dir) = ctx.settings.shared_live.dir().filter(|_| !ctx.read_only) else {
        return;
    };
    let host = host_name();
    let line = if host.is_empty() {
        Some("skip: shared live record not written (host name unreadable)".to_string())
    } else {
        let written = write(dir, &own_file(ctx.store.root(), &host), live, at);
        written
            .err()
            .map(|e| format!("skip: shared live record not written ({e})"))
    };
    say_new(
        ctx,
        &ctx.shared_pending.write_lines,
        line.into_iter().collect(),
    );
}

/// Writes `live` to `dir/file` by a temporary file and a rename, or removes
/// `dir/file` when `live` is `None`.
pub fn write(dir: &Path, file: &str, live: Option<&str>, at: i64) -> std::io::Result<()> {
    let path = dir.join(file);
    let Some(live) = live else {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let body = serde_json::json!({"version": VERSION, "live": live, "at": at}).to_string();
    let tmp = dir.join(format!(".{file}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, body)?;
    std::fs::rename(&tmp, &path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// Before a cycle's usage reads, and for a swap before its confirming read: the
/// logins the other rotators record as live, with one `skip:` line for each
/// record set aside, written once per change. Empty when off.
pub fn read(ctx: &Ctx) -> BTreeSet<ProfileName> {
    let Some(dir) = ctx.settings.shared_live.dir() else {
        return BTreeSet::new();
    };
    let (live, skips) = read_dir(dir, &own_file(ctx.store.root(), &host_name()));
    let lines = skips.iter().map(|(name, why)| skip_line(name, why));
    say_new(ctx, &ctx.shared_pending.read_lines, lines.collect());
    live
}

/// Why a record, or the whole folder, was set aside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// The folder cannot be listed.
    NotListed(String),
    /// A folder entry errors.
    Entry(String),
    /// The type of a record's entry cannot be read.
    Type(String),
    /// The file cannot be opened or read.
    NotOpened(String),
    NotUtf8,
    TooLong,
    NotJson,
    /// Its `version` is not this rotator's.
    Version,
    /// Its `live` is not a valid profile name.
    Profile,
}

/// The `skip:` line for the record, or folder, `name` set aside for `why`.
pub fn skip_line(name: &str, why: &Skip) -> String {
    let why = match why {
        Skip::NotListed(e) => format!("folder cannot be listed: {e}"),
        Skip::Entry(e) => format!("folder entry errors: {e}"),
        Skip::Type(e) => format!("entry type cannot be read: {e}"),
        Skip::NotOpened(e) => format!("cannot be opened: {e}"),
        Skip::NotUtf8 => "not UTF-8".to_string(),
        Skip::TooLong => format!("longer than {MAX_BYTES} bytes"),
        Skip::NotJson => "not JSON".to_string(),
        Skip::Version => format!("not version {VERSION}"),
        Skip::Profile => "no valid profile name".to_string(),
    };
    let shown = crate::commands::profile::usage_cmd::sanitize_display(name, false);
    format!("skip: shared live record {shown} set aside ({why}); not live elsewhere")
}

/// The `live` of every record in `dir` but `own`, and each record set aside
/// with the reason. A file whose name starts with a dot (a writer's
/// temporary file) or does not end in `.json`, and an entry that is not a
/// file, is not a record. A record's entry whose type cannot be read is set
/// aside with its own reason.
pub fn read_dir(dir: &Path, own: &str) -> (BTreeSet<ProfileName>, Vec<(String, Skip)>) {
    #[cfg(test)]
    LISTED.set(true);
    let (mut live, mut skips) = (BTreeSet::new(), Vec::new());
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            let folder = dir.display().to_string();
            return (live, vec![(folder, Skip::NotListed(e.to_string()))]);
        }
    };
    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                skips.push((dir.display().to_string(), Skip::Entry(e.to_string())));
                continue;
            }
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        let record = name != own && !name.starts_with('.') && name.ends_with(".json");
        if !record {
            continue;
        }
        match entry.file_type() {
            Ok(t) if t.is_file() => {}
            Ok(_) => continue,
            Err(e) => {
                skips.push((name, Skip::Type(e.to_string())));
                continue;
            }
        }
        match live_of(&entry.path()) {
            Ok(n) => {
                live.insert(n);
            }
            Err(why) => skips.push((name, why)),
        }
    }
    (live, skips)
}

/// The valid profile name a record at `path` holds as live, or why it is set
/// aside. The record's `at` is not read: a record stands until its file is
/// removed, so a crashed or moved rotator's file keeps demoting its login
/// (documented in the how-to; expiry is issue #3858).
fn live_of(path: &Path) -> Result<ProfileName, Skip> {
    let mut bytes = Vec::new();
    let f = std::fs::File::open(path).map_err(|e| Skip::NotOpened(e.to_string()))?;
    f.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| Skip::NotOpened(e.to_string()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(Skip::TooLong);
    }
    let text = String::from_utf8(bytes).map_err(|_| Skip::NotUtf8)?;
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|_| Skip::NotJson)?;
    if v.get("version").and_then(serde_json::Value::as_u64) != Some(VERSION) {
        return Err(Skip::Version);
    }
    let live = v.get("live").and_then(serde_json::Value::as_str);
    live.and_then(|l| ProfileName::parse(l).ok())
        .ok_or(Skip::Profile)
}

impl Measured {
    /// Marks this candidate as live in another rotator when `elsewhere`
    /// names it.
    pub fn elsewhere(mut self, elsewhere: &BTreeSet<ProfileName>) -> Self {
        self.live_elsewhere = elsewhere.contains(&self.name);
        self
    }
}

/// Ruling B of round 11: the folder read again before the confirming read.
#[path = "shared_live_again.rs"]
mod again_read;
pub use again_read::read_again;
