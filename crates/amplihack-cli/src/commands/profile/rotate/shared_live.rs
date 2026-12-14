//! Issue #3157: a shared record of each rotator's live login.
//!
//! Rotators on several hosts may serve the same set of logins. Two hosts on
//! one login spend it about twice as fast, so a rotator that knows where the
//! others are live ranks those logins after any otherwise equal candidate
//! (`target::order`). It never excludes them: a login live elsewhere is still
//! chosen when it is the only or the best candidate.
//!
//! The setting is `--shared-live-dir DIR`, then `AMPLIHACK_ROTATE_SHARED_LIVE_DIR`
//! (empty counts as unset), then off. Off, nothing is read or written. On,
//! each rotator writes one file in DIR after each cycle's ledger record, named
//! by a stable id of its profile root and the host it runs on, holding
//! `{"version":1,"live":"<profile>","at":<epoch>}`. Once a cycle, before it
//! decides, it lists DIR, skips its own file and takes each other file's
//! `live`. A missing or unreadable directory, an unreadable file and malformed
//! content all count as "not live elsewhere". A failed write is logged and
//! never stops rotation. `--dry-run` writes nothing.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::daemon::log_line;
use crate::commands::profile::rotate::decide::Measured;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The flag and its variable.
pub const FLAG: &str = "--shared-live-dir";
pub const VAR: &str = "AMPLIHACK_ROTATE_SHARED_LIVE_DIR";
/// The record format this rotator writes and reads.
const VERSION: u64 = 1;
/// The most bytes read of one record; a longer file is malformed.
const MAX_BYTES: u64 = 4096;
const EXT: &str = "json";

/// The directory this process resolved from its command line, set once by
/// `profile rotate` before any cycle. A [`Ctx`] takes it when built, and the
/// background `watch` gets it as an explicit flag ([`args`]).
static CONFIGURED: OnceLock<Option<PathBuf>> = OnceLock::new();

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

/// `profile rotate`: resolves the setting of a cycle, `start` or `watch`
/// and records it for this process. Other subcommands leave it off, so a
/// bad variable never stops `stop` or `status`.
pub fn from_args(
    args: &crate::commands::profile::rotate::RotateArgs,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<(), ProfileError> {
    use crate::commands::profile::rotate::RotateAction::{Start, Watch};
    let tune = match &args.action {
        None => &args.tune,
        Some(Start(w) | Watch(w)) => &w.tune,
        Some(_) => {
            configure(None);
            return Ok(());
        }
    };
    configure(resolve(tune.shared_live_dir.as_deref(), env)?);
    Ok(())
}

/// Records the resolved directory for this process; the first call wins.
pub fn configure(dir: Option<PathBuf>) {
    let _ = CONFIGURED.set(dir);
}

/// The directory [`configure`] recorded, if any.
pub fn configured() -> Option<PathBuf> {
    CONFIGURED.get().cloned().flatten()
}

/// The explicit flag for the background process, or nothing when off.
pub fn args(dir: Option<&Path>) -> Vec<String> {
    dir.map(|d| vec![FLAG.to_string(), d.to_string_lossy().into_owned()])
        .unwrap_or_default()
}

/// [`args`] for the directory this process recorded: what `start` passes
/// to the background `watch`, which gets no `AMPLIHACK_ROTATE_*` variable.
pub fn spawn_args() -> Vec<String> {
    args(configured().as_deref())
}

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

/// The file name of the rotator of `ctx`.
fn own(ctx: &Ctx) -> String {
    own_file(ctx.store.root(), &host_name())
}

/// After a cycle's ledger record: writes this rotator's live login, or
/// removes its record when it knows none. Does nothing when off or in
/// `--dry-run`. A failure is logged and changes nothing else.
pub fn record(ctx: &Ctx, live: Option<&str>, at: i64) {
    let Some(dir) = ctx.shared_live.as_deref().filter(|_| !ctx.read_only) else {
        return;
    };
    if let Err(e) = write(dir, &own(ctx), live, at) {
        let line = format!("skip: shared live record not written ({e})");
        log_line(&ctx.rs, &line);
    }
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

/// Once a cycle, before it decides: the logins the other rotators record as
/// live. Empty when off.
pub fn read(ctx: &Ctx) -> BTreeSet<ProfileName> {
    ctx.shared_live
        .as_deref()
        .map(|dir| read_dir(dir, &own(ctx)))
        .unwrap_or_default()
}

/// The `live` of every record in `dir` but `own`. Anything that cannot be
/// read or parsed is left out.
pub fn read_dir(dir: &Path, own: &str) -> BTreeSet<ProfileName> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .map(|e| e.path())
        .filter(|p| {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
            name.is_some_and(|n| n != own && !n.starts_with('.') && n.ends_with(".json"))
        })
        .filter_map(|p| live_of(&p))
        .collect()
}

/// The valid profile name a record at `path` holds as live, if any. The
/// record's `at` is not read: a record stands until its file is removed, so
/// a crashed or moved rotator's file keeps demoting its login in ties
/// (documented in the how-to; expiry is issue #3858).
fn live_of(path: &Path) -> Option<ProfileName> {
    let mut text = String::new();
    let f = std::fs::File::open(path).ok()?;
    f.take(MAX_BYTES + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > MAX_BYTES {
        return None;
    }
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    if v.get("version")?.as_u64()? != VERSION {
        return None;
    }
    ProfileName::parse(v.get("live")?.as_str()?).ok()
}

impl Measured {
    /// Marks this candidate as live in another rotator when `elsewhere`
    /// names it.
    pub fn elsewhere(mut self, elsewhere: &BTreeSet<ProfileName>) -> Self {
        self.live_elsewhere = elsewhere.contains(&self.name);
        self
    }
}
