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
//! The rotator's cycles run it, and so does `profile usage --sign-in-ends`
//! for a login with no cache entry for its login file. Without that flag `profile
//! usage`, and `profile rotate status` always, read only the cache
//! ([`Claude::CacheOnly`]) and start no `claude`.
//!
//! The result is kept in `<root>/.auto-switch.d/rotate/sign-in-end.json`
//! against a marker of the login file (path, device, inode, size and
//! modification time), so `claude` runs at most once for each change of
//! that file. An answer with no `loginExpiresAt` is kept as unknown, since
//! `claude` gave it. A run that gave no answer (a timeout, a failed exit, a
//! `claude` that could not be found or a command that could not be built)
//! is not kept, so the next cycle, or the next `profile usage
//! --sign-in-ends`, runs it once more: a parked login's file does not
//! change, and keeping the failure would leave its end time unknown until it
//! is next moved live or signed in again. There is no timer; a failure costs
//! at most one run for each cycle. The file contains times and file
//! metadata only, never a token.

use super::name::ProfileName;
use super::run;
use super::store::ProfileStore;
use crate::binary_finder::BinaryInfo;
use amplihack_utils::secure_files::{
    ensure_private_dir, euid, read_bounded_nofollow, writable_by_others, write_private_atomic,
};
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
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    #[serde(default)]
    entries: BTreeMap<String, Entry>,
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
            entries: load(&cache_path(store.root())),
            changed: BTreeMap::new(),
        }
    }

    /// The cached answer for `name`'s login at `place`: `Some(None)` when
    /// there is no login file (nothing runs then) or, in
    /// [`Claude::CacheOnly`], when nothing matches; `None` when `claude`
    /// must run.
    fn cached(&self, name: &ProfileName, place: Place) -> Option<Option<i64>> {
        let Some(marker) = Marker::of(&login_file(self.store, self.home, name, place)) else {
            return Some(None);
        };
        let key = name.as_str();
        match self.changed.get(key).or_else(|| self.entries.get(key)) {
            Some(e) if e.marker == marker => Some(e.end),
            _ if self.claude == Claude::CacheOnly => Some(None),
            _ => None,
        }
    }

    /// Keeps a result `claude` gave, to be saved.
    fn keep(&mut self, name: &ProfileName, marker: Option<Marker>, end: Option<i64>) {
        if let Some(marker) = marker {
            self.changed
                .insert(name.as_str().to_string(), Entry { marker, end });
        }
    }

    /// The end time of `name`'s login at `place`. `None` when there is no
    /// login file, when the cached result for this file is unknown, or when
    /// `claude` gives none. Runs `claude` only when the file's marker is not
    /// the cached one, and never in [`Claude::CacheOnly`].
    pub(crate) fn end(&mut self, name: &ProfileName, place: Place) -> Option<i64> {
        if let Some(end) = self.cached(name, place) {
            return end;
        }
        let (marker, end) = read_with(
            &self.claude,
            self.store,
            self.home,
            name,
            place,
            self.timeout,
        );
        self.keep(name, marker, end);
        end
    }

    /// Writes the results this reader took, over the newest cache, keeping
    /// only the entries of profiles in the store. Nothing is written when
    /// nothing was taken. A failure is ignored: it costs one more run later.
    pub(crate) fn save(self) {
        if self.changed.is_empty() {
            return;
        }
        let path = cache_path(self.store.root());
        let mut entries = load(&path);
        entries.extend(self.changed);
        let names = self.store.list().unwrap_or_default();
        entries.retain(|k, _| names.iter().any(|n| n == k));
        while entries.len() > MAX_ENTRIES {
            entries.pop_last();
        }
        let file = CacheFile {
            version: VERSION,
            entries,
        };
        let Ok(bytes) = serde_json::to_vec_pretty(&file) else {
            return;
        };
        let Some(dir) = path.parent() else {
            return;
        };
        if dir.parent().is_some_and(|p| ensure_private_dir(p).is_ok())
            && ensure_private_dir(dir).is_ok()
        {
            let _ = write_private_atomic(dir, CACHE_FILE, &bytes);
        }
    }
}

/// The end time of each login in `logins`, in order, through the cache,
/// which is saved once at the end. A cache entry is used at once; for each
/// login with no cache entry for its login file, `claude` runs in a worker, at most
/// `parallel` at once, so a cycle or `profile usage` waits about one probe
/// timeout for each `parallel` such logins, not one for each login.
pub(crate) fn read_all(
    store: &ProfileStore,
    home: &Path,
    claude: &Claude,
    logins: &[(ProfileName, Place)],
    parallel: usize,
) -> Vec<Option<i64>> {
    let wait = timeout();
    let reader = Mutex::new(Reader::new(store, home, claude.clone(), wait));
    let ends = super::usage_cmd::pooled(logins.len(), parallel, |k| {
        let (name, place) = &logins[k];
        let cached = reader
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cached(name, *place);
        if let Some(end) = cached {
            return end;
        }
        let (marker, end) = read_with(claude, store, home, name, *place, wait);
        let mut r = reader.lock().unwrap_or_else(PoisonError::into_inner);
        r.keep(name, marker, end);
        end
    });
    reader
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner)
        .save();
    ends
}

fn read_with(
    claude: &Claude,
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
    place: Place,
    timeout: Duration,
) -> (Option<Marker>, Option<i64>) {
    // The file may change while `claude` runs; the result is kept against
    // the marker taken before, so a change runs it again.
    let Some(marker) = Marker::of(&login_file(store, home, name, place)) else {
        return (None, None);
    };
    let binary = match claude {
        Claude::CacheOnly => return (None, None),
        Claude::Host => match run::resolve_claude_binary() {
            Ok(b) => b.path,
            // Not kept: a `claude` installed later is used at once.
            Err(_) => {
                unknown(name, "claude could not be found");
                return (None, None);
            }
        },
        Claude::At(p) => p.clone(),
    };
    let binary = BinaryInfo {
        name: "claude".into(),
        path: binary,
        version: None,
    };
    let args = ARGS.map(String::from);
    let cmd = match place {
        Place::Parked => run::build_profile_command(&binary, store, name, &args),
        Place::Live => run::build_default_dir_command(&binary, store, name, &args),
    };
    // Not kept: no answer came, so the next cycle builds it again.
    let Ok(mut cmd) = cmd else {
        unknown(name, "the claude auth status command could not be built");
        return (None, None);
    };
    for var in super::usage_cmd::ENV_CREDENTIAL_VARS {
        cmd.env_remove(var);
    }
    // The cause only, never the output.
    let Some(out) = super::usage_cmd::run_for_output(cmd, home, timeout) else {
        // Not kept: a timeout or a failed exit gave no answer, and a parked
        // login's file does not change, so keeping it would leave the end
        // time unknown until the login is moved live or signed in again.
        // The next cycle runs it once more.
        unknown(name, "claude auth status failed or timed out");
        return (None, None);
    };
    let end = parse_end(&out);
    // Kept as unknown until the login file changes: `claude` answered.
    if end.is_none() {
        unknown(name, "claude auth status gave no loginExpiresAt");
    }
    (Some(marker), end)
}

/// The stderr line that gives why `name`'s end time is unknown: the cause
/// only, never any output of `claude`.
fn unknown(name: &ProfileName, cause: &str) {
    eprintln!("sign-in end time of profile {name} unknown: {cause}");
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
