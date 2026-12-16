//! Issue #1699: fails the test binary if anything in this run changed a real
//! profile's `settings.json`.
//!
//! Compiled into two test binaries: `cli_integration` (through `tests/main.rs`)
//! and the `amplihack-cli` library tests (through
//! `src/commands/install/tests/mod.rs`), where the in-process install tests
//! run. It uses only `std`, `sha2`, `libc` and `amplihack_utils`, all normal
//! dependencies of the cli crate.
//!
//! How it works:
//! - [`arm`] records a baseline once per process: for each real profile root
//!   (the root named by `AMPLIHACK_CLAUDE_PROFILE_ROOT`, `~/.claude-profiles`
//!   and `~/.amplihack/claude-profiles`, for both `$HOME` and the passwd home,
//!   skipping any root under a temporary directory) the length and SHA-256 of
//!   each allow-listed file.
//! - On Linux it is armed before `main`, so changes made by any test are
//!   seen; elsewhere it is armed when the guard test runs.
//! - At exit a `libc::atexit` handler takes a second snapshot. If they differ
//!   the changed paths are judged by [`split_by_origin`]. A change that
//!   carries a mark of this run fails it, as issue #1699 asks: a
//!   `settings.json` naming a path under this process's temp directory,
//!   the cargo target directory of the running test binary or `/var/tmp`
//!   (the scratch base `scratch_base()` picks when `TMPDIR` lies inside a
//!   framework install), or naming the fixtures' `/opt/amplihack-test/`
//!   path; any change to the rotator's
//!   `.auto-switch.d/rotate/root`; and a removed or unreadable file. The
//!   changed paths are printed and the process ends with `_exit(1)`.
//! - A `settings.json` that names nothing of this run is printed as a
//!   warning and does not fail the run (issue #3563). Live sessions, the
//!   rotator and `amplihack install` on the host rewrite real profiles'
//!   settings all the time, while the tests' settings name a temp home, the
//!   test binary or a fixture path. This covers the two earlier exceptions: hooks under
//!   another process's temp directory, and only a real home's installed
//!   `amplihack-hooks` replaced during the run.
//!
//! The marks are content marks. No portable, unprivileged way exists to
//! learn which process wrote a file: inotify reports no process, fanotify
//! and audit need privileges, and timestamps cannot tell two writes inside
//! the run apart.
//!
//! It is read-only: files are opened with `O_NOFOLLOW`, must be regular files,
//! at most 1 MiB of each is hashed, and only lengths and hashes are kept.
//! Allow-list: `<root>/<entry>/settings.json` for real directories, and
//! `<root>/.auto-switch.d/rotate/root`. Credentials, locks and status files
//! the live rotator changes are never read. Where no real root exists (CI),
//! nothing is checked.
//!
//! Limits: another test binary's changes are not seen, a change made and
//! reverted within one run is not seen, and when another process rewrites a
//! file after this run did, only the later content is judged. A test that
//! writes settings naming none of the marks above only warns: an in-process
//! install test in the library binary, run with the real HOME, would write
//! the real home's hooks path, which carries no mark. That path is closed
//! upstream instead: in-process installs skip the profile refresh unless a
//! test opts in, and in the test build `refresh_profile_settings` refuses
//! any profile root outside the temporary directories
//! (`src/commands/profile/settings_refresh.rs`). A mark of this run
//! matches only at the start of a path token: at the start of the text or
//! after a character that cannot sit inside a path component (anything but
//! a letter, a digit, `.`, `-`, `_` or `~`). So with `TMPDIR` unset,
//! `/var/tmp/x` and `.../runtime/tmp/x` do not match `/tmp`. Any token that
//! starts with `/tmp/` still fails the run then, whoever wrote it: a
//! permission rule, an `env` value or a path. A `/var/tmp/` token fails
//! through its own mark (below).
//!
//! The target-directory mark is only as private as `CARGO_TARGET_DIR`. When
//! several checkouts share one target directory, a sibling checkout's write
//! naming that directory fails this run although this run did not make it.
//! Give each checkout its own target directory where that matters.
//!
//! The `/var/tmp` mark is shared by every run on the host: another run's
//! write naming a path under `/var/tmp` fails this run too, as a write under
//! `/tmp` does when `TMPDIR` is unset.

#![allow(dead_code)]

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The variable naming the profile root.
const PROFILE_ROOT_ENV: &str = "AMPLIHACK_CLAUDE_PROFILE_ROOT";

/// Set in `cli_integration`'s re-executed quiet children; their parent's
/// check covers them.
const QUIET_CHILD_ENV: &str = "AMPLIHACK_CLI_INTEGRATION_QUIET_CHILD";

/// Bytes hashed per file at most.
const MAX_HASHED: u64 = 1024 * 1024;

/// Path to (length, SHA-256 of the first [`MAX_HASHED`] bytes).
type Snapshot = BTreeMap<PathBuf, (u64, [u8; 32])>;

struct Baseline {
    roots: Vec<PathBuf>,
    files: Snapshot,
    /// This run's path prefixes: its temp directory and, when that is known,
    /// the test binary's target directories and `/var/tmp`, as written and
    /// canonical. Empty
    /// when the temp directory is `/`.
    own_temp: Vec<String>,
    /// Every temp directory base (see `temp_bases`), canonical.
    temp_bases: Vec<String>,
    /// Each real home's installed hooks binary and its stamp at baseline.
    installed: Vec<(PathBuf, Option<Stamp>)>,
}

/// Device, inode, length and modification time of a file, not following a
/// symlink. A new install replaces the file, so the stamp changes.
type Stamp = (u64, u64, u64, i64, i64);

fn stamp(path: &Path) -> Option<Stamp> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path).ok()?;
    Some((
        meta.dev(),
        meta.ino(),
        meta.len(),
        meta.mtime(),
        meta.mtime_nsec(),
    ))
}

static BASELINE: OnceLock<Baseline> = OnceLock::new();

// `temp_bases` and `passwd_home` are the functions the production refusal in
// `src/commands/profile/settings_refresh.rs` calls, so the guard judges roots
// by the same rule production uses.
use amplihack_utils::secure_files::{passwd_home, temp_bases};

/// The root candidates for `homes` and an explicit root, kept only where they
/// are existing directories not under any of `temp_bases`. Canonical and
/// de-duplicated.
fn keep_real_roots(
    explicit: Option<PathBuf>,
    homes: &[PathBuf],
    temp_bases: &[PathBuf],
) -> Vec<PathBuf> {
    let mut candidates: Vec<PathBuf> = explicit.into_iter().collect();
    for home in homes {
        candidates.push(home.join(".claude-profiles"));
        candidates.push(home.join(".amplihack/claude-profiles"));
    }
    let mut roots: Vec<PathBuf> = candidates
        .iter()
        .filter(|p| p.is_absolute())
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| p.is_dir())
        .filter(|p| !temp_bases.iter().any(|base| p.starts_with(base)))
        .collect();
    roots.sort();
    roots.dedup();
    roots
}

/// The real profile roots of this user, from the process environment and the
/// passwd database.
fn real_roots() -> Vec<PathBuf> {
    let explicit = std::env::var_os(PROFILE_ROOT_ENV)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let homes: Vec<PathBuf> = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .chain(passwd_home())
        .collect();
    keep_real_roots(explicit, &homes, &temp_bases())
}

/// `<home>/.local/bin/amplihack-hooks` for each of `homes` that exists and
/// is not under any of `temp_bases`. Canonical homes, de-duplicated.
fn installed_hooks_bins(homes: &[PathBuf], temp_bases: &[PathBuf]) -> Vec<PathBuf> {
    let mut bins: Vec<PathBuf> = homes
        .iter()
        .filter(|h| h.is_absolute())
        .filter_map(|h| h.canonicalize().ok())
        .filter(|h| !temp_bases.iter().any(|base| h.starts_with(base)))
        .map(|h| h.join(".local/bin").join(HOOKS_BIN))
        .collect();
    bins.sort();
    bins.dedup();
    bins
}

/// The installed hooks binaries of this user's real homes.
fn real_installed_hooks_bins() -> Vec<PathBuf> {
    let homes: Vec<PathBuf> = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .into_iter()
        .chain(passwd_home())
        .collect();
    installed_hooks_bins(&homes, &temp_bases())
}

/// The binaries in `installed` that exist now with a stamp other than the
/// baseline one: replaced by an install during the run.
fn replaced_since(installed: &[(PathBuf, Option<Stamp>)]) -> Vec<String> {
    installed
        .iter()
        .filter_map(|(path, before)| {
            let now = stamp(path)?;
            (Some(now) != *before).then(|| path.to_string_lossy().into_owned())
        })
        .collect()
}

/// Length and first [`MAX_HASHED`] bytes of `path` if it is a regular file,
/// opened without following a symlink.
fn read_head(path: &Path) -> Option<(u64, Vec<u8>)> {
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut head = Vec::new();
    file.take(MAX_HASHED).read_to_end(&mut head).ok()?;
    Some((meta.len(), head))
}

/// Length and hash of `path` if it is a regular file.
fn fingerprint(path: &Path) -> Option<(u64, [u8; 32])> {
    let (len, head) = read_head(path)?;
    Some((len, Sha256::digest(&head).into()))
}

/// `temp_dir`, as given and canonical, without a trailing slash. Empty forms
/// (a temp directory of `/`) are dropped.
fn temp_prefixes(temp_dir: &Path) -> Vec<String> {
    let mut prefixes: Vec<String> = Vec::new();
    for form in [Some(temp_dir.to_path_buf()), temp_dir.canonicalize().ok()]
        .into_iter()
        .flatten()
    {
        let text = form.to_string_lossy().trim_end_matches('/').to_string();
        if !text.is_empty() && !prefixes.contains(&text) {
            prefixes.push(text);
        }
    }
    prefixes
}

/// The cargo target directory holding `exe`: `<target>` for
/// `<target>/<profile>/deps/<bin>`, otherwise the directory of `exe`.
fn target_dir_of(exe: &Path) -> Option<PathBuf> {
    let dir = exe.parent()?;
    if dir.file_name() == Some("deps".as_ref())
        && let Some(target) = dir.parent().and_then(Path::parent)
    {
        return Some(target.to_path_buf());
    }
    Some(dir.to_path_buf())
}

/// The target directories of this test binary, as given and canonical:
/// the one holding `current_exe()` and `CARGO_TARGET_TMPDIR` when cargo
/// defines it. The status-line setup names `current_exe()`, which in a test
/// lies here, outside the temp directory.
fn target_prefixes() -> Vec<String> {
    let mut dirs: Vec<PathBuf> = std::env::current_exe()
        .ok()
        .and_then(|exe| target_dir_of(&exe))
        .into_iter()
        .collect();
    if let Some(dir) = option_env!("CARGO_TARGET_TMPDIR") {
        dirs.push(PathBuf::from(dir));
    }
    let mut prefixes: Vec<String> = Vec::new();
    for dir in dirs {
        for text in temp_prefixes(&dir) {
            if !prefixes.contains(&text) {
                prefixes.push(text);
            }
        }
    }
    prefixes
}

/// The scratch base `scratch_base()` picks when `TMPDIR` lies inside a
/// framework install, where the fixtures of both test binaries then live.
const SCRATCH_BASE: &str = "/var/tmp";

/// [`SCRATCH_BASE`], as written and canonical.
fn scratch_prefixes() -> Vec<String> {
    temp_prefixes(Path::new(SCRATCH_BASE))
}

/// Literal paths the tests' fixtures write into settings, which no real
/// install names.
const FIXTURE_MARKS: &[&str] = &["/opt/amplihack-test/"];

/// The file name a hooks command ends in.
const HOOKS_BIN: &str = "amplihack-hooks";

/// The `amplihack-hooks` paths `text` names: the tokens between quotes,
/// backslashes and whitespace that end in `/amplihack-hooks`.
fn hooks_paths(text: &str) -> Vec<&str> {
    text.split(|c: char| c == '"' || c == '\\' || c == '\'' || c.is_whitespace())
        .filter(|token| token.ends_with(&format!("/{HOOKS_BIN}")))
        .collect()
}

/// Whether `text` is what a real install writes: it names at least one
/// `amplihack-hooks` path, every one of them is in `replaced`, and it names
/// nothing under any of `bases`.
fn written_by_real_install(text: &str, replaced: &[String], bases: &[String]) -> bool {
    let paths = hooks_paths(text);
    !paths.is_empty()
        && paths.iter().all(|p| replaced.iter().any(|r| r == p))
        && !bases.iter().any(|base| text.contains(&format!("{base}/")))
}

/// Whether `c` can sit inside a path component, so that a prefix after it
/// is not the start of a path token.
fn inside_path(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '-' | '_' | '~')
}

/// Whether `text` names anything under `own_temp`: a prefix that starts a
/// path token and ends a whole path component.
fn names_own_temp(text: &str, own_temp: &[String]) -> bool {
    own_temp.iter().any(|prefix| {
        text.char_indices().any(|(at, _)| {
            let rest = &text[at..];
            rest.starts_with(prefix.as_str())
                && (rest[prefix.len()..].starts_with('/') || rest[prefix.len()..].starts_with('"'))
                && text[..at]
                    .chars()
                    .next_back()
                    .is_none_or(|c| !inside_path(c))
        })
    })
}

/// `bases` as strings without a trailing slash; `/` is dropped.
fn base_strings(bases: &[PathBuf]) -> Vec<String> {
    bases
        .iter()
        .map(|base| base.to_string_lossy().trim_end_matches('/').to_string())
        .filter(|text| !text.is_empty())
        .collect()
}

/// Splits `changed` into paths that fail the run and paths put down to
/// another process.
///
/// Issue #1699 asks that a test writing a real profile fails the run, and
/// issue #3563 that a change by a live session, an install or the rotator
/// does not. In order:
/// - any file other than `settings.json` (the rotator pointer
///   `.auto-switch.d/rotate/root`), and a removed or unreadable file, fail;
/// - a real `amplihack install` from another session warns: every hooks
///   path it names is a real home's installed binary in `replaced`
///   (replaced during this run), and it names nothing under any temp base.
///   This binary's tests install only under temp homes, so they cannot
///   replace those binaries;
/// - a `settings.json` fails when `own_temp` is empty, or when it names a
///   path under one of `own_temp` (this run's temp and target directories
///   and `/var/tmp`, starting a path token and ending a whole path
///   component) or a [`FIXTURE_MARKS`] literal;
/// - every other `settings.json` warns: it names nothing of this run.
///
/// With `TMPDIR` unset `own_temp` is `/tmp` itself, so a hooks path under
/// any process's `/tmp` directory fails.
fn split_by_origin(
    changed: &[PathBuf],
    own_temp: &[String],
    temp_bases: &[String],
    replaced: &[String],
) -> (Vec<PathBuf>, Vec<PathBuf>) {
    changed.iter().cloned().partition(|path| {
        if path.file_name() != Some("settings.json".as_ref()) {
            return true;
        }
        let Some((_, head)) = read_head(path) else {
            return true;
        };
        let text = String::from_utf8_lossy(&head);
        if written_by_real_install(&text, replaced, temp_bases) {
            return false;
        }
        own_temp.is_empty()
            || names_own_temp(&text, own_temp)
            || FIXTURE_MARKS.iter().any(|mark| text.contains(mark))
    })
}

/// The allow-listed files under `roots`.
fn snapshot(roots: &[PathBuf]) -> Snapshot {
    let mut files = Snapshot::new();
    for root in roots {
        let mut paths = vec![root.join(".auto-switch.d/rotate/root")];
        if let Ok(entries) = std::fs::read_dir(root) {
            for entry in entries.flatten() {
                let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
                if is_dir {
                    paths.push(entry.path().join("settings.json"));
                }
            }
        }
        for path in paths {
            if let Some(print) = fingerprint(&path) {
                files.insert(path, print);
            }
        }
    }
    files
}

/// Paths added, removed or changed between two snapshots, sorted.
fn diff_snapshots(before: &Snapshot, after: &Snapshot) -> Vec<PathBuf> {
    let mut changed: Vec<PathBuf> = before
        .iter()
        .filter(|(path, print)| after.get(*path) != Some(*print))
        .map(|(path, _)| path.clone())
        .chain(
            after
                .keys()
                .filter(|path| !before.contains_key(*path))
                .cloned(),
        )
        .collect();
    changed.sort();
    changed.dedup();
    changed
}

fn report(changed: &[PathBuf]) -> String {
    let mut text = String::from(
        "issue_1699 real-root guard: real profile root changed during this test run:\n",
    );
    for path in changed {
        text.push_str(&format!("  {}\n", path.display()));
    }
    text.push_str(RERUN_HINT);
    text
}

/// The warning for changes put down to another process.
fn report_foreign(foreign: &[PathBuf], own_temp: &[String]) -> String {
    let mut text = format!(
        "issue_1699 real-root guard: warning: changed by another process (it names nothing under {} and no test fixture path: hooks under another temp directory, a real install, or a live session or the rotator), not failing:\n",
        own_temp.join(" or ")
    );
    for path in foreign {
        text.push_str(&format!("  {}\n", path.display()));
    }
    text
}

/// The text to print for `changed`, and whether the run fails.
fn verdict(
    changed: &[PathBuf],
    own_temp: &[String],
    temp_bases: &[String],
    replaced: &[String],
) -> Option<(String, bool)> {
    if changed.is_empty() {
        return None;
    }
    let (own, foreign) = split_by_origin(changed, own_temp, temp_bases, replaced);
    let mut text = String::new();
    if !foreign.is_empty() {
        text.push_str(&report_foreign(&foreign, own_temp));
    }
    if !own.is_empty() {
        text.push_str(&report(&own));
    }
    Some((text, !own.is_empty()))
}

/// Printed after the changed paths. Settings content that names nothing of
/// this run only warns, so what still fails is a settings file naming this
/// run's temp or target directory or a fixture path, a rotator pointer
/// change, a removed or unreadable file, or any settings change when this
/// run has no temp directory of its own. Another process can still cause
/// the pointer or removal cases.
const RERUN_HINT: &str = "issue_1699 real-root guard: this fails for a settings file naming this run's \
    temp or target directory or a test fixture path, a rotator pointer change, a removed or \
    unreadable file, or any settings change when the temp directory is `/`; a rotator restart \
    or `profile remove` during the run can cause the last three; re-run the tests before \
    investigating\n";

extern "C" fn check_at_exit() {
    let result = std::panic::catch_unwind(|| {
        let baseline = BASELINE.get()?;
        let changed = diff_snapshots(&baseline.files, &snapshot(&baseline.roots));
        let replaced = replaced_since(&baseline.installed);
        verdict(
            &changed,
            &baseline.own_temp,
            &baseline.temp_bases,
            &replaced,
        )
    });
    use std::io::Write;
    match result {
        Ok(Some((text, fails))) => {
            let _ = std::io::stderr().write_all(text.as_bytes());
            if fails {
                // SAFETY: _exit ends the process at once; nothing runs after it.
                unsafe { libc::_exit(1) };
            }
        }
        Ok(None) => {}
        Err(_) => {
            let _ = std::io::stderr().write_all(
                b"issue_1699 real-root guard: exit check panicked; profile root not verified\n",
            );
        }
    }
}

/// Records the baseline and registers the exit check, once per process.
/// Does nothing in a quiet child.
fn arm() -> Option<&'static Baseline> {
    if std::env::var_os(QUIET_CHILD_ENV).is_some() {
        return None;
    }
    Some(BASELINE.get_or_init(|| {
        let roots = real_roots();
        let files = snapshot(&roots);
        let mut own_temp = temp_prefixes(&std::env::temp_dir());
        // An empty temp list keeps failing every settings change, so the
        // target and scratch-base marks are added only to a non-empty one.
        if !own_temp.is_empty() {
            for prefix in target_prefixes().into_iter().chain(scratch_prefixes()) {
                if !own_temp.contains(&prefix) {
                    own_temp.push(prefix);
                }
            }
        }
        let temp_bases = base_strings(&temp_bases());
        let installed = real_installed_hooks_bins()
            .into_iter()
            .map(|path| {
                let print = stamp(&path);
                (path, print)
            })
            .collect();
        // SAFETY: registering a plain `extern "C"` function has no
        // preconditions; it runs once, at normal process exit.
        unsafe { libc::atexit(check_at_exit) };
        Baseline {
            roots,
            files,
            own_temp,
            temp_bases,
            installed,
        }
    }))
}

/// Arms the guard before `main`, so the baseline predates every test.
#[cfg(target_os = "linux")]
#[used]
#[unsafe(link_section = ".init_array")]
static ARM_BEFORE_MAIN: extern "C" fn() = {
    extern "C" fn arm_before_main() {
        let _ = std::panic::catch_unwind(arm);
    }
    arm_before_main
};

#[test]
fn real_profile_roots_unchanged_by_this_run() {
    let Some(baseline) = arm() else { return };
    if !baseline.own_temp.is_empty() {
        for prefix in target_prefixes().into_iter().chain(scratch_prefixes()) {
            assert!(
                baseline.own_temp.contains(&prefix),
                "{prefix} missing from {:?}",
                baseline.own_temp
            );
        }
    }
    let changed = diff_snapshots(&baseline.files, &snapshot(&baseline.roots));
    let replaced = replaced_since(&baseline.installed);
    if let Some((text, fails)) = verdict(
        &changed,
        &baseline.own_temp,
        &baseline.temp_bases,
        &replaced,
    ) {
        assert!(!fails, "{text}");
        eprint!("{text}");
    }
}

#[cfg(test)]
mod fixture {
    use super::*;
    use std::fs;
    use std::os::unix::fs::symlink;

    fn root() -> (tempfile::TempDir, PathBuf) {
        let d = tempfile::tempdir().unwrap();
        let root = d.path().canonicalize().unwrap().join("profiles");
        for name in ["a", "b"] {
            fs::create_dir_all(root.join(name)).unwrap();
            fs::write(root.join(name).join("settings.json"), "{}").unwrap();
        }
        (d, root)
    }

    #[test]
    fn diff_ignores_unchanged_and_unlisted_files() {
        let (_d, root) = root();
        fs::write(root.join("a/notes.txt"), "1").unwrap();
        fs::write(root.join("a/.credentials.json"), "1").unwrap();
        fs::write(root.join("settings.json"), "{}").unwrap();
        let before = snapshot(std::slice::from_ref(&root));
        assert_eq!(before.len(), 2, "{before:?}");
        fs::write(root.join("a/notes.txt"), "2").unwrap();
        fs::write(root.join("a/.credentials.json"), "2").unwrap();
        fs::write(root.join("settings.json"), "{\"x\":1}").unwrap();
        let after = snapshot(std::slice::from_ref(&root));
        assert!(diff_snapshots(&before, &after).is_empty());
    }

    #[test]
    fn diff_detects_changed_settings() {
        let (_d, root) = root();
        let before = snapshot(std::slice::from_ref(&root));
        fs::write(root.join("b/settings.json"), "{\"hooks\":{}}").unwrap();
        let after = snapshot(std::slice::from_ref(&root));
        assert_eq!(
            diff_snapshots(&before, &after),
            vec![root.join("b/settings.json")]
        );
    }

    #[test]
    fn diff_detects_same_length_rewrite() {
        let (_d, root) = root();
        fs::write(root.join("a/settings.json"), "{\"k\":1}").unwrap();
        let before = snapshot(std::slice::from_ref(&root));
        fs::write(root.join("a/settings.json"), "{\"k\":2}").unwrap();
        let after = snapshot(std::slice::from_ref(&root));
        assert_eq!(
            diff_snapshots(&before, &after),
            vec![root.join("a/settings.json")]
        );
    }

    #[test]
    fn diff_detects_added_and_removed_settings() {
        let (_d, root) = root();
        let before = snapshot(std::slice::from_ref(&root));
        fs::remove_file(root.join("a/settings.json")).unwrap();
        fs::create_dir_all(root.join("c")).unwrap();
        fs::write(root.join("c/settings.json"), "{}").unwrap();
        let after = snapshot(std::slice::from_ref(&root));
        assert_eq!(
            diff_snapshots(&before, &after),
            vec![root.join("a/settings.json"), root.join("c/settings.json")]
        );
    }

    #[test]
    fn diff_detects_rotator_root_pointer_change() {
        let (_d, root) = root();
        fs::create_dir_all(root.join(".auto-switch.d/rotate")).unwrap();
        fs::write(root.join(".auto-switch.d/rotate/root"), "/a").unwrap();
        let before = snapshot(std::slice::from_ref(&root));
        fs::write(root.join(".auto-switch.d/rotate/root"), "/b").unwrap();
        let after = snapshot(std::slice::from_ref(&root));
        assert_eq!(
            diff_snapshots(&before, &after),
            vec![root.join(".auto-switch.d/rotate/root")]
        );
    }

    #[test]
    fn snapshot_does_not_follow_symlinks() {
        let (d, root) = root();
        let outside = d.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("settings.json"), "{}").unwrap();
        symlink(&outside, root.join("alias")).unwrap();
        fs::create_dir_all(root.join("linked")).unwrap();
        symlink(
            outside.join("settings.json"),
            root.join("linked/settings.json"),
        )
        .unwrap();
        let files = snapshot(std::slice::from_ref(&root));
        let keys: Vec<&PathBuf> = files.keys().collect();
        assert_eq!(
            keys,
            vec![&root.join("a/settings.json"), &root.join("b/settings.json")]
        );
    }

    #[test]
    fn roots_under_temp_bases_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let tmp = base.join("tmp");
        let real_home = base.join("real");
        let temp_home = tmp.join("home");
        for home in [&real_home, &temp_home] {
            fs::create_dir_all(home.join(".claude-profiles")).unwrap();
        }
        let roots = keep_real_roots(
            Some(tmp.join("home/.claude-profiles")),
            &[real_home.clone(), temp_home],
            std::slice::from_ref(&tmp),
        );
        assert_eq!(roots, vec![real_home.join(".claude-profiles")]);
    }

    #[test]
    fn missing_or_relative_roots_are_skipped() {
        let d = tempfile::tempdir().unwrap();
        let home = d.path().canonicalize().unwrap();
        fs::create_dir_all(home.join(".amplihack/claude-profiles")).unwrap();
        let roots = keep_real_roots(
            Some(PathBuf::from("relative/root")),
            std::slice::from_ref(&home),
            &[],
        );
        assert_eq!(roots, vec![home.join(".amplihack/claude-profiles")]);
    }

    fn hooks_at(dir: &Path) -> String {
        format!(
            "{{\"hooks\":{{\"Stop\":[{{\"hooks\":[{{\"command\":\"\\\"{}/.local/bin/amplihack-hooks\\\" stop\"}}]}}]}}}}",
            dir.display()
        )
    }

    /// A temp layout under a fresh directory: `own` is this run's temp
    /// directory, `other` another process's, both under the one base.
    struct Temps {
        base: PathBuf,
        own: PathBuf,
        other: PathBuf,
        own_temp: Vec<String>,
        bases: Vec<String>,
    }

    fn temps(d: &tempfile::TempDir) -> Temps {
        let base = d.path().canonicalize().unwrap().join("tmp");
        let own = base.join("own-tmp");
        let other = base.join("amplihack-workflow-2vXScw/tmp");
        fs::create_dir_all(&own).unwrap();
        Temps {
            own_temp: temp_prefixes(&own),
            bases: base_strings(std::slice::from_ref(&base)),
            base,
            own,
            other,
        }
    }

    /// The verdict for one changed `path`: whether it fails the run, and
    /// whether it landed in the own or the foreign partition.
    fn judge(path: &Path, own_temp: &[String], bases: &[String], replaced: &[String]) -> Judged {
        let changed = [path.to_path_buf()];
        let (own, foreign) = split_by_origin(&changed, own_temp, bases, replaced);
        let (_, fails) = verdict(&changed, own_temp, bases, replaced).unwrap();
        assert_eq!(fails, !own.is_empty());
        assert_eq!(own.len() + foreign.len(), 1);
        Judged {
            fails,
            own: own == changed,
            foreign: foreign == changed,
        }
    }

    #[derive(Debug, PartialEq)]
    struct Judged {
        fails: bool,
        own: bool,
        foreign: bool,
    }

    const FAILS: Judged = Judged {
        fails: true,
        own: true,
        foreign: false,
    };
    const WARNS: Judged = Judged {
        fails: false,
        own: false,
        foreign: true,
    };

    #[test]
    fn change_naming_own_temp_fails_the_run() {
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join("a/settings.json");
        fs::write(&path, hooks_at(&t.own.join(".tmpXYZ"))).unwrap();
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &[]), FAILS);
    }

    #[test]
    fn hooks_under_another_temp_tree_only_warn() {
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join("a/settings.json");
        fs::write(&path, hooks_at(&t.other.join(".tmp1417Cj"))).unwrap();
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &[]), WARNS);
    }

    #[test]
    fn rotator_root_change_fails_with_a_distinct_own_temp() {
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join(".auto-switch.d/rotate/root");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, root.display().to_string()).unwrap();
        let (text, fails) =
            verdict(std::slice::from_ref(&path), &t.own_temp, &t.bases, &[]).unwrap();
        assert!(fails, "{text}");
        // Even a temp hooks path in it does not exempt the rotator pointer.
        fs::write(&path, hooks_at(&t.other)).unwrap();
        let (_, fails) = verdict(std::slice::from_ref(&path), &t.own_temp, &t.bases, &[]).unwrap();
        assert!(fails);
    }

    #[test]
    fn settings_naming_nothing_of_this_run_only_warn() {
        // Issue #3563: a live session, the rotator or an install rewrites a
        // real profile's settings during the run.
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join("a/settings.json");
        let home = d.path().canonicalize().unwrap().join("home/user");
        for content in [
            // A rotator status line.
            "{\"statusLine\":{\"command\":\"rotator status\"}}".to_string(),
            // Real-home hooks, with no installed binary replaced.
            hooks_at(&home),
            // A path under another temp tree that is not a hooks binary.
            format!("{{\"x\":\"{}/notes\"}}", t.other.display()),
            // Settings rewritten with other content.
            "{\"model\":\"opus\"}".to_string(),
        ] {
            fs::write(&path, &content).unwrap();
            assert_eq!(judge(&path, &t.own_temp, &t.bases, &[]), WARNS, "{content}");
        }
    }

    #[test]
    fn each_mark_of_this_run_fails() {
        let (d, root) = root();
        let t = temps(&d);
        // A fake target directory outside the temp base, passed as a mark
        // the way `arm` appends `target_prefixes`.
        let target = d.path().canonicalize().unwrap().join("target");
        let mut marks = t.own_temp.clone();
        marks.extend(temp_prefixes(&target));
        marks.extend(scratch_prefixes());
        let path = root.join("a/settings.json");
        let status_line = format!(
            "{{\"statusLine\":{{\"type\":\"command\",\"command\":\"\\\"{}/debug/amplihack\\\" status\"}}}}",
            target.display()
        );
        for content in [
            hooks_at(&target.join("tmp/home")),
            status_line,
            "{\"command\":\"\\\"/opt/amplihack-test/bin/amplihack-hooks\\\" stop\"}".to_string(),
            hooks_at(&t.own.join("home")),
            // A fixture home under the scratch base `/var/tmp`.
            hooks_at(&Path::new(SCRATCH_BASE).join(".tmpAbC/home")),
        ] {
            fs::write(&path, &content).unwrap();
            assert_eq!(judge(&path, &marks, &t.bases, &[]), FAILS, "{content}");
        }
        // Without the target mark, the target-directory content names
        // nothing of this run.
        fs::write(&path, hooks_at(&target.join("tmp/home"))).unwrap();
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &[]), WARNS);
    }

    #[test]
    fn target_dir_of_takes_the_target_above_deps() {
        assert_eq!(
            target_dir_of(Path::new("/t/debug/deps/cli_integration-abc")),
            Some(PathBuf::from("/t"))
        );
        assert_eq!(
            target_dir_of(Path::new("/t/tmp/amplihack")),
            Some(PathBuf::from("/t/tmp"))
        );
        let marks = target_prefixes();
        let exe = std::env::current_exe().unwrap();
        assert!(
            marks
                .iter()
                .any(|m| exe.to_string_lossy().starts_with(&format!("{m}/"))),
            "{marks:?}"
        );
    }

    #[test]
    fn a_file_naming_both_temp_trees_fails() {
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join("a/settings.json");
        let both = format!("{}{}", hooks_at(&t.other), hooks_at(&t.own));
        fs::write(&path, both).unwrap();
        let (_, fails) = verdict(std::slice::from_ref(&path), &t.own_temp, &t.bases, &[]).unwrap();
        assert!(fails);
    }

    #[test]
    fn own_temp_equal_to_the_base_exempts_nothing() {
        // TMPDIR unset: this run's temp directory is the base itself.
        let (d, root) = root();
        let t = temps(&d);
        let own_temp = temp_prefixes(&t.base);
        let path = root.join("a/settings.json");
        fs::write(&path, hooks_at(&t.other)).unwrap();
        let (_, fails) = verdict(std::slice::from_ref(&path), &own_temp, &t.bases, &[]).unwrap();
        assert!(fails);
    }

    #[test]
    fn own_temp_must_match_a_whole_path_component() {
        let (d, root) = root();
        let t = temps(&d);
        let path = root.join("a/settings.json");
        let sibling = t.base.join(format!(
            "{}other/.tmpXYZ",
            t.own.file_name().unwrap().to_string_lossy()
        ));
        fs::write(&path, hooks_at(&sibling)).unwrap();
        let (own_changes, foreign) =
            split_by_origin(std::slice::from_ref(&path), &t.own_temp, &t.bases, &[]);
        assert!(own_changes.is_empty());
        assert_eq!(foreign, vec![path]);
    }

    #[test]
    fn own_temp_must_start_a_path_token() {
        // `TMPDIR` unset: the only temp mark is `/tmp`.
        let (d, root) = root();
        let t = temps(&d);
        let own_temp = vec!["/tmp".to_string()];
        let path = root.join("a/settings.json");
        for content in [
            "{\"env\":{\"X\":\"/var/tmp/x\"}}".to_string(),
            "{\"env\":{\"X\":\"/home/user/.local/share/runtime/tmp/x\"}}".to_string(),
        ] {
            fs::write(&path, &content).unwrap();
            assert_eq!(judge(&path, &own_temp, &t.bases, &[]), WARNS, "{content}");
        }
        // A path of this run under `/tmp` still fails, quoted or after a
        // separator.
        for content in [
            hooks_at(Path::new("/tmp/.tmpXYZ/home")),
            "{\"env\":{\"PATH\":\"/usr/bin:/tmp/.tmpXYZ/bin\"}}".to_string(),
        ] {
            fs::write(&path, &content).unwrap();
            assert_eq!(judge(&path, &own_temp, &t.bases, &[]), FAILS, "{content}");
        }
    }

    #[test]
    fn removed_file_or_empty_own_temp_fails_the_run() {
        let (d, root) = root();
        let t = temps(&d);
        let removed = root.join("a/settings.json");
        fs::remove_file(&removed).unwrap();
        let (_, fails) =
            verdict(std::slice::from_ref(&removed), &t.own_temp, &t.bases, &[]).unwrap();
        assert!(fails);
        let kept = root.join("b/settings.json");
        fs::write(&kept, hooks_at(&t.other)).unwrap();
        let (_, fails) = verdict(std::slice::from_ref(&kept), &[], &t.bases, &[]).unwrap();
        assert!(fails);
        assert!(verdict(&[], &t.own_temp, &t.bases, &[]).is_none());
    }

    /// A real home with an installed hooks binary, outside the temp base.
    fn real_home(d: &tempfile::TempDir) -> (PathBuf, PathBuf) {
        let home = d.path().canonicalize().unwrap().join("home/user");
        let bin = home.join(".local/bin").join(HOOKS_BIN);
        fs::create_dir_all(bin.parent().unwrap()).unwrap();
        fs::write(&bin, "old").unwrap();
        (home, bin)
    }

    #[test]
    fn a_real_install_during_the_run_only_warns() {
        let (d, root) = root();
        let t = temps(&d);
        let (home, bin) = real_home(&d);
        let path = root.join("a/settings.json");
        fs::write(&path, hooks_at(&home)).unwrap();
        let replaced = vec![bin.to_string_lossy().into_owned()];
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &replaced), WARNS);
        // Without the binary replaced it names nothing of this run.
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &[]), WARNS);
        // The install rule does not need an own temp.
        assert_eq!(judge(&path, &[], &t.bases, &replaced), WARNS);
        // With no own temp and no binary replaced, it fails.
        assert_eq!(judge(&path, &[], &t.bases, &[]), FAILS);
    }

    #[test]
    fn a_replaced_binary_does_not_cover_own_temp_paths() {
        let (d, root) = root();
        let t = temps(&d);
        let (home, bin) = real_home(&d);
        let replaced = vec![bin.to_string_lossy().into_owned()];
        let path = root.join("a/settings.json");
        let other_home = d.path().canonicalize().unwrap().join("home/other");
        // A hooks path under this run's temp directory fails.
        fs::write(&path, format!("{}{}", hooks_at(&home), hooks_at(&t.own))).unwrap();
        assert_eq!(judge(&path, &t.own_temp, &t.bases, &replaced), FAILS);
        // Content that names nothing of this run warns, install or not.
        for content in [
            format!("{}{}", hooks_at(&home), hooks_at(&other_home)),
            format!(
                "{}{{\"x\":\"{}/notes\"}}",
                hooks_at(&home),
                t.other.display()
            ),
            "{\"statusLine\":{\"command\":\"rotator status\"}}".to_string(),
        ] {
            fs::write(&path, &content).unwrap();
            assert_eq!(
                judge(&path, &t.own_temp, &t.bases, &replaced),
                WARNS,
                "{content}"
            );
        }
        // The rotator pointer is never exempt.
        let pointer = root.join(".auto-switch.d/rotate/root");
        fs::create_dir_all(pointer.parent().unwrap()).unwrap();
        fs::write(&pointer, hooks_at(&home)).unwrap();
        assert_eq!(judge(&pointer, &t.own_temp, &t.bases, &replaced), FAILS);
    }

    #[test]
    fn replaced_since_reports_only_replaced_binaries() {
        let d = tempfile::tempdir().unwrap();
        let (_home, bin) = real_home(&d);
        let kept = d.path().canonicalize().unwrap().join("kept");
        fs::write(&kept, "same").unwrap();
        let missing = d.path().join("missing");
        let added = d.path().canonicalize().unwrap().join("added");
        let installed = vec![
            (bin.clone(), stamp(&bin)),
            (kept.clone(), stamp(&kept)),
            (missing.clone(), stamp(&missing)),
            (added.clone(), stamp(&added)),
        ];
        assert!(replaced_since(&installed).is_empty());
        // An install writes a new file and renames it over the old one.
        let staged = bin.with_extension("new");
        fs::write(&staged, "new").unwrap();
        fs::rename(&staged, &bin).unwrap();
        fs::write(&added, "new").unwrap();
        assert_eq!(
            replaced_since(&installed),
            vec![
                bin.to_string_lossy().into_owned(),
                added.to_string_lossy().into_owned()
            ]
        );
    }

    #[test]
    fn installed_hooks_bins_skip_temp_and_relative_homes() {
        let d = tempfile::tempdir().unwrap();
        let base = d.path().canonicalize().unwrap();
        let tmp = base.join("tmp");
        let real = base.join("real");
        for home in [&real, &tmp.join("home")] {
            fs::create_dir_all(home).unwrap();
        }
        let bins = installed_hooks_bins(
            &[
                real.clone(),
                tmp.join("home"),
                PathBuf::from("relative"),
                real.clone(),
            ],
            std::slice::from_ref(&tmp),
        );
        assert_eq!(bins, vec![real.join(".local/bin").join(HOOKS_BIN)]);
    }

    #[test]
    fn temp_prefixes_drop_root_and_trailing_slash() {
        assert!(temp_prefixes(Path::new("/")).is_empty());
        let d = tempfile::tempdir().unwrap();
        let canonical = d.path().canonicalize().unwrap();
        let with_slash = PathBuf::from(format!("{}/", canonical.display()));
        assert_eq!(
            temp_prefixes(&with_slash),
            vec![canonical.to_string_lossy().into_owned()]
        );
    }

    #[test]
    fn report_names_each_changed_path() {
        let text = report(&[PathBuf::from("/r/a/settings.json")]);
        assert_eq!(
            text,
            format!(
                "issue_1699 real-root guard: real profile root changed during this \
                 test run:\n  /r/a/settings.json\n{RERUN_HINT}"
            )
        );
        assert!(RERUN_HINT.starts_with("issue_1699 real-root guard: "));
        assert!(RERUN_HINT.contains("re-run the tests before investigating"));
    }
}
