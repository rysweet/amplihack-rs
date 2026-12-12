//! Issue #3750: each Claude login's sign-in end time, the time
//! `claude auth status` reports as `loginExpiresAt`.
//!
//! The stored login (`claudeAiOauth` in `.credentials.json`) has no field
//! for it: its `expiresAt` is the access token's expiry, which a refresh
//! moves, so it is never used. The time is read from `claude auth status`,
//! run for the profile's folder (or with `CLAUDE_CONFIG_DIR` removed for the
//! login live in `~/.claude`), with no other argument, under the probe
//! sandbox and the probe timeout, and without the credential variables.
//! Only `loginExpiresAt` is read from its output.
//!
//! The rotator's cycles run it, and so does `profile usage --sign-in-ends`.
//! Without that flag `profile usage`, and `profile rotate status` always,
//! read only the cache ([`Claude::CacheOnly`]) and start no `claude`.
//!
//! The result is kept in `<root>/.auto-switch.d/rotate/sign-in-end.json`
//! against a marker of the login file (path, device, inode, size and
//! modification time), so a cycle runs `claude` at most once for each
//! change of that file. A run that gave no end time is kept as unknown
//! with its [`Cause`], which is logged once, when the run gives it, and
//! shown beside `unknown`; no cycle runs it again. Issue #3790: an entry
//! whose end time has passed, and that was read before that end, is run
//! once more (not in [`Claude::CacheOnly`]): a later end replaces it, and a
//! run that gives no end time keeps the end it had together with that run's
//! cause, shown beside the end as `(read again: <cause>)`. There is no timer, poll
//! or retry. A person retries with `profile usage --sign-in-ends`
//! ([`read_all`] with `again`), which runs `claude` once more for each
//! login whose kept result has no end time; a changed login file is read
//! again as well. The file contains times, causes and file metadata only,
//! never a token.

mod run;

use super::name::ProfileName;
use super::store::ProfileStore;
use amplihack_utils::secure_files::{
    ensure_private_dir, euid, read_bounded_nofollow, writable_by_others, write_private_atomic,
};
pub(crate) use run::Cause;
use run::{Read, read_with};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

/// The cache file's name in the rotate state folder.
pub(crate) const CACHE_FILE: &str = "sign-in-end.json";
/// The login file in a profile folder and in `~/.claude`.
const CREDS: &str = ".credentials.json";
/// The largest cache file read.
const MAX_CACHE: u64 = 256 * 1024;
/// The most entries kept.
const MAX_ENTRIES: usize = 1024;
const VERSION: u32 = 1;
/// The arguments `claude` gets, and no others.
const ARGS: [&str; 2] = ["auth", "status"];
/// An integer below this is epoch seconds; at or above it, milliseconds.
const MS_FROM: i64 = 100_000_000_000;

/// What `unknown` reads as in every view.
pub(crate) const UNKNOWN: &str = "unknown";

/// Which login file a profile's login is in, and how `claude` is run for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Place {
    /// Parked in the profile's own folder: `CLAUDE_CONFIG_DIR` is that folder.
    Parked,
    /// Live in `~/.claude`: `CLAUDE_CONFIG_DIR` is removed.
    Live,
}

/// Which `claude` runs `auth status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Claude {
    /// None: only the cache is read, so `claude` never starts (`profile
    /// usage` without `--sign-in-ends`, `profile rotate status`, a dry run,
    /// and unit tests that set no stand-in).
    CacheOnly,
    /// The host's `claude`, as `profile login` finds it.
    Host,
    /// This binary (tests).
    #[cfg_attr(not(test), allow(dead_code))]
    At(PathBuf),
}

/// The login file's identity: a change to any part is a change of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Marker {
    path: String,
    dev: u64,
    ino: u64,
    size: u64,
    mtime_ns: i128,
}

impl Marker {
    /// The marker of the regular file at `path`; `None` when there is none.
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let m = std::fs::metadata(path).ok().filter(|m| m.is_file())?;
        Some(Self {
            path: path.to_string_lossy().into_owned(),
            dev: m.dev(),
            ino: m.ino(),
            size: m.size(),
            mtime_ns: i128::from(m.mtime()) * 1_000_000_000 + i128::from(m.mtime_nsec()),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    marker: Marker,
    /// Epoch seconds; `None` when it could not be read.
    end: Option<i64>,
    /// Why `end` is `None`; beside a passed `end`, why reading it again
    /// failed (issue #3790).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cause: Option<Cause>,
    /// Issue #3790: when `claude` gave this result, epoch seconds; `None`
    /// in a cache written before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    read_at: Option<i64>,
}

impl Entry {
    /// Issue #3790: the end time has passed at `now`, and this result was
    /// read before it passed, so `claude` runs once more for it.
    fn passed_unread(&self, now: i64) -> bool {
        self.end
            .is_some_and(|end| end <= now && self.read_at.is_none_or(|at| at < end))
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
}

/// A login's sign-in end time as read: the time, or why there is none.
/// Both `None` when nothing was read (no login file, or no cache entry for
/// it in [`Claude::CacheOnly`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SignInEnd {
    /// Epoch seconds.
    pub(crate) end: Option<i64>,
    /// Why `end` is `None`, when a run said; beside a passed `end`, why
    /// reading it again failed (issue #3790).
    pub(crate) cause: Option<Cause>,
}

impl SignInEnd {
    /// `2026-12-13T09:00:00Z`, `unknown`, `unknown (<cause>)`, or
    /// `2026-12-13T09:00:00Z (read again: <cause>)`.
    pub(crate) fn text(&self) -> String {
        shown(self.end, self.cause.map(Cause::text))
    }
}

/// `loginExpiresAt` from `claude auth status` output: an RFC 3339 time, or
/// an integer epoch, seconds below 10^11 and milliseconds otherwise. Any
/// other output, or a time at or before the epoch, is `None`.
pub(crate) fn parse_end(stdout: &str) -> Option<i64> {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).ok()?;
    let end = match v.get("loginExpiresAt")? {
        serde_json::Value::String(s) => chrono::DateTime::parse_from_rfc3339(s.trim())
            .ok()?
            .timestamp(),
        serde_json::Value::Number(n) => {
            let n = n.as_i64()?;
            if n >= MS_FROM { n / 1000 } else { n }
        }
        _ => return None,
    };
    (end > 0).then_some(end)
}

/// `2026-12-13T09:00:00Z`, or `unknown`.
pub(crate) fn utc(end: Option<i64>) -> String {
    end.and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map_or_else(
            || UNKNOWN.to_string(),
            |d| d.format("%Y-%m-%dT%H:%M:%SZ").to_string(),
        )
}

/// `2026-12-13T09:00:00Z`, `unknown`, or `unknown (<cause>)` when the
/// time is unknown for a known cause. Issue #3790: an end kept after a
/// failed read again of it shows `2026-12-13T09:00:00Z (read again:
/// <cause>)`, so the failure stays visible.
pub(crate) fn shown(end: Option<i64>, cause: Option<&str>) -> String {
    match (end, cause) {
        (None, Some(c)) => format!("{UNKNOWN} ({c})"),
        (Some(_), Some(c)) => format!("{} (read again: {c})", utc(end)),
        _ => utc(end),
    }
}

/// The login file `claude auth status` would read for `name` at `place`.
pub(crate) fn login_file(
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
    place: Place,
) -> PathBuf {
    match place {
        Place::Live => home.join(".claude").join(CREDS),
        Place::Parked => store.root().join(name.as_str()).join(CREDS),
    }
}

/// Reads sign-in end times through the cache. Build one, read each login,
/// then [`Reader::save`] once.
pub(crate) struct Reader<'a> {
    store: &'a ProfileStore,
    home: &'a Path,
    claude: Claude,
    timeout: Duration,
    /// Runs `claude` again for a kept result with no end time.
    again: bool,
    /// The time a passed end is judged by, epoch seconds (issue #3790).
    now: i64,
    entries: BTreeMap<String, Entry>,
    changed: BTreeMap<String, Entry>,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(
        store: &'a ProfileStore,
        home: &'a Path,
        claude: Claude,
        timeout: Duration,
    ) -> Self {
        Self {
            store,
            home,
            claude,
            timeout,
            again: false,
            now: chrono::Utc::now().timestamp(),
            entries: load(&cache_path(store.root())),
            changed: BTreeMap::new(),
        }
    }

    /// The cached result for `name`'s login at `place`: nothing read when
    /// there is no login file (nothing runs then) or, in
    /// [`Claude::CacheOnly`], when nothing matches; `None` when `claude`
    /// must run: no entry for the file as it is now, with `again` an entry
    /// with no end time, or an entry whose end passed after it was read.
    fn cached(&self, name: &ProfileName, place: Place) -> Option<SignInEnd> {
        let Some(marker) = Marker::of(&login_file(self.store, self.home, name, place)) else {
            return Some(SignInEnd::default());
        };
        let key = name.as_str();
        let runs = self.claude != Claude::CacheOnly;
        match self.changed.get(key).or_else(|| self.entries.get(key)) {
            Some(e)
                if e.marker == marker
                    && !(runs
                        && ((self.again && e.end.is_none()) || e.passed_unread(self.now))) =>
            {
                Some(SignInEnd {
                    end: e.end,
                    cause: e.cause,
                })
            }
            _ if !runs => Some(SignInEnd::default()),
            _ => None,
        }
    }

    /// Keeps a run's result, with its cause when it gave no end time, and
    /// returns what the caller uses. A run for the same login file that
    /// gives no end time keeps the end time it had (issue #3790: a passed
    /// end read again) and the run's cause beside it, so a failed re-read
    /// loses no end and still shows why it failed.
    fn keep(&mut self, name: &ProfileName, read: &Read) -> SignInEnd {
        let Some(marker) = read.marker.clone() else {
            return read.known();
        };
        let key = name.as_str();
        let had = self.changed.get(key).or_else(|| self.entries.get(key));
        let had = had.filter(|e| e.marker == marker).and_then(|e| e.end);
        let (end, cause) = match (read.end, had) {
            (None, Some(old)) => (Some(old), read.cause),
            _ => (read.end, read.cause),
        };
        let entry = Entry {
            marker,
            end,
            cause,
            read_at: Some(self.now),
        };
        self.changed.insert(key.to_string(), entry);
        SignInEnd { end, cause }
    }

    /// The end time of `name`'s login at `place`, or why there is none.
    /// Runs `claude` only when the file's marker is not the cached one, and
    /// never in [`Claude::CacheOnly`].
    pub(crate) fn end(&mut self, name: &ProfileName, place: Place) -> SignInEnd {
        if let Some(known) = self.cached(name, place) {
            return known;
        }
        let read = read_with(
            &self.claude,
            self.store,
            self.home,
            name,
            place,
            self.timeout,
        );
        self.keep(name, &read)
    }

    /// Writes the results this reader took, over the newest cache, keeping
    /// only the entries of profiles in the store; a store that cannot be
    /// listed drops no entry. Nothing is written when nothing was taken.
    ///
    /// A failure is returned as one line, `sign-in end cache not written:
    /// <path>: <error>`, for the caller to log. It stops nothing, but while
    /// the cache cannot be written each kept result lives only in this
    /// reader, so every later cycle runs `claude` again for each login and
    /// logs its failure again; the line says why.
    pub(crate) fn save(self) -> Result<(), String> {
        if self.changed.is_empty() {
            return Ok(());
        }
        let path = cache_path(self.store.root());
        let fail = |e: &dyn std::fmt::Display| {
            format!("sign-in end cache not written: {}: {e}", path.display())
        };
        let mut entries = load(&path);
        entries.extend(self.changed);
        if let Ok(names) = self.store.list() {
            entries.retain(|k, _| names.iter().any(|n| n == k));
        }
        while entries.len() > MAX_ENTRIES {
            entries.pop_last();
        }
        let file = CacheFile {
            version: VERSION,
            entries,
        };
        let bytes = serde_json::to_vec_pretty(&file).map_err(|e| fail(&e))?;
        let dir = path.parent().ok_or_else(|| fail(&"no parent folder"))?;
        if let Some(parent) = dir.parent() {
            ensure_private_dir(parent).map_err(|e| fail(&e))?;
        }
        ensure_private_dir(dir).map_err(|e| fail(&e))?;
        write_private_atomic(dir, CACHE_FILE, &bytes).map_err(|e| fail(&e))
    }
}

/// The end time of each login in `logins`, in order, through the cache,
/// which is saved once at the end. A cached result is used at once, and a
/// kept failure is not run again unless `again` is set (`profile usage
/// --sign-in-ends`), when each login whose kept result has no end time is
/// run once more. For each login with no cache entry for its login file as
/// it is now, `claude` runs in a worker, at most `parallel` at once, so a
/// call waits about one probe timeout for each `parallel` such logins, not
/// one for each login, and nothing for a login already read. The second
/// value is [`Reader::save`]'s failure line, for the caller to log. `now`
/// is the time a passed end is judged by (issue #3790): the rotator's clock
/// in a cycle, the wall clock elsewhere.
pub(crate) fn read_all(
    store: &ProfileStore,
    home: &Path,
    claude: &Claude,
    logins: &[(ProfileName, Place)],
    parallel: usize,
    again: bool,
    now: i64,
) -> (Vec<SignInEnd>, Option<String>) {
    let wait = timeout();
    let mut reader = Reader::new(store, home, claude.clone(), wait);
    reader.again = again;
    reader.now = now;
    let reader = Mutex::new(reader);
    let ends = super::usage_cmd::pooled(logins.len(), parallel, |k| {
        let (name, place) = &logins[k];
        let cached = reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cached(name, *place);
        if let Some(known) = cached {
            return known;
        }
        let read = read_with(claude, store, home, name, *place, wait);
        let mut r = reader.lock().unwrap_or_else(PoisonError::into_inner);
        r.keep(name, &read)
    });
    let unsaved = reader
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .save()
        .err();
    (ends, unsaved)
}

/// `<root>/.auto-switch.d/rotate/sign-in-end.json`.
pub(crate) fn cache_path(root: &Path) -> PathBuf {
    root.join(".auto-switch.d").join("rotate").join(CACHE_FILE)
}

/// The cached entries. A missing, damaged, oversized, linked or foreign
/// file is empty: it is a cache.
fn load(path: &Path) -> BTreeMap<String, Entry> {
    let Ok(Some((raw, m))) = read_bounded_nofollow(path, MAX_CACHE) else {
        return BTreeMap::new();
    };
    if m.uid() != euid() || writable_by_others(&m) {
        return BTreeMap::new();
    }
    match serde_json::from_slice::<CacheFile>(&raw) {
        Ok(f) if f.version == VERSION => f
            .entries
            .into_iter()
            .filter(|(k, _)| ProfileName::parse(k).is_ok())
            .collect(),
        _ => BTreeMap::new(),
    }
}

/// The probe timeout, as `profile usage` resolves it.
pub(crate) fn timeout() -> Duration {
    Duration::from_secs(super::probe_limits::timeout_from_env(None).0)
}
