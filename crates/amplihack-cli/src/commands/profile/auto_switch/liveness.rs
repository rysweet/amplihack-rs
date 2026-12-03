//! Which profile directories a running process is using, from
//! `/proc/<pid>/environ`. A directory is live when a process of the same user,
//! other than this one and not a zombie, has `CLAUDE_CONFIG_DIR` resolving to
//! it and is a session of that profile. Only processes with this process's
//! real user ID are read.
//!
//! Issue #3495: the variable alone is no evidence. A shell, a tmux server or
//! an orphaned helper keeps it for as long as it lives. A readable process
//! counts only when it is a Claude or amplihack executable, by the test
//! `unreadable::claude_executable` applies to an unreadable one, or when the
//! profile holds Claude Code's `sessions/<pid>.json` for it
//! (`unreadable::session_file_names`). The host's view records, for each
//! live profile, the process that made it live ([`Counter`]). Probe children
//! and recognised profile command helpers do not count as sessions.
//!
//! Issue #2820: the decision is per profile, on what is known. A process
//! whose environment cannot be read is judged by `unreadable::judge` from its
//! command line and `status` name: a Claude or amplihack executable makes
//! doubtful, and so live, only the profiles its arguments name or that hold
//! Claude Code's `sessions/<pid>.json` for it, and any other is no evidence.
//! One tied to no profile protects none; `unreadable.rs` says why that is
//! the remaining gap. One unreadable process never makes every profile live;
//! only a process table that cannot be used at all does
//! ([`Liveness::Unsupported`]). Every unreadable process the scan noted is
//! kept in [`Liveness::Partial`] so the rotate log can name it.
//!
//! The decisions that depend on this take a [`SessionView`] (issue #2935),
//! so a test of a decision supplies the answer and reads no process table.
//! [`HostSessions`] is the host's view. A system with no `/proc` has none,
//! and its answer is [`Liveness::Unsupported`].

use super::fsx;
use super::unreadable::{self, Unreadable, Verdict};
use crate::commands::profile::name::ProfileName;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const MAX_ENVIRON: u64 = 16 * 1024 * 1024;
const MAX_SMALL: u64 = 64 * 1024;
const KEY: &[u8] = b"CLAUDE_CONFIG_DIR=";

/// Issue #3495: the host's view answers [`Liveness::Seen`] or
/// [`Liveness::Unsupported`]. `Known` and `Partial` are the answers of a view
/// that does not record which process counted: a stand-in view in a test
/// (`FakeSessions`, a function set as `rotate`'s `Ctx::scan`) or the test-only `scan`.
/// Every reader treats them as it treats `Seen`, so outside tests the
/// compiler sees them only matched, never built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Liveness {
    /// Profile names with a live process.
    #[cfg_attr(not(test), allow(dead_code))]
    Known(BTreeSet<String>),
    /// Issue #2820: as `Known`, after some processes' environments could
    /// not be read. `live` holds the names readable processes gave and the
    /// names unreadable Claude or amplihack executables were tied to by
    /// their arguments or session files (doubtful counts as live).
    /// `unreadable` is every unreadable process the scan noted, in pid
    /// order, and is never empty. It is for the log only and never changes
    /// a decision.
    #[cfg_attr(not(test), allow(dead_code))]
    Partial {
        live: BTreeSet<String>,
        unreadable: Vec<Unreadable>,
    },
    /// Issue #3495: as `Known` or `Partial`, with the process that made
    /// each live profile live. Only the host's view ([`HostSessions`])
    /// gives it; `unreadable` may be empty here.
    Seen {
        live: BTreeSet<String>,
        /// For each profile a readable process made live, the one with the
        /// lowest pid that did.
        counted: BTreeMap<String, Counter>,
        unreadable: Vec<Unreadable>,
    },
    /// `/proc` cannot be used here.
    Unsupported,
}

/// Issue #3495: the readable process that made a profile live.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Counter {
    pub pid: u32,
    /// The basename of `argv[0]`, or the `status` name when there is none.
    pub exe: String,
}

impl Liveness {
    pub fn is_live(&self, name: &ProfileName) -> bool {
        match self {
            Self::Known(set) | Self::Partial { live: set, .. } | Self::Seen { live: set, .. } => {
                set.contains(name.as_str())
            }
            Self::Unsupported => true,
        }
    }

    /// The unreadable processes the scan noted, in pid order; empty unless
    /// [`Liveness::Partial`] or [`Liveness::Seen`].
    pub fn unreadable(&self) -> &[Unreadable] {
        match self {
            Self::Partial { unreadable, .. } | Self::Seen { unreadable, .. } => unreadable,
            Self::Known(_) | Self::Unsupported => &[],
        }
    }

    /// Issue #3495: the process that made each live profile live, when the
    /// view recorded it ([`Liveness::Seen`]).
    pub fn counted(&self) -> Option<&BTreeMap<String, Counter>> {
        match self {
            Self::Seen { counted, .. } => Some(counted),
            _ => None,
        }
    }

    pub fn supported(&self) -> bool {
        !matches!(self, Self::Unsupported)
    }
}

/// The view of running sessions: which profiles under a profile root a
/// running process is using. One question, so that the code that decides
/// what to move never reads a process table itself.
pub trait SessionView {
    fn liveness(&self, root: &Path) -> Liveness;
}

/// A function is a view. `rotate`'s cycle context holds one (`Ctx::scan`),
/// and a test sets it to a function that returns a table the test wrote.
impl SessionView for fn(&Path) -> Liveness {
    fn liveness(&self, root: &Path) -> Liveness {
        self(root)
    }
}

/// The host's view: the process table [`readable_table`] names. That is
/// `/proc` on Linux. A system without `/proc` has no table and the answer is
/// `Unsupported`, unless a test supplied a synthetic table through the
/// process-table seam, which is the only way a test that starts the binary
/// can supply one.
///
/// [`readable_table`]: crate::commands::agent::procfs::readable_table
pub struct HostSessions;

impl SessionView for HostSessions {
    fn liveness(&self, root: &Path) -> Liveness {
        // SAFETY: getuid has no preconditions.
        let uid = unsafe { libc::getuid() };
        seen_in(
            crate::commands::agent::procfs::readable_table().as_deref(),
            root,
            std::process::id(),
            uid,
        )
    }
}

/// The pure part of [`HostSessions`]: the sessions under `root` that the
/// process table `table` shows. With no table, sessions cannot be seen.
pub(super) fn seen_in(table: Option<&Path>, root: &Path, self_pid: u32, uid: u32) -> Liveness {
    let Some(table) = table else {
        return Liveness::Unsupported;
    };
    match root.canonicalize() {
        Ok(root) => scan_counted(table, &root, self_pid, uid),
        Err(_) => Liveness::Unsupported,
    }
}

/// A view a test holds in memory: the answer it was built with, whatever
/// the root.
#[cfg(test)]
pub struct FakeSessions(pub Liveness);

#[cfg(test)]
impl FakeSessions {
    /// Sessions can be seen, and exactly `names` have one.
    pub fn running(names: &[&str]) -> Self {
        Self(Liveness::Known(
            names.iter().map(|n| (*n).to_string()).collect(),
        ))
    }

    /// The answer of a system where sessions cannot be seen.
    pub fn unseen() -> Self {
        Self(Liveness::Unsupported)
    }
}

#[cfg(test)]
impl SessionView for FakeSessions {
    fn liveness(&self, _root: &Path) -> Liveness {
        self.0.clone()
    }
}

/// [`HostSessions`] for `root`, for a caller that holds no view of its own.
pub fn scan_system(root: &Path) -> Liveness {
    HostSessions.liveness(root)
}

/// `root` must be canonical. [`scan_counted`] without the record of which
/// process counted: `Known`, `Partial` or `Unsupported`.
#[cfg(test)]
pub fn scan(proc_root: &Path, root: &Path, self_pid: u32, uid: u32) -> Liveness {
    match scan_counted(proc_root, root, self_pid, uid) {
        Liveness::Seen {
            live, unreadable, ..
        } if unreadable.is_empty() => Liveness::Known(live),
        Liveness::Seen {
            live, unreadable, ..
        } => Liveness::Partial { live, unreadable },
        other => other,
    }
}

/// The scan, as [`Liveness::Seen`] or `Unsupported`. `root` must be
/// canonical.
pub fn scan_counted(proc_root: &Path, root: &Path, self_pid: u32, uid: u32) -> Liveness {
    if !matches!(
        fsx::read_bounded_nofollow(&proc_root.join("self/environ"), MAX_ENVIRON),
        Ok(Some(_))
    ) {
        return Liveness::Unsupported;
    }
    let Ok(entries) = std::fs::read_dir(proc_root) else {
        return Liveness::Unsupported;
    };
    let mut live = BTreeSet::new();
    let mut counted: BTreeMap<String, Counter> = BTreeMap::new();
    let mut noted: Vec<Unreadable> = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let dir = entry.path();
        let Some((state, owner, comm)) = status(&dir) else {
            continue; // gone
        };
        if owner != uid || state == 'Z' {
            continue;
        }
        let environ = match fsx::read_bounded_nofollow(&dir.join("environ"), MAX_ENVIRON) {
            Ok(Some((raw, _))) => raw,
            Ok(None) => continue, // exited
            Err(_) => {
                // Not dumpable, changed credentials, or over the bound.
                if let Some(u) = unreadable::judge(&dir, pid, &comm, root) {
                    if let Verdict::Counted(names) = &u.verdict {
                        live.extend(names.iter().cloned());
                    }
                    noted.push(u);
                }
                continue;
            }
        };
        let Some(name) = environ
            .split(|&b| b == 0)
            .find_map(|e| e.strip_prefix(KEY))
            .and_then(|value| resolve(&dir, value, root))
        else {
            continue;
        };
        let probe = environ.split(|&b| b == 0).any(|e| {
            e.strip_prefix(crate::commands::profile::probe_sandbox::PROBE_CHILD_ENV.as_bytes())
                == Some(b"=1")
        });
        drop(environ);
        // Issue #3601: a probe child is not a session. The rotator's own
        // reads and `profile usage` start one on a login they read, and a
        // read can outlast a cycle, so counting it could keep a credit login
        // out of the next cycle. A probe child ends, or its process
        // group is killed, by the probe deadline. A swap declines while a
        // refresh lock exists in its target folder and takes that lock for
        // the exchange, so no refresh runs during the exchange itself. A
        // probe child still running after the exchange could refresh the
        // moved login until its deadline; a session could do so for hours.
        if probe {
            continue;
        }
        // Issue #3495: the variable alone is no evidence.
        let argv = unreadable::argv(&dir);
        if unreadable::command_helper(&comm, &argv) {
            continue;
        }
        if !unreadable::claude_executable(&comm, &argv)
            && !unreadable::session_file_names(pid, root, &name)
        {
            continue;
        }
        let counter = Counter {
            pid,
            exe: unreadable::exe(&comm, &argv),
        };
        live.insert(name.clone());
        counted
            .entry(name)
            .and_modify(|c| {
                if pid < c.pid {
                    *c = counter.clone();
                }
            })
            .or_insert(counter);
    }
    noted.sort_by_key(|u| u.pid);
    Liveness::Seen {
        live,
        counted,
        unreadable: noted,
    }
}

/// The `CLAUDE_CONFIG_DIR` of every process of `uid` other than `self_pid`
/// that is not a zombie, for the session archive's live check (issue #1746).
/// A relative value is taken from the process's working directory.
/// Only the value is kept. Fails closed: an unreadable `proc_root`, or a
/// Claude or amplihack executable (`unreadable::claude_executable`, judged
/// by its `status` name and `argv[0]`, never by other text in its command
/// line) whose environment or working directory cannot be read, is an
/// error. The archive cannot tell which directory such a process uses, and
/// the cost is one deferred archive. Other unreadable processes (such as a
/// non-dumpable `ssh-agent` or `tailscaled`) and processes that exited are
/// skipped.
pub(crate) fn claude_config_dirs(
    proc_root: &Path,
    self_pid: u32,
    uid: u32,
) -> std::io::Result<Vec<PathBuf>> {
    use std::os::unix::ffi::OsStrExt;
    let entries = std::fs::read_dir(proc_root)?;
    let mut dirs = Vec::new();
    for entry in entries.flatten() {
        let Some(pid) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        let dir = entry.path();
        if pid == self_pid {
            continue;
        }
        let comm = match status(&dir) {
            Some((state, owner, comm)) if owner == uid && state != 'Z' => comm,
            _ => continue,
        };
        let environ = match fsx::read_bounded_nofollow(&dir.join("environ"), MAX_ENVIRON) {
            Ok(Some((raw, _))) => raw,
            Ok(None) => continue, // exited
            Err(e) if unreadable::claude_executable(&comm, &unreadable::argv(&dir)) => {
                return Err(e);
            }
            Err(_) => continue,
        };
        let value = environ
            .split(|&b| b == 0)
            .find_map(|e| e.strip_prefix(KEY))
            .filter(|v| !v.is_empty())
            .map(|v| PathBuf::from(std::ffi::OsStr::from_bytes(v)));
        drop(environ);
        match value {
            Some(p) if p.is_absolute() => dirs.push(p),
            Some(p) => match std::fs::read_link(dir.join("cwd")) {
                Ok(cwd) => dirs.push(cwd.join(p)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // exited
                Err(e) => return Err(e),
            },
            None => {}
        }
    }
    Ok(dirs)
}

/// `(state letter, real uid, name)` from `/proc/<pid>/status`. The name is
/// the `Name:` field (the kernel's `comm`), empty when there is none.
fn status(dir: &Path) -> Option<(char, u32, String)> {
    let (raw, _) = fsx::read_bounded_nofollow(&dir.join("status"), MAX_SMALL).ok()??;
    let text = String::from_utf8_lossy(&raw);
    let mut state = None;
    let mut uid = None;
    let mut name = String::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Name:") {
            name = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("State:") {
            state = v.trim().chars().next();
        } else if let Some(v) = line.strip_prefix("Uid:") {
            uid = v.split_whitespace().next().and_then(|u| u.parse().ok());
        }
    }
    Some((state?, uid?, name))
}

/// The profile name `value` points at, if it is a directory under `root`.
/// A path that cannot be resolved falls back to its last component.
fn resolve(dir: &Path, value: &[u8], root: &Path) -> Option<String> {
    use std::os::unix::ffi::OsStrExt;
    let path = Path::new(std::ffi::OsStr::from_bytes(value));
    let path: PathBuf = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::fs::read_link(dir.join("cwd")).ok()?.join(path)
    };
    match path.canonicalize() {
        Ok(canonical) => {
            if canonical.parent() != Some(root) {
                return None;
            }
            canonical.file_name()?.to_str().map(str::to_string)
        }
        // fail-safe: unresolvable → treated as live. A wrong name here can
        // only keep a directory counted as live, which blocks a swap.
        Err(_) => path.file_name()?.to_str().map(str::to_string),
    }
}
