//! The per-run folder `<work root>/runs/<run id>/` (issue #1808, D2, D3, D4, R3).
//!
//! It holds the run report `run.json`, the `owned-paths` list that helpers
//! append to, `cleanup-record.json` after a sweep removed something, and the
//! ephemeral `runtime/` folder that [`RuntimeGuard`] removes when the run ends.

use super::work_root::{WorkRoot, create_private_dir_all};
use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

pub(crate) const RUN_JSON: &str = "run.json";
pub(crate) const OWNED_PATHS: &str = "owned-paths";
pub(crate) const CLEANUP_RECORD: &str = "cleanup-record.json";
pub(crate) const RUN_SCHEMA_VERSION: u32 = 1;

/// Longest `runtime/tmp` path the default layout may produce, leaving room
/// under the 108-byte Unix socket path limit.
const MAX_RUNTIME_TMP_BYTES: usize = 80;
const OWNED_PATHS_MAX_BYTES: u64 = 1024 * 1024;
const OWNED_PATHS_MAX_LINES: usize = 10_000;
const RUN_JSON_MAX_BYTES: u64 = 1024 * 1024;

/// A new run id: a lowercase UUID v4.
pub(crate) fn new_run_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// `<root>/runs/<id>/runtime`, or `<root>/r/<first 12 hex digits>` when
/// `<that>/tmp` would be longer than 80 bytes.
pub(crate) fn runtime_dir_for(work_root: &Path, run_id: &str) -> PathBuf {
    let default = work_root.join("runs").join(run_id).join("runtime");
    if default.join("tmp").as_os_str().len() <= MAX_RUNTIME_TMP_BYTES {
        default
    } else {
        work_root.join("r").join(short_id(run_id))
    }
}

/// The first 12 hex digits of a run id.
pub(crate) fn short_id(run_id: &str) -> String {
    run_id
        .chars()
        .filter(char::is_ascii_hexdigit)
        .take(12)
        .collect()
}

/// What [`RuntimeGuard::remove`] did with the runtime folder. A removal that
/// failed, or a folder whose identity changed, is an error instead.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuntimeRemoval {
    /// The folder is gone (or was already gone).
    Removed,
    /// Another process still uses the folder, so it was left in place for a
    /// later sweep (issue #2486).
    KeptInUse,
    /// Running processes cannot be seen on this system (no `/proc`), so
    /// whether the folder is in use is not known, and it was left in place
    /// (issue #2935). A sweep cannot judge it either: it stays until it is
    /// removed by hand.
    KeptUseUnknown,
    /// A Git work tree in the folder holds changes that were never
    /// committed, or commits that are on no remote, or could not be checked,
    /// so the folder was left in place (issue #2785). Deleting it would
    /// destroy work that exists nowhere else. This is an outcome, not an
    /// error: it never fails a run and never changes its outcome.
    KeptUnsavedWork,
}

/// Removes a runtime folder when dropped, including during unwinding, unless
/// another process still uses it (issue #2486): a child that outlives the run
/// and still has its working folder, an open file or TMPDIR/TMP/TEMP there
/// keeps the folder, and the end-of-run sweep removes it once no process
/// holds it. Where running processes cannot be seen at all, the folder is
/// kept as well (issue #2935).
pub(crate) struct RuntimeGuard {
    path: Option<PathBuf>,
    identity: (u64, u64),
    /// Where the release asks what running processes hold: the host's
    /// process table, or the table a test wrote.
    view: std::sync::Arc<dyn super::procs::ProcessView>,
    /// The folder held open for the guard's life, so its inode cannot be
    /// freed and handed to a folder made again at the same path: on ext4 a
    /// freed inode number is reused at once, and `(dev, ino)` alone would
    /// then match a replacement (issue #2096).
    _anchor: fs::File,
}

/// Opens the folder at `path` itself, read-only, refusing a symbolic link or
/// a non-folder at its last component, and returns the handle with the
/// `(dev, ino)` of what it opened.
fn open_anchor(path: &Path) -> Result<(fs::File, (u64, u64))> {
    let anchor = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(path)
        .with_context(|| format!("cannot open runtime folder {}", path.display()))?;
    let meta = anchor
        .metadata()
        .with_context(|| format!("cannot inspect runtime folder {}", path.display()))?;
    Ok((anchor, (meta.dev(), meta.ino())))
}

impl std::fmt::Debug for RuntimeGuard {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RuntimeGuard")
            .field("path", &self.path)
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl RuntimeGuard {
    pub(crate) fn new(path: PathBuf) -> Result<Self> {
        Self::seen_by(path, std::sync::Arc::new(super::procs::HostProcesses))
    }

    /// [`Self::new`] with the view of running processes given.
    pub(crate) fn seen_by(
        path: PathBuf,
        view: std::sync::Arc<dyn super::procs::ProcessView>,
    ) -> Result<Self> {
        let metadata = fs::symlink_metadata(&path)
            .with_context(|| format!("cannot inspect runtime folder {}", path.display()))?;
        if !metadata.is_dir() || metadata.file_type().is_symlink() {
            bail!("runtime resource is not a private directory");
        }
        let (anchor, identity) = open_anchor(&path)?;
        if identity != (metadata.dev(), metadata.ino()) {
            bail!(
                "runtime folder {} changed while it was being opened",
                path.display()
            );
        }
        Ok(Self {
            path: Some(path),
            identity,
            view,
            _anchor: anchor,
        })
    }

    pub(crate) fn path(&self) -> &Path {
        self.path.as_deref().unwrap_or(Path::new(""))
    }

    /// Before an attempt (issue #2486): the folder is still this guard's, or
    /// it is gone and is re-created privately and its identity re-stamped, so
    /// a later release still removes it. Anything else at the path is
    /// refused, so a substituted folder is never adopted (issue #2096).
    fn ensure_present(&mut self) -> Result<()> {
        let Some(path) = self.path.as_deref() else {
            bail!("the runtime folder was already released");
        };
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_dir() && (meta.dev(), meta.ino()) == self.identity => {
                Ok(())
            }
            Ok(_) => bail!("{path:?} is no longer this run's runtime folder"),
            Err(error) if error.kind() == ErrorKind::NotFound => {
                create_private_dir_all(path.parent().context("runtime parent")?)?;
                fs::DirBuilder::new()
                    .mode(0o700)
                    .create(path)
                    .with_context(|| {
                        format!("cannot re-create runtime folder {}", path.display())
                    })?;
                let (anchor, identity) = open_anchor(path)?;
                self._anchor = anchor;
                self.identity = identity;
                Ok(())
            }
            Err(error) => Err(error).context(format!("cannot inspect {path:?}")),
        }
    }

    /// Removes the folder now, unless a process still uses it (issue
    /// #2486). It is fallible and never deletes a substituted path (issue
    /// #2096): a folder whose identity changed is refused and kept.
    pub(crate) fn remove(mut self) -> Result<RuntimeRemoval> {
        self.release()
    }

    fn release(&mut self) -> Result<RuntimeRemoval> {
        let Some(path) = self.path.take() else {
            return Ok(RuntimeRemoval::Removed);
        };
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => {
                return Ok(RuntimeRemoval::Removed);
            }
            Err(error) => return Err(error).context("inspect runtime ownership before release"),
        };
        if !metadata.is_dir() || (metadata.dev(), metadata.ino()) != self.identity {
            bail!(
                "runtime resource identity changed; replacement retained at {}",
                path.display()
            );
        }
        // One fresh scan: a child started by the last step may still run.
        match super::procs::ProcScan::of(self.view.as_ref()).judge(&path) {
            super::procs::Use::Free => {}
            super::procs::Use::Held => {
                tracing::warn!(
                    path = ?path,
                    "runtime folder is still in use by a running process; leaving it in place"
                );
                eprintln!(
                    "amplihack: runtime folder {path:?} is still in use by a running process; \
                     leaving it in place \u{2014} the end-of-run cleanup sweep will remove it later"
                );
                return Ok(RuntimeRemoval::KeptInUse);
            }
            // Issue #2935: no view of the processes (a system without
            // `/proc`). Removing the folder could take it from under a
            // process that still uses it, so it is kept, and the line says
            // that no sweep will judge it either.
            super::procs::Use::Unknown => {
                tracing::warn!(
                    path = ?path,
                    "running processes cannot be seen; leaving the runtime folder in place"
                );
                eprintln!("{}", use_unknown_line(&path));
                return Ok(RuntimeRemoval::KeptUseUnknown);
            }
        }
        // No process uses the folder: give the owner back access to folders
        // a step left locked, so removal is not stopped by them.
        let unchanged = restore_owner_access(&path, euid());
        report_unchanged(&path, &unchanged);
        // Issue #2785, after the restore and not before it: a folder a step
        // left at mode 000 would otherwise hide the work tree inside it, and
        // a locked folder holding nothing would be kept for ever, which the
        // #2486 case forbids. The judgement says once why it keeps the
        // folder; it is the last thing before the delete.
        if super::sweep::keep_and_report_unsaved_work(&path).is_some() {
            return Ok(RuntimeRemoval::KeptUnsavedWork);
        }
        match fs::remove_dir_all(&path) {
            Ok(()) => Ok(RuntimeRemoval::Removed),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(RuntimeRemoval::Removed),
            Err(error) => Err(error).context("release owned runtime directory"),
        }
    }
}

/// The one line for a runtime folder kept because running processes cannot
/// be seen. The cleanup guide quotes it.
pub(crate) fn use_unknown_line(path: &Path) -> String {
    format!(
        "amplihack: running processes cannot be seen on this system, so whether runtime folder \
         {path:?} is still in use is not known; leaving it in place. Cleanup will not remove it \
         either: delete it by hand once nothing started by the run is still running"
    )
}

impl Drop for RuntimeGuard {
    fn drop(&mut self) {
        if let Err(error) = self.release() {
            eprintln!("amplihack: runtime retained: {error:#}");
        }
    }
}

/// This process's effective uid (a copy of `sweep.rs`'s, so `run_dir` does
/// not depend on the sweep).
fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions and cannot fail.
    unsafe { libc::geteuid() }
}

/// How many entries left unchanged are named on stderr; the rest are counted
/// in one last line, so a step that leaves millions of them cannot flood it.
const UNCHANGED_STDERR_LIMIT: usize = 20;

/// Gives the owner back read, write and search access (`u+rwx`) on every
/// folder under `root`, `root` included, that `uid` owns and that is on the
/// same filesystem as `root`, so `remove_dir_all` is not stopped by a folder
/// a step left at mode `000` or `0500` (issue #2486).
///
/// Only the owner's bits are added; no bit is removed, files are never
/// chmodded (removing a file depends on its folder's mode), and symbolic links
/// are neither followed nor chmodded. An entry owned by another uid, or on
/// another filesystem, is neither changed nor entered: its path is returned
/// so the caller can report it. Errors are logged and the walk goes on; this
/// never panics, because it runs from `Drop`.
fn restore_owner_access(root: &Path, uid: u32) -> Vec<PathBuf> {
    let mut unchanged = Vec::new();
    let root_dev = match fs::symlink_metadata(root) {
        Ok(meta) => meta.dev(),
        Err(error) if error.kind() == ErrorKind::NotFound => return unchanged,
        Err(error) => {
            tracing::warn!(path = ?root, %error, "cannot inspect the runtime folder before removing it");
            return unchanged;
        }
    };
    // An explicit stack, not recursion, so a deep tree cannot overflow it.
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let meta = match fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                tracing::warn!(path = ?path, %error, "cannot inspect a runtime folder entry");
                continue;
            }
        };
        let file_type = meta.file_type();
        if file_type.is_symlink() {
            continue;
        }
        if meta.uid() != uid || meta.dev() != root_dev {
            unchanged.push(path);
            continue;
        }
        if !file_type.is_dir() {
            continue;
        }
        let mode = meta.mode() & 0o7777;
        if mode & 0o700 != 0o700 {
            // The chmod goes by path straight after the lstat above, so an
            // entry swapped for a symlink in between would be followed. The
            // race is accepted: the runtime folder is private to this uid and
            // no process uses it any more, so only this uid or root could
            // make the swap. Linux has no working
            // fchmodat(AT_SYMLINK_NOFOLLOW), an O_PATH fd cannot be
            // fchmodded, and a 000 folder cannot be opened to fchmod it.
            let wanted = fs::Permissions::from_mode(mode | 0o700);
            if let Err(error) = fs::set_permissions(&path, wanted) {
                tracing::warn!(path = ?path, %error, "cannot give the owner access to a runtime folder");
                continue;
            }
        }
        match fs::read_dir(&path) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) => stack.push(entry.path()),
                        Err(error) => {
                            tracing::warn!(path = ?path, %error, "cannot list a runtime folder");
                        }
                    }
                }
            }
            Err(error) => {
                tracing::warn!(path = ?path, %error, "cannot list a runtime folder");
            }
        }
    }
    unchanged
}

/// Reports the entries [`restore_owner_access`] left unchanged: every path at
/// debug level, a count as a warning, and at most
/// [`UNCHANGED_STDERR_LIMIT`] paths on stderr. Paths are shown quoted
/// (`{:?}`), so a name holding a newline or control bytes cannot forge a log
/// line. It never changes the run's result.
fn report_unchanged(runtime: &Path, unchanged: &[PathBuf]) {
    if unchanged.is_empty() {
        return;
    }
    for path in unchanged {
        tracing::debug!(path = ?path, "left permissions unchanged in the runtime folder");
    }
    tracing::warn!(
        runtime = ?runtime,
        count = unchanged.len(),
        "runtime folder holds entries not owned by this user or on another filesystem; \
         their permissions were left unchanged"
    );
    for path in unchanged.iter().take(UNCHANGED_STDERR_LIMIT) {
        eprintln!(
            "amplihack: warning: leaving permissions unchanged on {path:?} in the runtime \
             folder: not owned by this user or on another filesystem"
        );
    }
    if unchanged.len() > UNCHANGED_STDERR_LIMIT {
        eprintln!(
            "amplihack: warning: \u{2026} and {} more entries left unchanged",
            unchanged.len() - UNCHANGED_STDERR_LIMIT
        );
    }
}

/// Field 22 of `/proc/<pid>/stat` (start time in clock ticks), read from the
/// fields after the last `)` so a process name holding `)` cannot shift it.
pub(crate) fn parse_start_ticks(stat: &str) -> Option<u64> {
    let close = stat.rfind(')')?;
    // After ")" come fields 3.. ; field 22 is the 20th of them.
    stat[close + 1..].split_whitespace().nth(19)?.parse().ok()
}

/// The start ticks of `pid`, or `None` when `/proc` cannot tell.
pub(crate) fn pid_start_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_start_ticks(&stat)
}

/// The start ticks of `pid` while it is still running, or `None`: a process
/// that has exited and not yet been reaped (state `Z` or `X`) has its
/// `/proc` entry still, but is not alive (issue #3931: a run whose process
/// died is resumable before its parent reaps it).
pub(crate) fn live_pid_start_ticks(pid: u32) -> Option<u64> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = stat.rfind(')')?;
    match stat[close + 1..].split_whitespace().next()? {
        "Z" | "X" | "x" => None,
        _ => parse_start_ticks(&stat),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnedKind {
    Worktree,
    Target,
}

impl OwnedKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Worktree => "worktree",
            Self::Target => "target",
        }
    }
}

/// Whether the pre-commit hook built a target first or found it already
/// there (issue #2039, D3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TargetOrigin {
    Created,
    Reused,
}

impl TargetOrigin {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Reused => "reused",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "created" => Some(Self::Created),
            "reused" => Some(Self::Reused),
            _ => None,
        }
    }
}

/// The extra fields of a five-field target line (issue #2039, D2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TargetRecord {
    pub origin: TargetOrigin,
    /// The absolute checkout the target belongs to. Only ever compared,
    /// checked with `symlink_metadata` or hashed; never opened or removed.
    pub checkout: PathBuf,
}

/// One `owned-paths` line. `target` is `Some` only for a five-field target
/// line, which also has `kind == Target` and `branch == None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnedPath {
    pub kind: OwnedKind,
    pub path: PathBuf,
    pub branch: Option<String>,
    pub target: Option<TargetRecord>,
}

/// Parses `owned-paths`. A line is either the legacy
/// `kind<TAB>path[<TAB>branch]` (the branch may be empty or missing), or the
/// five-field target line `target<TAB>path<TAB><TAB>origin<TAB>checkout`
/// written by the pre-commit hook since issue #2039. Reads at most 10 000
/// lines and drops (never repairs) every other shape: relative paths, unknown
/// kinds or origins, four or six or more fields, and control characters.
pub(crate) fn parse_owned_paths(bytes: &[u8]) -> Vec<OwnedPath> {
    let mut out = Vec::new();
    for line in bytes.split(|b| *b == b'\n').take(OWNED_PATHS_MAX_LINES) {
        if let Some(parsed) = parse_owned_line(line) {
            out.push(parsed);
        }
    }
    out
}

fn parse_owned_line(line: &[u8]) -> Option<OwnedPath> {
    if line.is_empty() {
        return None;
    }
    // Tabs separate fields; every other control character makes the line invalid.
    if line
        .iter()
        .any(|b| *b != b'\t' && (*b < 0x20 || *b == 0x7f))
    {
        return None;
    }
    let text = std::str::from_utf8(line).ok()?;
    let fields: Vec<&str> = text.split('\t').collect();
    let kind = match fields[0] {
        "worktree" => OwnedKind::Worktree,
        "target" => OwnedKind::Target,
        _ => return None,
    };
    let path = PathBuf::from(fields.get(1)?);
    if !path.is_absolute() {
        return None;
    }
    match fields.len() {
        2 | 3 => Some(OwnedPath {
            kind,
            path,
            branch: fields
                .get(2)
                .filter(|b| !b.is_empty())
                .map(|b| (*b).to_string()),
            target: None,
        }),
        5 => {
            if kind != OwnedKind::Target || !fields[2].is_empty() {
                return None;
            }
            let origin = TargetOrigin::parse(fields[3])?;
            let checkout = PathBuf::from(fields[4]);
            if !checkout.is_absolute() {
                return None;
            }
            Some(OwnedPath {
                kind,
                path,
                branch: None,
                target: Some(TargetRecord { origin, checkout }),
            })
        }
        _ => None,
    }
}

/// Formats one `owned-paths` line, in the same form it was read: three
/// fields for a legacy line, five for a target line with a record.
pub(crate) fn format_owned_line(item: &OwnedPath) -> Vec<u8> {
    let mut line = item.kind.as_str().as_bytes().to_vec();
    line.push(b'\t');
    line.extend_from_slice(item.path.as_os_str().as_bytes());
    line.push(b'\t');
    match &item.target {
        Some(record) => {
            line.push(b'\t');
            line.extend_from_slice(record.origin.as_str().as_bytes());
            line.push(b'\t');
            line.extend_from_slice(record.checkout.as_os_str().as_bytes());
        }
        None => {
            if let Some(branch) = &item.branch {
                line.extend_from_slice(branch.as_bytes());
            }
        }
    }
    line.push(b'\n');
    line
}

/// Reads a file of at most `max` bytes without following a symlink.
pub(crate) fn read_capped_nofollow(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    read_capped_nofollow_with_metadata(path, max).map(|(bytes, _)| bytes)
}

/// [`read_capped_nofollow`], also returning the metadata of the handle that
/// was read, so owner and mode describe that file and not a later one.
pub(crate) fn read_capped_nofollow_with_metadata(
    path: &Path,
    max: u64,
) -> std::io::Result<(Vec<u8>, fs::Metadata)> {
    // O_NONBLOCK: opening a FIFO with no writer returns at once instead of
    // blocking; it has no effect on a regular file.
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::Error::new(
            ErrorKind::InvalidInput,
            format!("{} is not a regular file", path.display()),
        ));
    }
    let mut buf = Vec::new();
    file.take(max + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max {
        return Err(std::io::Error::new(
            ErrorKind::InvalidData,
            format!("{} is larger than {max} bytes", path.display()),
        ));
    }
    Ok((buf, metadata))
}

/// The `owned-paths` entries of a run folder (empty when the file is missing).
pub(crate) fn read_owned_paths(run_dir: &Path) -> std::io::Result<Vec<OwnedPath>> {
    match read_capped_nofollow(&run_dir.join(OWNED_PATHS), OWNED_PATHS_MAX_BYTES) {
        Ok(bytes) => Ok(parse_owned_paths(&bytes)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(error) => Err(error),
    }
}

/// Writes `bytes` to `path` atomically, with mode 0600 and no symlink
/// following.
pub(crate) fn write_atomic_0600(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .context("atomic write target has no file name")?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(".tmp");
    let tmp = path.with_file_name(tmp_name);
    match fs::remove_file(&tmp) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => {
            return Err(error).with_context(|| format!("cannot remove stale {}", tmp.display()));
        }
    }
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .custom_flags(libc::O_NOFOLLOW)
        .mode(0o600)
        .open(&tmp)
        .with_context(|| format!("cannot create {}", tmp.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .with_context(|| format!("cannot write {}", tmp.display()))?;
    drop(file);
    if let Ok(meta) = fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        let _ = fs::remove_file(&tmp);
        bail!("refusing to replace symbolic link {}", path.display());
    }
    fs::rename(&tmp, path).with_context(|| format!("cannot replace {}", path.display()))?;
    fs::File::open(path.parent().context("atomic write parent")?)?.sync_all()?;
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub correlation_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct StepStatus {
    pub id: String,
    pub status: String,
}

/// `run.json`: status data only, never environment, prompts or step output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RunReport {
    pub schema_version: u32,
    pub run_id: String,
    #[serde(default)]
    pub recipe: String,
    #[serde(default)]
    pub pid: u32,
    #[serde(default)]
    pub pid_start_ticks: Option<u64>,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub ended_at: Option<String>,
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub attempts: Vec<Attempt>,
    #[serde(default)]
    pub steps: Vec<StepStatus>,
    #[serde(default)]
    pub log_path: Option<String>,
    /// Issue #3427: why a run that is not a success ended so, when the run
    /// records one, or, whatever the outcome, that a build's delivery could
    /// not be confirmed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// Issue #3427: a build that delivered nothing, or whose delivery could
    /// not be confirmed: how its loop ended, its last turn, its branch, and
    /// the commits and files it left.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undelivered: Option<serde_json::Value>,
}

impl RunReport {
    pub(crate) fn read(run_dir: &Path) -> Result<Self> {
        let path = run_dir.join(RUN_JSON);
        let bytes = read_capped_nofollow(&path, RUN_JSON_MAX_BYTES)
            .with_context(|| format!("cannot read {}", path.display()))?;
        serde_json::from_slice(&bytes).with_context(|| format!("cannot parse {}", path.display()))
    }
}

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Outcome {
    Success,
    Failure,
    Interrupted,
    /// Issue #3931: a step paused the run on an event (`recipe await`).
    /// `recipe resume` starts it again in this folder.
    Paused,
}

impl Outcome {
    fn as_str(self) -> &'static str {
        match self {
            Self::Success => "success",
            Self::Failure => "failure",
            Self::Interrupted => "interrupted",
            Self::Paused => "paused",
        }
    }
}

pub(crate) fn now_rfc3339() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// One run's folder and report, created when `amplihack recipe run` starts.
#[derive(Debug)]
pub(crate) struct RunScope {
    pub work_root: WorkRoot,
    pub run_id: String,
    pub run_dir: PathBuf,
    /// The folder the run was launched in. Kept so the end-of-run build
    /// output removal knows which worktree the run was started in (issue
    /// #2886); it is only ever compared and inspected.
    pub cwd: PathBuf,
    report: RunReport,
}

/// Opens the work root the way a durable run needs it: created if missing,
/// every component opened without following links, and private.
///
/// A work root that passes through a symbolic link is refused, as it always
/// was. The error now says which folder could not be opened and, when a
/// component of it is a link, which one (issue #2931): before, the caller saw
/// a bare "Not a directory". The link is found with `symlink_metadata` on
/// this error path only; where it points is never read or printed, and no
/// decision depends on it.
pub(crate) fn open_work_root(
    root: &Path,
) -> Result<recipe_runner_rs::recovery::private_fs::Directory> {
    recipe_runner_rs::recovery::private_fs::Directory::open(root, true).map_err(|error| {
        let mut message = format!("cannot open work root {}", root.display());
        if let Some(link) = first_symlink_component(root) {
            message.push_str(&format!(
                ": {} is a symbolic link, and a work root is opened without following links; \
                 name the work root by its canonical path",
                link.display()
            ));
        }
        error.context(message)
    })
}

/// The shortest prefix of `path` that is a symbolic link, if any.
fn first_symlink_component(path: &Path) -> Option<PathBuf> {
    let mut prefix = PathBuf::new();
    for part in path.components() {
        prefix.push(part);
        match fs::symlink_metadata(&prefix) {
            Ok(meta) if meta.file_type().is_symlink() => return Some(prefix),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    None
}

impl RunScope {
    /// Creates the run folder, writes the first `run.json` and creates
    /// `runtime/tmp` and `runtime/artifacts`. The returned guard removes
    /// `runtime/` when dropped.
    pub(crate) fn begin(
        work_root: WorkRoot,
        recipe: &str,
        cwd: &Path,
    ) -> Result<(Self, RuntimeGuard)> {
        work_root.ensure_created()?;
        let runs = work_root.runs_dir();
        create_private_dir_all(&runs)?;
        let run_id = new_run_id();
        let run_dir = runs.join(&run_id);
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&run_dir)
            .with_context(|| format!("cannot create run folder {}", run_dir.display()))?;
        fs::set_permissions(&run_dir, fs::Permissions::from_mode(0o700))
            .with_context(|| format!("cannot set mode 0700 on {}", run_dir.display()))?;
        let pid = std::process::id();
        let report = RunReport {
            schema_version: RUN_SCHEMA_VERSION,
            run_id: run_id.clone(),
            recipe: recipe.to_string(),
            pid,
            pid_start_ticks: pid_start_ticks(pid),
            cwd: cwd.display().to_string(),
            started_at: now_rfc3339(),
            ended_at: None,
            outcome: Outcome::Interrupted.as_str().to_string(),
            attempts: Vec::new(),
            steps: Vec::new(),
            log_path: None,
            reason: None,
            undelivered: None,
        };
        let runtime_dir = runtime_dir_for(&work_root.path, &run_id);
        let scope = Self {
            work_root,
            run_id,
            run_dir,
            cwd: cwd.to_path_buf(),
            report,
        };
        scope.write_report()?;
        create_private_dir_all(runtime_dir.parent().context("runtime parent")?)?;
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&runtime_dir)
            .with_context(|| format!("cannot create runtime folder {}", runtime_dir.display()))?;
        let guard = RuntimeGuard::new(runtime_dir.clone())?;
        create_private_dir_all(&runtime_dir.join("tmp"))?;
        create_private_dir_all(&runtime_dir.join("artifacts"))?;
        Ok((scope, guard))
    }

    fn write_report(&self) -> Result<()> {
        let mut bytes = serde_json::to_vec_pretty(&self.report)?;
        bytes.push(b'\n');
        write_atomic_0600(&self.run_dir.join(RUN_JSON), &bytes)
    }
}

/// The runtime space of one `amplihack recipe run`: a run folder under the
/// work root, or (when the work root cannot be used) a private temp folder as
/// in earlier releases.
#[derive(Debug)]
pub(crate) enum RunWorkspace {
    Scoped {
        scope: Box<RunScope>,
        guard: RuntimeGuard,
    },
    Legacy {
        dir: tempfile::TempDir,
    },
}

impl RunWorkspace {
    /// Appends one attempt to `run.json` and rewrites it, propagating any
    /// write error. A dry-run workspace (`dry_runtime`) has no run folder and
    /// records nothing, so this is `Ok(())` for it. Real runs are always
    /// `Scoped`: `begin_durable` never falls back to a temporary folder.
    pub(crate) fn record_attempt_checked(&mut self, correlation_id: &str) -> Result<()> {
        let Self::Scoped { scope, .. } = self else {
            return Ok(());
        };
        scope.report.attempts.push(Attempt {
            correlation_id: correlation_id.to_string(),
        });
        scope.write_report()
    }
    /// Production finalization propagates report publication failures.
    /// Issue #3427: records why the run ended as it did, and the work a build
    /// left undelivered, in the run.json that [`Self::finish_checked`] writes.
    /// A workspace with no run folder has no run.json and keeps nothing.
    pub(crate) fn record_end_reason(&mut self, reason: String, undelivered: serde_json::Value) {
        if let Self::Scoped { scope, .. } = self {
            scope.report.reason = Some(reason);
            scope.report.undelivered = Some(undelivered);
        }
    }

    pub(crate) fn finish_checked(
        self,
        outcome: Outcome,
        steps: Vec<StepStatus>,
        log_path: Option<String>,
        sweep: bool,
    ) -> Result<()> {
        match self {
            Self::Scoped { mut scope, guard } => {
                let runtime = guard.remove();
                let sweep = sweep && super::cleanup_on_exit_enabled();
                // Issue #2676: the sweep also runs when the runtime folder
                // cannot be vouched for. It then runs before the report gives
                // the run an end time, so that the run still counts as live
                // and the sweep leaves the folder the error calls retained.
                if sweep && runtime.is_err() {
                    super::sweep::end_of_run(&scope.work_root);
                }
                scope.report.ended_at = Some(now_rfc3339());
                scope.report.outcome = if runtime.is_err() {
                    Outcome::Failure
                } else {
                    outcome
                }
                .as_str()
                .to_string();
                // Issue #3931: a run that closed itself (`recipe close-run`
                // from its merge-cleanup step) and then succeeded keeps the
                // outcome it recorded: merged, closed or handoff. A drive
                // whose pull request was closed ends as a failure (#2663),
                // and its record still says closed; its exit code is
                // unchanged.
                if runtime.is_ok()
                    && let Some(closed) = super::sweep::close_run::closed_outcome(&scope.run_dir)
                    && (outcome == Outcome::Success
                        || (outcome == Outcome::Failure && closed == "closed"))
                {
                    scope.report.outcome = closed;
                }
                scope.report.steps = steps;
                scope.report.log_path = log_path;
                let report = scope.write_report();
                // Issue #2886: a run that ended removes the build output it
                // made for itself, whether or not the sweep below runs. It
                // reports what it did and never fails the run, so it is not
                // part of the result below. A pause is no end: `recipe
                // resume` builds again in the same folders (issue #4217). The
                // recorded outcome decides, so a pause that was turned into a
                // failure above removes them.
                if scope.report.outcome != Outcome::Paused.as_str() {
                    super::build_output::end_of_run(
                        &super::build_output::RunEnd {
                            run_dir: scope.run_dir.clone(),
                            cwd: scope.cwd.clone(),
                            work_root: scope.work_root.path.clone(),
                        },
                        &super::build_output::Launch::from_env(),
                    );
                }
                // Issue #2676: it also runs when the report cannot be written.
                if sweep && runtime.is_ok() {
                    super::sweep::end_of_run(&scope.work_root);
                }
                match (runtime, report) {
                    (Err(runtime), Err(report)) => {
                        Err(runtime).context(format!("run report also failed: {report:#}"))
                    }
                    (Err(error), _) | (_, Err(error)) => Err(error),
                    (Ok(_), Ok(())) => Ok(()),
                }
            }
            Self::Legacy { dir } => dir.close().context("release legacy recipe runtime"),
        }
    }
    /// Recovery never silently executes without durable admission.
    pub(crate) fn begin_durable(recipe: &str, cwd: &Path) -> Result<Self> {
        let root = super::work_root::resolve_from_env()?;
        open_work_root(&root.path)?;
        // Issue #3931: `recipe resume` pins the run folder of the paused run
        // in this process; nothing else, and no environment variable, can.
        let (scope, guard) = match crate::commands::recipe::await_answer::resume::pinned_run_id() {
            Some(run_id) => RunScope::reopen(root, run_id, cwd)?,
            None => RunScope::begin(root, recipe, cwd)?,
        };
        Ok(Self::Scoped {
            scope: Box::new(scope),
            guard,
        })
    }
    /// A dry run owns only temporary scratch space and never a run scope.
    ///
    /// The scratch space goes under the inherited TMPDIR, which must be an
    /// existing absolute folder (issue #2486). It is never created here:
    /// re-creating a missing inherited TMPDIR could bring back a folder of
    /// another run that was already removed.
    pub(crate) fn dry_runtime() -> Result<Self> {
        let base = std::env::temp_dir();
        if !base.is_absolute() {
            bail!(
                "amplihack: inherited TMPDIR {base:?} is not an absolute directory; \
                 refusing to start the run \u{2014} set TMPDIR to an existing directory"
            );
        }
        match fs::metadata(&base) {
            Ok(meta) if meta.is_dir() => {}
            _ => bail!(
                "amplihack: inherited TMPDIR {base:?} does not exist (or is not a directory); \
                 refusing to start the run \u{2014} set TMPDIR to an existing directory"
            ),
        }
        let dir = tempfile::Builder::new()
            .prefix("amplihack-dry-")
            .tempdir_in(&base)
            .with_context(|| format!("cannot create a dry-run folder under {base:?}"))?;
        create_private_dir_all(&dir.path().join("tmp"))?;
        create_private_dir_all(&dir.path().join("artifacts"))?;
        Ok(Self::Legacy { dir })
    }
    /// The durable run folder, or `None` for a dry run's temporary space.
    ///
    /// #2329: auto-drive keeps its private state in this folder, so it is
    /// checked once here: a real directory (not a symlink) owned by the
    /// current user and not writable by group or others.
    pub(crate) fn durable_run_dir(&self) -> Result<Option<&Path>> {
        let Self::Scoped { scope, .. } = self else {
            return Ok(None);
        };
        let run_dir = scope.run_dir.as_path();
        let metadata = fs::symlink_metadata(run_dir)
            .with_context(|| format!("cannot inspect run folder {}", run_dir.display()))?;
        anyhow::ensure!(
            metadata.is_dir() && !metadata.file_type().is_symlink(),
            "run folder {} is not a directory",
            run_dir.display()
        );
        anyhow::ensure!(
            metadata.uid() == euid() && metadata.mode() & 0o022 == 0,
            "run folder {} is not owned by the current user or is writable by group or others",
            run_dir.display()
        );
        Ok(Some(run_dir))
    }

    pub(crate) fn runtime_dir(&self) -> &Path {
        match self {
            Self::Scoped { guard, .. } => guard.path(),
            Self::Legacy { dir } => dir.path(),
        }
    }

    /// Re-creates this run's own `<runtime>/tmp` and `<runtime>/artifacts`
    /// before an attempt, at the same path every time (issue #2486), so a
    /// step never starts with a TMPDIR that no longer exists. A real folder
    /// is kept as it is; a symbolic link or a file there is refused, because
    /// `create_private_dir_all` would follow a link.
    /// A run's runtime folder itself must still be the one it was given, or
    /// be missing (then it is re-created); a replaced folder is refused.
    pub(crate) fn prepare_attempt(&mut self) -> Result<()> {
        if let Self::Scoped { guard, .. } = self {
            guard.ensure_present().map_err(|error| {
                anyhow::anyhow!(
                    "amplihack: this run's runtime folder cannot be used: {error:#}; \
                     refusing to launch the step"
                )
            })?;
        }
        let runtime = self.runtime_dir();
        for (name, label) in [("tmp", "TMPDIR"), ("artifacts", "artifacts folder")] {
            let dir = runtime.join(name);
            match fs::symlink_metadata(&dir) {
                Ok(meta) if meta.file_type().is_dir() => {}
                Ok(_) => bail!(
                    "amplihack: this run's {} {:?} is a symbolic link or not a directory; \
                     refusing to launch the step",
                    label,
                    dir
                ),
                Err(error) if error.kind() == ErrorKind::NotFound => {
                    if let Err(error) = create_private_dir_all(&dir) {
                        bail!(
                            "amplihack: cannot create this run's {} {:?}: {error:#}; \
                             refusing to launch the step",
                            label,
                            dir
                        );
                    }
                }
                Err(error) => bail!(
                    "amplihack: cannot check this run's {} {:?}: {error}; \
                     refusing to launch the step",
                    label,
                    dir
                ),
            }
        }
        Ok(())
    }

    /// The durable run folder `<work root>/runs/<run id>/`; `None` for a dry
    /// run, which has only a temporary folder (issue #2096) and so writes no
    /// process record either (issue #2175).
    pub(crate) fn run_dir(&self) -> Option<&Path> {
        match self {
            Self::Scoped { scope, .. } => Some(&scope.run_dir),
            Self::Legacy { .. } => None,
        }
    }

    /// The variables every step sees.
    pub(crate) fn env(&self) -> Vec<(&'static str, std::ffi::OsString)> {
        let runtime = self.runtime_dir().to_path_buf();
        let tmp = runtime.join("tmp").into_os_string();
        let mut vars = vec![
            (
                "AMPLIHACK_WORKFLOW_RUNTIME_DIR",
                runtime.clone().into_os_string(),
            ),
            ("AMPLIHACK_RUNTIME_ROOT", runtime.clone().into_os_string()),
            (
                "AMPLIHACK_WORKFLOW_ARTIFACT_DIR",
                runtime.join("artifacts").into_os_string(),
            ),
            ("TMPDIR", tmp.clone()),
            ("TMP", tmp.clone()),
            ("TEMP", tmp),
            // Issue #2886: only a launcher claims a target folder as a run's
            // own. Cleared, not left to be inherited, so no step can claim
            // one; empty means unset to every reader.
            (super::PRIVATE_TARGET_DIR_ENV, std::ffi::OsString::new()),
        ];
        if let Self::Scoped { scope, .. } = self {
            vars.push((
                super::work_root::WORK_ROOT_ENV,
                scope.work_root.path.clone().into_os_string(),
            ));
            vars.push((
                super::work_root::WORK_ROOT_EXPLICIT_ENV,
                if scope.work_root.explicit { "1" } else { "0" }.into(),
            ));
            vars.push(("AMPLIHACK_RUN_ID", scope.run_id.clone().into()));
            vars.push(("AMPLIHACK_RUN_DIR", scope.run_dir.clone().into_os_string()));
        } else {
            // Fallback mode: do not let steps inherit a parent run's folder
            // (they would record into its owned-paths) or a refused explicit
            // work root (worktrees would still go there). Empty means unset
            // to every consumer.
            vars.push((super::work_root::WORK_ROOT_EXPLICIT_ENV, "0".into()));
            vars.push(("AMPLIHACK_RUN_ID", "".into()));
            vars.push(("AMPLIHACK_RUN_DIR", "".into()));
        }
        vars
    }
}

#[cfg(test)]
#[path = "tests_run_dir.rs"]
mod tests;

#[path = "run_dir_reopen.rs"]
mod reopen;
