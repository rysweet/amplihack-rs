//! Unit tests for `run_dir.rs` (issue #1808, C2, D2, D4, R3).
//!
//! Wire with, at the end of `run_dir.rs`:
//! `#[cfg(test)] #[path = "tests_run_dir.rs"] mod tests;`
//!
//! Contract:
//! - `pub(crate) fn new_run_id() -> String`: a lowercase UUID v4;
//! - `pub(crate) fn runtime_dir_for(work_root: &Path, run_id: &str) -> PathBuf`:
//!   `<root>/runs/<id>/runtime`, or `<root>/r/<first 12 hex digits>` when
//!   `<that>/tmp` would be longer than 80 bytes;
//! - `pub(crate) struct RuntimeGuard` with `RuntimeGuard::new(path: PathBuf)`;
//!   dropping it (also during unwinding) removes the folder;
//! - `pub(crate) fn parse_start_ticks(stat: &str) -> Option<u64>`: field 22 of
//!   `/proc/<pid>/stat`, read from the fields after the last `)`;
//! - `pub(crate) enum OwnedKind { Worktree, Target }` and
//!   `pub(crate) struct OwnedPath { pub kind: OwnedKind, pub path: PathBuf,
//!   pub branch: Option<String> }`;
//! - `pub(crate) fn parse_owned_paths(bytes: &[u8]) -> Vec<OwnedPath>`: reads
//!   at most 10 000 lines, ignores malformed, relative, unknown-kind and
//!   control-character lines; an empty or missing branch is `None`.

use super::*;
use std::path::{Path, PathBuf};

#[test]
fn run_ids_are_unique_lowercase_uuid_v4() {
    let a = new_run_id();
    let b = new_run_id();
    assert_ne!(a, b);
    let parsed = uuid::Uuid::parse_str(&a).unwrap();
    assert_eq!(parsed.get_version_num(), 4);
    assert_eq!(a, a.to_lowercase());
    assert_eq!(a.len(), 36);
}

#[test]
fn runtime_dir_uses_run_folder_when_short_enough() {
    let id = "3f0c9a52-6d1e-4b8a-9f57-2c41d0e7a6b3";
    let root = Path::new("/w");
    assert_eq!(
        runtime_dir_for(root, id),
        PathBuf::from(format!("/w/runs/{id}/runtime"))
    );
}

#[test]
fn runtime_dir_falls_back_to_short_form_over_80_bytes() {
    let id = "3f0c9a52-6d1e-4b8a-9f57-2c41d0e7a6b3";
    let root = PathBuf::from(format!("/home/{}/.amplihack/work", "u".repeat(30)));
    let dir = runtime_dir_for(&root, id);
    assert_eq!(dir, root.join("r/3f0c9a526d1e"));
    assert!(dir.join("tmp").as_os_str().len() <= 80);
}

#[test]
fn runtime_dir_boundary_is_80_bytes_of_runtime_tmp() {
    let id = "3f0c9a52-6d1e-4b8a-9f57-2c41d0e7a6b3";
    // "/runs/" + 36 + "/runtime/tmp" = 54 bytes after the root.
    let exact = PathBuf::from(format!("/{}", "a".repeat(80 - 54 - 1)));
    assert!(runtime_dir_for(&exact, id).starts_with(exact.join("runs")));
    let over = PathBuf::from(format!("/{}", "a".repeat(80 - 54)));
    assert!(runtime_dir_for(&over, id).starts_with(over.join("r")));
}

#[test]
fn runtime_guard_removes_folder_on_drop_and_on_panic() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("runtime");
    std::fs::create_dir_all(dir.join("tmp/nested")).unwrap();
    drop(RuntimeGuard::new(dir.clone()).unwrap());
    assert!(!dir.exists());

    std::fs::create_dir_all(dir.join("tmp")).unwrap();
    let d = dir.clone();
    let result = std::panic::catch_unwind(move || {
        let _guard = RuntimeGuard::new(d).unwrap();
        panic!("step blew up");
    });
    assert!(result.is_err());
    assert!(!dir.exists(), "removed during unwinding");
}

#[test]
fn start_ticks_parse_after_last_paren() {
    let fields_after = "S 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 987654 20";
    let plain = format!("4242 (sleep) {fields_after}");
    assert_eq!(parse_start_ticks(&plain), Some(987654));
    let tricky = format!("4242 (a) b) (c d) {fields_after}");
    assert_eq!(parse_start_ticks(&tricky), Some(987654));
    assert_eq!(parse_start_ticks("4242 (x) S 1 2"), None);
    assert_eq!(parse_start_ticks("garbage"), None);
}

#[test]
fn owned_paths_parse_three_and_two_field_lines() {
    let text = b"worktree\t/w/worktrees/r-1a2b3c4d/feat/x\tfeat/x\n\
                 target\t/w/targets/t1\t\n\
                 target\t/w/targets/t2\n";
    let parsed = parse_owned_paths(text);
    assert_eq!(parsed.len(), 3);
    assert!(matches!(parsed[0].kind, OwnedKind::Worktree));
    assert_eq!(
        parsed[0].path,
        PathBuf::from("/w/worktrees/r-1a2b3c4d/feat/x")
    );
    assert_eq!(parsed[0].branch.as_deref(), Some("feat/x"));
    assert!(matches!(parsed[1].kind, OwnedKind::Target));
    assert_eq!(parsed[1].branch, None);
    assert_eq!(parsed[2].path, PathBuf::from("/w/targets/t2"));
    assert_eq!(parsed[2].branch, None);
}

#[test]
fn owned_paths_ignore_malformed_lines() {
    let text = b"bogus\t/w/x\t\n\
                 target\trelative/path\t\n\
                 target\n\
                 \n\
                 target\t/w/a\x07b\t\n\
                 worktree\t/w/ok\tok\n\
                 \xff\xfe\t/w/y\t\n";
    let parsed = parse_owned_paths(text);
    assert_eq!(parsed.len(), 1, "only the valid line survives");
    assert_eq!(parsed[0].path, PathBuf::from("/w/ok"));
}

#[test]
fn owned_paths_are_capped_at_10000_lines() {
    let mut text = Vec::new();
    for i in 0..10_050 {
        text.extend_from_slice(format!("target\t/w/targets/t{i}\t\n").as_bytes());
    }
    assert_eq!(parse_owned_paths(&text).len(), 10_000);
}

// ----- issue #2039: five-field target lines (D2) -------------------------------
//
// Contract:
// - `pub(crate) enum TargetOrigin { Created, Reused }` with
//   `as_str()` -> "created" / "reused";
// - `pub(crate) struct TargetRecord { pub origin: TargetOrigin,
//   pub checkout: PathBuf }`;
// - `OwnedPath` gains `pub target: Option<TargetRecord>`. `Some` only when
//   `kind == Target` and `branch == None`;
// - `parse_owned_paths` accepts 2 or 3 fields (legacy, `target: None`) and
//   exactly 5 fields `target<TAB><abs path><TAB><TAB><origin><TAB><abs checkout>`.
//   Every other shape is dropped, never repaired;
// - `format_owned_line` writes a parsed line back byte for byte.

fn one(line: &[u8]) -> Vec<OwnedPath> {
    parse_owned_paths(line)
}

#[test]
fn five_field_target_lines_parse_with_origin_and_checkout() {
    let text = b"target\t/w/targets/amplihack-precommit-target-0123456789ab\t\tcreated\t/w/worktrees/r-1/feat/x\n\
                 target\t/c/amplihack/amplihack-precommit-target-abcdef012345\t\treused\t/src/repo\n";
    let parsed = parse_owned_paths(text);
    assert_eq!(parsed.len(), 2, "{parsed:?}");

    assert_eq!(parsed[0].kind, OwnedKind::Target);
    assert_eq!(parsed[0].branch, None);
    let rec = parsed[0].target.as_ref().expect("record");
    assert_eq!(rec.origin, TargetOrigin::Created);
    assert_eq!(rec.checkout, PathBuf::from("/w/worktrees/r-1/feat/x"));

    let rec = parsed[1].target.as_ref().expect("record");
    assert_eq!(rec.origin, TargetOrigin::Reused);
    assert_eq!(rec.checkout, PathBuf::from("/src/repo"));
    assert_eq!(TargetOrigin::Created.as_str(), "created");
    assert_eq!(TargetOrigin::Reused.as_str(), "reused");
}

#[test]
fn legacy_lines_have_no_target_record() {
    let parsed = parse_owned_paths(
        b"target\t/w/targets/t1\t\ntarget\t/w/targets/t2\nworktree\t/w/wt/a\tfeat/a\n",
    );
    assert_eq!(parsed.len(), 3);
    assert!(parsed.iter().all(|o| o.target.is_none()), "{parsed:?}");
}

#[test]
fn every_accepted_shape_round_trips_byte_for_byte() {
    for line in [
        &b"target\t/w/targets/t1\t\n"[..],
        b"worktree\t/w/wt/a\tfeat/a\n",
        b"worktree\t/w/wt/b\t\n",
        b"target\t/w/targets/amplihack-precommit-target-0123456789ab\t\tcreated\t/w/wt/a\n",
        b"target\t/w/targets/amplihack-precommit-target-0123456789ab\t\treused\t/src/repo\n",
        "target\t/w/targets/t\u{e9}\t\treused\t/src/r\u{e9}po with space\n".as_bytes(),
    ] {
        let parsed = one(line);
        assert_eq!(parsed.len(), 1, "{:?}", String::from_utf8_lossy(line));
        assert_eq!(
            format_owned_line(&parsed[0]),
            line,
            "{:?}",
            String::from_utf8_lossy(line)
        );
    }
}

#[test]
fn two_field_legacy_line_is_kept_by_format() {
    // A 2-field line is written back as the equivalent 3-field form, which
    // the parser reads the same way.
    let parsed = one(b"target\t/w/targets/t2\n");
    let again = parse_owned_paths(&format_owned_line(&parsed[0]));
    assert_eq!(again, parsed);
}

#[test]
fn malformed_five_field_shapes_are_dropped() {
    for bad in [
        // 4 fields
        &b"target\t/w/targets/t\t\tcreated\n"[..],
        // 6 fields
        b"target\t/w/targets/t\t\tcreated\t/w/wt/a\textra\n",
        // unknown or empty origin
        b"target\t/w/targets/t\t\tadopted\t/w/wt/a\n",
        b"target\t/w/targets/t\t\tCreated\t/w/wt/a\n",
        b"target\t/w/targets/t\t\t\t/w/wt/a\n",
        // relative or empty checkout
        b"target\t/w/targets/t\t\tcreated\trelative/checkout\n",
        b"target\t/w/targets/t\t\tcreated\t\n",
        // relative target path
        b"target\trel/t\t\tcreated\t/w/wt/a\n",
        // worktree with five fields
        b"worktree\t/w/wt/a\t\tcreated\t/w/wt/a\n",
        // target with a branch and five fields
        b"target\t/w/targets/t\tfeat/x\tcreated\t/w/wt/a\n",
        // control characters in the checkout
        b"target\t/w/targets/t\t\tcreated\t/w/wt/a\x07b\n",
        b"target\t/w/targets/t\t\tcreated\t/w/wt/a\rb\n",
        // invalid UTF-8 in the origin
        b"target\t/w/targets/t\t\t\xff\t/w/wt/a\n",
    ] {
        assert!(
            one(bad).is_empty(),
            "must be dropped: {:?}",
            String::from_utf8_lossy(bad)
        );
    }
}

#[test]
fn a_dropped_line_does_not_hide_its_neighbours() {
    let text = b"target\t/w/targets/a\t\tcreated\n\
                 target\t/w/targets/b\t\tcreated\t/w/wt/b\n\
                 target\t/w/targets/c\t\n";
    let parsed = parse_owned_paths(text);
    let paths: Vec<_> = parsed.iter().map(|o| o.path.clone()).collect();
    assert_eq!(
        paths,
        vec![PathBuf::from("/w/targets/b"), PathBuf::from("/w/targets/c")]
    );
}

#[test]
fn five_field_lines_count_toward_the_10000_line_cap() {
    let mut text = Vec::new();
    for i in 0..10_050 {
        text.extend_from_slice(
            format!("target\t/w/targets/t{i}\t\treused\t/w/wt/{i}\n").as_bytes(),
        );
    }
    let parsed = parse_owned_paths(&text);
    assert_eq!(parsed.len(), 10_000);
    assert!(parsed.iter().all(|o| o.target.is_some()));
}

/// Issue #2096: a dry run's workspace keeps no record. Recording an attempt
/// is a no-op that succeeds, it has no run folder, and finishing removes
/// its temporary folder.
#[test]
fn a_dry_runtime_records_attempts_as_a_no_op_and_removes_its_folder() {
    let mut workspace = RunWorkspace::dry_runtime().expect("dry runtime");
    let runtime = workspace.runtime_dir().to_path_buf();
    assert!(runtime.is_dir());
    assert!(workspace.run_dir().is_none(), "a dry run has no run folder");
    workspace
        .record_attempt_checked("dry-attempt")
        .expect("a dry run records nothing and must not fail");
    workspace
        .finish_checked(Outcome::Success, Vec::new(), None, false)
        .expect("finish dry runtime");
    assert!(!runtime.exists(), "{} was left behind", runtime.display());
}

// ----- issue #2486: a runtime folder in use is kept; tmp/ is re-created --------
//
// Contract:
// - `pub(crate) enum RuntimeRemoval { Removed, KeptInUse }` (`Debug`,
//   `PartialEq`; issue #2785 adds `KeptUnsavedWork`, see the section at the
//   end of this file, and issue #2935 adds `KeptUseUnknown`);
//   `RuntimeGuard::remove(self) -> Result<RuntimeRemoval>`;
//   a failed removal or a replaced folder (issue #2096) is an `Err`.
//   A missing folder counts as `Removed`.
// - `RuntimeGuard` takes one fresh `ProcScan` of its `ProcessView` and keeps the
//   folder when a process has its working folder, an open file or
//   TMPDIR/TMP/TEMP under it, and also when the view cannot see processes at
//   all. `Drop` does the same.
// - `RunWorkspace::prepare_attempt(&self) -> anyhow::Result<()>` re-creates a
//   missing `<runtime>/tmp` and `<runtime>/artifacts` (mode 0700), accepts a
//   real folder as it is, and refuses a symlink or a file there with an error
//   naming the path and "refusing to launch the step".
//
// Issue #2935: no test here starts a process or reads `/proc`. A test of what
// `RuntimeGuard` decides writes its own table in memory (`FakeProcesses`): each
// held path stands for the working folder, an open file or a TMPDIR value of
// some process. That the host's view turns a process table into those paths
// is tested once, against a synthetic table, in `host_view` below.

use crate::commands::cleanup::procs::{FakeProcesses, HostProcesses, ProcessView};
use crate::test_support::proc::fake_proc_scope;
use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

fn runtime_with_tmp() -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let rt = tmp.path().join("runtime");
    std::fs::create_dir_all(rt.join("tmp")).unwrap();
    std::fs::create_dir_all(rt.join("artifacts")).unwrap();
    std::fs::write(rt.join("tmp/scratch"), "x").unwrap();
    (tmp, rt)
}

/// What the release of `rt` does when it sees the processes of `view`.
fn remove_seen_by(rt: &Path, view: &Arc<FakeProcesses>) -> RuntimeRemoval {
    RuntimeGuard::seen_by(rt.to_path_buf(), view.clone())
        .unwrap()
        .remove()
        .unwrap()
}

#[test]
fn runtime_guard_keeps_folder_held_by_child_then_removes_after_exit() {
    let (_tmp, rt) = runtime_with_tmp();
    let view = FakeProcesses::seen();
    view.hold(&rt.join("tmp"));

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptInUse);
    assert!(
        rt.join("tmp/scratch").is_file(),
        "a folder in use is left in place, contents and all"
    );

    view.release();
    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::Removed);
    assert!(!rt.exists(), "removed once the holder has exited");
}

#[test]
fn runtime_guard_drop_also_keeps_a_folder_in_use() {
    let (_tmp, rt) = runtime_with_tmp();
    let view = FakeProcesses::seen();
    view.hold(&rt.join("tmp"));

    drop(RuntimeGuard::seen_by(rt.clone(), view.clone()).unwrap());
    assert!(rt.join("tmp").is_dir(), "Drop must check too");

    view.release();
    drop(RuntimeGuard::seen_by(rt.clone(), view).unwrap());
    assert!(!rt.exists(), "Drop removes the folder once it is free");
}

/// A process whose only link to the folder is TMPDIR in its environment (its
/// working folder elsewhere, nothing open) still keeps it: a killed run's
/// child may have nothing open between writes. The held path is the value of
/// the variable, a folder inside `runtime/` and not `runtime/` itself.
#[test]
fn runtime_guard_keeps_folder_named_only_by_a_tmpdir_variable() {
    let (tmp, rt) = runtime_with_tmp();
    let view = FakeProcesses::seen();
    view.hold(tmp.path());
    view.hold(&rt.join("tmp"));

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptInUse);
    assert!(rt.is_dir());
}

/// An open file under the folder keeps it: the held path is the file.
#[test]
fn runtime_guard_keeps_folder_with_a_file_open_in_it() {
    let (tmp, rt) = runtime_with_tmp();
    let view = FakeProcesses::seen();
    view.hold(tmp.path());
    view.hold(&rt.join("tmp/scratch"));

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptInUse);
    assert!(rt.join("tmp/scratch").is_file());
}

/// A process in a sibling whose name only starts with the folder's name
/// (`runtime-sib`) does not keep `runtime`.
#[test]
fn runtime_guard_ignores_a_sibling_with_a_longer_name() {
    let (tmp, rt) = runtime_with_tmp();
    let sibling = tmp.path().join("runtime-sib");
    std::fs::create_dir_all(&sibling).unwrap();
    let view = FakeProcesses::seen();
    view.hold(&sibling);

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::Removed);
    assert!(!rt.exists());
    assert!(sibling.is_dir(), "the sibling is never touched");
}

#[test]
fn runtime_guard_with_no_users_removes_and_missing_counts_as_removed() {
    let (_tmp, rt) = runtime_with_tmp();
    let view = FakeProcesses::seen();
    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::Removed);
    assert!(!rt.exists());
    // Issue #2096: a guard is only made for an existing folder, so the folder
    // goes away after the guard was made.
    std::fs::create_dir(&rt).unwrap();
    let release = RuntimeGuard::seen_by(rt.clone(), view).unwrap();
    std::fs::remove_dir(&rt).unwrap();
    assert_eq!(
        release.remove().unwrap(),
        RuntimeRemoval::Removed,
        "a folder that is already gone is not a failure"
    );
}

/// Issue #2935, the owner's decision: where running processes cannot be seen
/// (a system without `/proc`, as macOS is), the release cannot tell whether
/// the folder is in use, so it keeps it, untouched, and says so. Before, it
/// removed the folder.
#[test]
fn a_folder_whose_use_cannot_be_seen_is_kept_and_reported() {
    let (_tmp, rt) = runtime_with_tmp();
    let locked = rt.join("tmp/ro0500");
    std::fs::create_dir(&locked).unwrap();
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o500)).unwrap();
    let view = FakeProcesses::unseen();

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptUseUnknown);
    assert!(rt.join("tmp/scratch").is_file(), "kept, contents and all");
    assert_eq!(
        std::fs::metadata(&locked).unwrap().permissions().mode() & 0o777,
        0o500,
        "a folder that is kept is not changed"
    );
    drop(RuntimeGuard::seen_by(rt.clone(), view).unwrap());
    assert!(rt.is_dir(), "Drop keeps it too");
    std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();

    let line = use_unknown_line(&rt);
    assert!(line.contains(&format!("{rt:?}")), "{line}");
    for part in [
        "running processes cannot be seen",
        "leaving it in place",
        "delete it by hand",
    ] {
        assert!(line.contains(part), "{line:?} lacks {part:?}");
    }
}

/// The three answers of a scan, in the words a cleanup report uses. "Cannot
/// tell" has its own line: on a system without `/proc` it is the reason for
/// every folder, and "in use" there would name a process that may not exist.
#[test]
fn a_report_says_in_use_only_for_a_folder_a_process_is_seen_to_hold() {
    use crate::commands::cleanup::procs::{ProcScan, Use};
    let (_tmp, rt) = runtime_with_tmp();

    let seen = FakeProcesses::seen();
    assert_eq!(ProcScan::of(seen.as_ref()).judge(&rt), Use::Free);
    assert_eq!(ProcScan::of(seen.as_ref()).keep_reason(&rt), None);

    seen.hold(&rt.join("tmp"));
    assert_eq!(ProcScan::of(seen.as_ref()).judge(&rt), Use::Held);
    assert_eq!(
        ProcScan::of(seen.as_ref()).keep_reason(&rt),
        Some("in use by a running process")
    );

    let unseen = FakeProcesses::unseen();
    assert_eq!(ProcScan::of(unseen.as_ref()).judge(&rt), Use::Unknown);
    assert_eq!(
        ProcScan::of(unseen.as_ref()).keep_reason(&rt),
        Some("running processes cannot be seen on this system")
    );
}

/// The host's view of a process table, read from a synthetic one the test
/// writes: no process is started and the host's table is not read.
mod host_view {
    use super::*;
    use crate::test_support::proc::FAKE_PID_BASE;
    use std::os::unix::fs::symlink;

    /// The paths the host's view reports for one synthetic process with the
    /// given working folder, environment and open files, sorted: a folder
    /// is listed in no fixed order.
    fn held_by(cwd: Option<&Path>, environ: &[(&str, &str)], open: &[&Path]) -> Vec<PathBuf> {
        let procs = fake_proc_scope();
        let entry = procs.fake.process(FAKE_PID_BASE + 1);
        entry.environ(environ);
        if let Some(cwd) = cwd {
            symlink(cwd, entry.path().join("cwd")).unwrap();
        }
        std::fs::create_dir(entry.path().join("fd")).unwrap();
        for (n, target) in open.iter().enumerate() {
            symlink(target, entry.path().join("fd").join((n + 3).to_string())).unwrap();
        }
        let mut held = HostProcesses
            .held_paths()
            .expect("a table that can be read");
        held.sort();
        held
    }

    #[test]
    fn a_working_folder_an_open_file_and_each_temp_variable_are_held() {
        let cases: [(&str, &str); 3] = [("TMPDIR", "/t/a"), ("TMP", "/t/b"), ("TEMP", "/t/c")];
        for (key, value) in cases {
            assert_eq!(held_by(None, &[(key, value)], &[]), [PathBuf::from(value)]);
        }
        assert_eq!(
            held_by(Some(Path::new("/w/cwd")), &[], &[]),
            [PathBuf::from("/w/cwd")]
        );
        assert_eq!(
            held_by(None, &[], &[Path::new("/o/file"), Path::new("/o/other")]),
            [PathBuf::from("/o/file"), PathBuf::from("/o/other")]
        );
    }

    #[test]
    fn other_variables_relative_values_and_non_path_descriptors_are_not_held() {
        let none: [PathBuf; 0] = [];
        assert_eq!(
            held_by(
                None,
                &[
                    ("HOME", "/t/home"),
                    ("TMPDIR", "relative"),
                    ("XTMP", "/t/x")
                ],
                &[Path::new("pipe:[42]"), Path::new("socket:[7]")],
            ),
            none
        );
    }

    #[test]
    fn this_process_and_entries_that_are_not_pids_are_skipped() {
        let procs = fake_proc_scope();
        // `self` is seeded by the fixture; a named entry holds a folder too.
        let named = procs.path().join("sys");
        std::fs::create_dir(&named).unwrap();
        symlink("/w/named", named.join("cwd")).unwrap();
        let own = procs.path().join(std::process::id().to_string());
        std::fs::create_dir(&own).unwrap();
        symlink("/w/own", own.join("cwd")).unwrap();
        let none: [PathBuf; 0] = [];
        assert_eq!(HostProcesses.held_paths().unwrap(), none);
    }

    /// With no table to read, the host's view has no answer. This is what the
    /// product gets on a system without `/proc`.
    #[test]
    fn a_table_that_cannot_be_read_gives_no_view() {
        let procs = fake_proc_scope();
        std::fs::remove_dir_all(procs.path()).unwrap();
        assert_eq!(HostProcesses.held_paths(), None);
    }
}

fn scoped_workspace(base: &Path) -> RunWorkspace {
    let work = WorkRoot {
        path: base.join("work"),
        explicit: true,
    };
    let (scope, guard) = RunScope::begin(work, "issue-2486", base).unwrap();
    RunWorkspace::Scoped {
        scope: Box::new(scope),
        guard,
    }
}

fn mode(path: &Path) -> u32 {
    std::fs::symlink_metadata(path)
        .unwrap()
        .permissions()
        .mode()
        & 0o7777
}

#[test]
fn prepare_attempt_recreates_missing_tmp_and_artifacts() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::remove_dir_all(rt.join("tmp")).unwrap();
    std::fs::remove_dir_all(rt.join("artifacts")).unwrap();

    ws.prepare_attempt().expect("prepare_attempt");
    for name in ["tmp", "artifacts"] {
        assert!(rt.join(name).is_dir(), "{name} re-created");
        assert_eq!(mode(&rt.join(name)), 0o700, "{name} mode");
    }
    // Same path every attempt: the env still names it.
    let env = ws.env();
    let tmpdir = env.iter().find(|(k, _)| *k == "TMPDIR").unwrap();
    assert_eq!(PathBuf::from(&tmpdir.1), rt.join("tmp"));
}

/// The whole runtime folder gone (another sweep or a stray `rm -rf`): the
/// next attempt still gets an existing TMPDIR at the same path.
#[test]
fn prepare_attempt_recreates_a_runtime_folder_removed_entirely() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::remove_dir_all(&rt).unwrap();

    ws.prepare_attempt().expect("prepare_attempt");
    assert!(rt.join("tmp").is_dir());
    assert!(rt.join("artifacts").is_dir());
    assert_eq!(mode(&rt), 0o700, "re-created runtime folder mode");

    // The guard adopted the folder it re-created (issue #2096 identity), so
    // finishing the run still removes it and does not fail the run.
    ws.finish_checked(Outcome::Success, Vec::new(), None, false)
        .expect("finish after re-creating the runtime folder");
    assert!(!rt.exists(), "{} was left behind", rt.display());
}

/// Issue #2096 with #2486: a runtime folder replaced by another folder is
/// not this run's any more. The next attempt refuses to launch the step,
/// and the replacement is neither adopted nor removed.
#[test]
fn prepare_attempt_refuses_a_replaced_runtime_folder() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::remove_dir_all(&rt).unwrap();
    std::fs::create_dir_all(rt.join("tmp")).unwrap();
    std::fs::write(rt.join("tmp/keep"), "x").unwrap();

    let err = format!("{:#}", ws.prepare_attempt().expect_err("must refuse"));
    assert!(err.contains("refusing to launch the step"), "{err}");
    let err = ws
        .finish_checked(Outcome::Success, Vec::new(), None, false)
        .expect_err("a replaced runtime folder fails the run");
    let err = format!("{err:#}");
    assert!(err.contains("runtime resource identity changed"), "{err}");
    assert!(rt.join("tmp/keep").is_file(), "replacement was removed");
}

/// Issue #2676: a runtime folder that cannot be vouched for fails the run.
/// The end-of-run sweep still removes what an ended run left, and leaves the
/// replacement that the error calls retained.
#[test]
fn finish_sweeps_and_keeps_the_replaced_runtime_folder() {
    use crate::test_support::{EnvGuard, env_lock};
    let _env = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    let _sweep_on = EnvGuard::unset(["AMPLIHACK_CLEANUP_ON_EXIT"]);
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    // Another run that ended without removing its runtime folder.
    let mut other = scoped_workspace(base.path());
    let left = other.runtime_dir().to_path_buf();
    let RunWorkspace::Scoped { scope, guard } = &mut other else {
        unreachable!()
    };
    scope.report.ended_at = Some(now_rfc3339());
    scope.write_report().unwrap();
    guard.path = None;

    let ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::rename(&rt, base.path().join("moved")).unwrap();
    std::fs::create_dir(&rt).unwrap();
    std::fs::write(rt.join("notes.txt"), "not made by the run").unwrap();

    let err = ws
        .finish_checked(Outcome::Success, Vec::new(), None, true)
        .expect_err("a replaced runtime folder fails the run");

    assert!(format!("{err:#}").contains("replacement retained at"));
    assert!(rt.join("notes.txt").is_file(), "replacement was removed");
    assert!(!left.exists(), "the end-of-run sweep was skipped");
}

#[test]
fn prepare_attempt_keeps_an_existing_tmp_and_its_contents() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::write(rt.join("tmp/from-attempt-1"), "kept").unwrap();

    ws.prepare_attempt().expect("prepare_attempt");
    assert_eq!(
        std::fs::read_to_string(rt.join("tmp/from-attempt-1")).unwrap(),
        "kept",
        "a retry reuses its scratch space"
    );
}

#[test]
fn prepare_attempt_refuses_symlinked_tmp_and_leaves_the_target_alone() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    let elsewhere = base.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("sentinel"), "s").unwrap();
    std::fs::remove_dir_all(rt.join("tmp")).unwrap();
    std::os::unix::fs::symlink(&elsewhere, rt.join("tmp")).unwrap();

    let err = format!("{:#}", ws.prepare_attempt().expect_err("must refuse"));
    assert!(
        err.contains(&format!("{:?}", rt.join("tmp"))),
        "names the path: {err}"
    );
    assert!(err.contains("refusing to launch the step"), "{err}");
    assert!(
        std::fs::symlink_metadata(rt.join("tmp"))
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(elsewhere.join("sentinel").is_file(), "target untouched");
}

#[test]
fn prepare_attempt_refuses_artifacts_that_is_a_file() {
    let _procs = fake_proc_scope();
    let base = tempfile::tempdir().unwrap();
    let mut ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::remove_dir_all(rt.join("artifacts")).unwrap();
    std::fs::write(rt.join("artifacts"), "not a folder").unwrap();

    let err = format!("{:#}", ws.prepare_attempt().expect_err("must refuse"));
    assert!(
        err.contains(&format!("{:?}", rt.join("artifacts"))),
        "{err}"
    );
    assert!(err.contains("refusing to launch the step"), "{err}");
    assert_eq!(
        std::fs::read_to_string(rt.join("artifacts")).unwrap(),
        "not a folder"
    );
}

#[test]
fn prepare_attempt_recreates_tmp_in_a_dry_run_workspace() {
    let mut ws = RunWorkspace::dry_runtime().expect("dry runtime");
    let rt = ws.runtime_dir().to_path_buf();
    std::fs::remove_dir_all(rt.join("tmp")).unwrap();
    ws.prepare_attempt().expect("prepare_attempt");
    assert!(rt.join("tmp").is_dir());
}

// ----- issue #2486 (13 Nov): locked folders inside the runtime folder ----------
//
// Contract:
// - Before `remove_dir_all`, and only after the process scan found no user,
//   `RuntimeGuard` adds the owner's `rwx` bits to every folder the run owns
//   (lstat uid == euid, same `dev()` as the root). No other bit is added or
//   removed. Files are never chmodded. Symlinks are neither followed nor
//   chmodded.
// - Entries the run does not own are left unchanged, reported in a warning,
//   and do not fail the run: no new `RuntimeRemoval` variant for that case.
//   (Issue #2785 adds `KeptUnsavedWork` for a different one: a folder that
//   holds unsaved Git work. This bullet is about the not-owned entry only.)
// - `fn restore_owner_access(root: &Path, uid: u32) -> Vec<PathBuf>` (private,
//   in `run_dir.rs`) does the walk and returns the paths it skipped because
//   they are not owned by `uid` or are on another filesystem.
//
// Nothing here needs root: the not-owned case passes a uid other than the
// test's own. Under root the bug cannot be reproduced (root ignores modes),
// so the removal tests print a note and still assert.

fn note_if_root(test: &str) {
    if euid() == 0 {
        eprintln!(
            "{test}: running as root, which ignores folder modes; this run does not exercise #2486"
        );
    }
}

fn set_mode(path: &Path, bits: u32) {
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(bits)).unwrap();
}

/// Puts every real folder under the given roots back to 0700 when dropped,
/// so a failed test leaves nothing `TempDir` cannot delete. lstat only;
/// symlinks are skipped; the chmod comes before `read_dir`; errors ignored.
struct RestoreModes(Vec<PathBuf>);

impl Drop for RestoreModes {
    fn drop(&mut self) {
        let mut stack = self.0.clone();
        while let Some(dir) = stack.pop() {
            let Ok(meta) = std::fs::symlink_metadata(&dir) else {
                continue;
            };
            if !meta.file_type().is_dir() {
                continue;
            }
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
            if let Ok(entries) = std::fs::read_dir(&dir) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        }
    }
}

/// `tmp/locked000/inner/file` with both folders at 000, and `tmp/ro0500/file`
/// with `ro0500` at 0500, as fixtures from #2574 leave them.
fn lock_fixtures(rt: &Path) {
    let locked = rt.join("tmp/locked000");
    std::fs::create_dir_all(locked.join("inner")).unwrap();
    std::fs::write(locked.join("inner/file"), "x").unwrap();
    let ro = rt.join("tmp/ro0500");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::write(ro.join("file"), "x").unwrap();
    set_mode(&locked.join("inner"), 0o000);
    set_mode(&locked, 0o000);
    set_mode(&ro, 0o500);
}
/// The 13 Nov case: e1044c618 fails here with "Permission denied
/// The 13 Nov case: e1044c618 returns `Failed` here with "Permission denied
/// (os error 13)" and leaves the runtime folder behind.
#[test]
fn removes_runtime_with_mode_000_and_0500_folders() {
    note_if_root("removes_runtime_with_mode_000_and_0500_folders");
    let _procs = fake_proc_scope();
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    lock_fixtures(&rt);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::Removed
    );
    assert!(
        !rt.exists(),
        "the runtime folder and the locked folders are gone"
    );
}

/// `Drop` takes the same path as `remove()`.
#[test]
fn runtime_guard_drop_removes_locked_folders_too() {
    note_if_root("runtime_guard_drop_removes_locked_folders_too");
    let _procs = fake_proc_scope();
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    lock_fixtures(&rt);

    drop(RuntimeGuard::new(rt.clone()).unwrap());
    assert!(!rt.exists());
}

/// A runtime folder itself left at 0500 is restored and removed as well (D2).
#[test]
fn removes_runtime_whose_root_is_0500() {
    note_if_root("removes_runtime_whose_root_is_0500");
    let _procs = fake_proc_scope();
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    set_mode(&rt, 0o500);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::Removed
    );
    assert!(!rt.exists());
}

/// A folder still in use is not touched at all: the modes are restored only
/// after the scan finds no user (D8).
#[test]
fn a_folder_in_use_keeps_its_locked_modes() {
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    let ro = rt.join("tmp/ro0500");
    std::fs::create_dir_all(&ro).unwrap();
    set_mode(&ro, 0o500);
    let view = FakeProcesses::seen();
    view.hold(&rt.join("tmp"));

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptInUse);
    assert_eq!(mode(&ro), 0o500, "an in-use folder is never changed");
}

/// A symlink inside the runtime folder that points at a 0500 folder outside
/// it: the link is removed, the target is neither entered nor chmodded.
#[test]
fn restore_does_not_follow_symlinks() {
    let _procs = fake_proc_scope();
    let (tmp, rt) = runtime_with_tmp();
    let target = tmp.path().join("outside/target");
    std::fs::create_dir_all(&target).unwrap();
    std::fs::write(target.join("sentinel"), "s").unwrap();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    set_mode(&target, 0o500);
    std::os::unix::fs::symlink(&target, rt.join("tmp/link")).unwrap();

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::Removed
    );
    assert!(!rt.exists());
    assert_eq!(mode(&target), 0o500, "the link's target keeps its mode");
    assert!(
        target.join("sentinel").is_file(),
        "the target is not emptied"
    );
}

/// Entries the run does not own are reported and left unchanged. Passing a
/// uid other than the test's own makes the root itself "not owned", so the
/// walk reports it and changes nothing below it (D2, D3).
#[test]
fn restore_skips_entries_not_owned() {
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    let ro = rt.join("tmp/ro0500");
    std::fs::create_dir_all(&ro).unwrap();
    set_mode(&ro, 0o500);
    let root_mode = mode(&rt);

    let skipped = restore_owner_access(&rt, euid().wrapping_add(1));

    assert_eq!(skipped, vec![rt.clone()], "only the root is reported");
    assert_eq!(mode(&ro), 0o500, "nothing below a not-owned root changes");
    assert_eq!(mode(&rt), root_mode, "the not-owned root keeps its mode");
}

/// Only the owner's bits are added; group and other bits stay as they were;
/// files keep their mode; folders that already have u+rwx are left as they
/// are; the walk reaches folders below a 000 folder (chmod before read_dir).
#[test]
fn restore_adds_only_owner_bits() {
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    let ro = rt.join("tmp/ro0500");
    std::fs::create_dir_all(&ro).unwrap();
    std::fs::write(ro.join("file"), "x").unwrap();
    set_mode(&ro.join("file"), 0o400);
    set_mode(&ro, 0o500);
    let grp = rt.join("tmp/g0050");
    std::fs::create_dir_all(&grp).unwrap();
    set_mode(&grp, 0o050);
    let deep = rt.join("tmp/a000/b000");
    std::fs::create_dir_all(&deep).unwrap();
    set_mode(&deep, 0o000);
    set_mode(&rt.join("tmp/a000"), 0o000);
    let open = rt.join("tmp/open0755");
    std::fs::create_dir_all(&open).unwrap();
    set_mode(&open, 0o755);

    let skipped = restore_owner_access(&rt, euid());

    assert!(skipped.is_empty(), "everything is owned: {skipped:?}");
    assert_eq!(mode(&ro), 0o700);
    assert_eq!(mode(&ro.join("file")), 0o400, "files are never chmodded");
    assert_eq!(mode(&grp), 0o750, "group bits kept, owner bits added");
    assert_eq!(mode(&rt.join("tmp/a000")), 0o700);
    assert_eq!(mode(&deep), 0o700, "reached below a 000 folder");
    assert_eq!(mode(&open), 0o755, "no bit is removed");
}

/// The walk never follows a symlink, even one pointing at a folder the run
/// owns, and never reports one as not owned.
#[test]
fn restore_neither_enters_nor_reports_symlinks() {
    let (tmp, rt) = runtime_with_tmp();
    let target = tmp.path().join("outside/target");
    std::fs::create_dir_all(target.join("sub")).unwrap();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    set_mode(&target.join("sub"), 0o500);
    set_mode(&target, 0o500);
    std::os::unix::fs::symlink(&target, rt.join("tmp/link")).unwrap();

    let skipped = restore_owner_access(&rt, euid());

    assert!(skipped.is_empty(), "{skipped:?}");
    assert_eq!(mode(&target), 0o500);
    assert_eq!(mode(&target.join("sub")), 0o500, "not entered");
}

/// A missing root is not an error and reports nothing.
#[test]
fn restore_on_a_missing_root_reports_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    assert!(restore_owner_access(&tmp.path().join("gone"), euid()).is_empty());
}

// -------------------------------------------------------------------------
// Issue #2738: the Git-command tracer is gone. Two things it touched here
// still have to hold afterwards: an older release's `run.json` must still
// read, and the end of a run must no longer depend on a recording file.
// -------------------------------------------------------------------------

/// Releases 1.2.163 to 1.2.167 wrote a `git_recording` object into
/// `run.json`. Those run folders survive the upgrade, and the sweep reads
/// every one of them to find the worktrees and targets each run owns: a
/// report it cannot parse leaves that run's paths behind (`collect_runs`
/// skips them with "run.json cannot be read"). `RunReport` must therefore
/// ignore an unknown field rather than reject the file.
#[test]
fn a_run_json_written_before_the_tracer_was_removed_still_reads() {
    let tmp = tempfile::tempdir().unwrap();
    let id = "0123abcd-0000-0000-0000-00000000002a";
    let dir = tmp.path().join("runs").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    // The shape 1.2.167 wrote, field for field.
    let before = serde_json::json!({
        "schema_version": RUN_SCHEMA_VERSION,
        "run_id": id,
        "recipe": "default-workflow",
        "pid": 4242,
        "pid_start_ticks": 99_887_766_u64,
        "cwd": "/d0/src/project",
        "started_at": "2026-11-15T09:00:00Z",
        "ended_at": "2026-11-15T09:31:00Z",
        "outcome": "success",
        "attempts": [],
        "steps": [],
        "log_path": "/d0/src/project/.amplihack/logs/run.log",
        "git_recording": {
            "mode": "required",
            "status": "established",
            "commands": 17,
        },
    });
    std::fs::write(dir.join(RUN_JSON), before.to_string()).unwrap();

    let report = RunReport::read(&dir).expect("a pre-change run.json still reads");

    assert_eq!(report.run_id, id);
    assert_eq!(report.outcome, "success");
    assert_eq!(report.pid, 4242);
    assert_eq!(report.ended_at.as_deref(), Some("2026-11-15T09:31:00Z"));
    // Reading one does not carry the field forward: a folder rewritten by
    // this release holds no recording of its own.
    let after = serde_json::to_string(&report).unwrap();
    assert!(
        !after.contains("git_recording"),
        "the report still carries a recording field: {after}"
    );
}

/// The end of a run used to read `<run dir>/git-recording.json` and fail the
/// whole run when that file could not be parsed. An interrupted 1.2.167 run
/// can leave a half-written one behind, and the recording files sit beside
/// `run.json` rather than under `runtime/`, so they outlive the run folder's
/// own cleanup. Finishing must now ignore all of them and record the outcome
/// it was given.
#[test]
fn a_run_finishes_with_an_older_releases_recording_files_beside_its_report() {
    let tmp = tempfile::tempdir().unwrap();
    let work = WorkRoot {
        path: tmp.path().join("work"),
        explicit: false,
    };
    let (scope, guard) = RunScope::begin(work, "issue-2738", Path::new("/d0/src/project")).unwrap();
    let run_dir = scope.run_dir.clone();
    // What the removed code wrote, in the state an interrupted run leaves:
    // a truncated recording, the journal and its trace folder.
    std::fs::write(run_dir.join("git-recording.json"), b"{\"mode\":\"req").unwrap();
    std::fs::create_dir_all(run_dir.join("git-trace2")).unwrap();
    std::fs::write(run_dir.join("git-commands.jsonl"), b"{\"argv\":[]}\n").unwrap();

    let workspace = RunWorkspace::Scoped {
        scope: Box::new(scope),
        guard,
    };
    workspace
        .finish_checked(Outcome::Success, Vec::new(), None, false)
        .expect("the end of a run no longer reads a recording file");

    let report = RunReport::read(&run_dir).unwrap();
    assert_eq!(
        report.outcome, "success",
        "the run's own outcome must reach the report"
    );
    assert!(report.ended_at.is_some(), "the run was not marked ended");
    let text = std::fs::read_to_string(run_dir.join(RUN_JSON)).unwrap();
    assert!(
        !text.contains("git_recording"),
        "the report carries a recording field: {text}"
    );
    assert!(
        !run_dir.join("runtime").exists(),
        "the runtime folder outlived the run"
    );
}

// ----- issue #2785: a runtime folder that holds unsaved Git work is kept -------
//
// The runner removes its own `runtime/` folder when the run ends. A step may
// have left a repository copy in its TMPDIR with a commit it never pushed or a
// file it never committed; deleting that destroys work that exists nowhere
// else.
//
// Contract:
// - `RuntimeRemoval::KeptUnsavedWork` (`Debug`, `PartialEq`, beside
//   `KeptInUse`): `RuntimeGuard::remove` found a Git work tree in the runtime
//   folder with uncommitted changes or commits that are not on its upstream,
//   or could not tell, and left the folder in place. It is `Ok`, so it never
//   fails a run and never changes its outcome or exit status.
// - Order inside `release`: the process scan (`KeptInUse` wins), then
//   `restore_owner_access`, then the judgement
//   (`sweep::keep_and_report_unsaved_work`), then the removal. Judging after
//   the restore is what keeps a locked folder from hiding a work tree, and
//   from being kept for ever when it holds none. A folder kept for unsaved
//   work keeps the owner access the restore gave it; no bit is taken away.
// - `Drop` takes the same path. One release prints one message, because
//   `release` takes the path out of the guard before it judges.

use crate::test_support::origin_clones::{Scratch, make_dirty, make_unpushed};

#[test]
fn runtime_guard_keeps_a_folder_with_a_dirty_clone_in_it() {
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (_tmp, rt) = runtime_with_tmp();
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_dirty(&clone);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::KeptUnsavedWork
    );

    assert!(clone.join("unsaved.txt").is_file(), "the work survives");
    assert!(clone.join(".git").is_dir());
    assert!(rt.join("tmp/scratch").is_file(), "the folder is left whole");
}

#[test]
fn runtime_guard_keeps_a_folder_with_a_commit_that_is_on_no_remote() {
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (_tmp, rt) = runtime_with_tmp();
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_unpushed(&clone);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::KeptUnsavedWork
    );
    assert!(clone.join(".git").is_dir() && rt.is_dir());
}

/// Not vacuous: a clean clone that is pushed does not keep the folder.
#[test]
fn runtime_guard_removes_a_folder_whose_clone_has_nothing_unsaved() {
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (_tmp, rt) = runtime_with_tmp();
    s.origin.clone_to(&rt.join("tmp/amplihack-rs"));

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::Removed
    );
    assert!(!rt.exists());
}

/// A `.git` that cannot be checked is kept, and it is a keep, not an error:
/// `remove()` is `Ok`, so the run does not fail over it.
#[test]
fn runtime_guard_keeps_a_folder_it_cannot_check_without_failing() {
    let _procs = fake_proc_scope();
    let (_tmp, rt) = runtime_with_tmp();
    let broken = rt.join("tmp/broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join(".git"), "gitdir: /nonexistent\n").unwrap();

    let result = RuntimeGuard::new(rt.clone()).unwrap().remove();

    assert_eq!(
        result.expect("keeping a folder is never an error"),
        RuntimeRemoval::KeptUnsavedWork
    );
    assert!(broken.join(".git").is_file());
}

#[test]
fn runtime_guard_drop_also_keeps_a_folder_with_unsaved_work() {
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (_tmp, rt) = runtime_with_tmp();
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_dirty(&clone);

    drop(RuntimeGuard::new(rt.clone()).unwrap());

    assert!(clone.join("unsaved.txt").is_file(), "Drop must judge too");
}

/// A process that uses the folder is the first reason, and the answer: the
/// folder is `KeptInUse`, as before, and nothing is said about unsaved work.
#[test]
fn a_folder_in_use_is_kept_in_use_even_when_it_also_holds_unsaved_work() {
    let s = Scratch::new();
    let (_tmp, rt) = runtime_with_tmp();
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_dirty(&clone);
    let view = FakeProcesses::seen();
    view.hold(&rt.join("tmp"));

    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptInUse);

    // The same folder with no process in it is kept for its unsaved work, so
    // the answer above came from the process view and nothing else.
    view.release();
    assert_eq!(remove_seen_by(&rt, &view), RuntimeRemoval::KeptUnsavedWork);
}

/// The folder that holds the work tree is locked (as a step can leave it). The
/// owner access is restored first, so the judgement can look inside, finds the
/// uncommitted file, and keeps the folder. It keeps the access it was given.
#[test]
fn a_locked_folder_cannot_hide_a_work_tree_from_the_judgement() {
    note_if_root("a_locked_folder_cannot_hide_a_work_tree_from_the_judgement");
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_dirty(&clone);
    set_mode(&clone, 0o000);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::KeptUnsavedWork
    );

    assert_eq!(
        mode(&clone) & 0o700,
        0o700,
        "the restored owner access is not taken away again"
    );
    assert!(clone.join("unsaved.txt").is_file());
}

/// The other half, and the reason the judgement follows the restore: a locked
/// folder whose work tree is clean and pushed is not kept for the lock. Judged
/// before the restore, its `.git` could not be probed and the folder would be
/// kept for ever, which the #2486 case (locked folders are removed) forbids.
#[test]
fn a_locked_folder_with_nothing_unsaved_is_still_removed() {
    note_if_root("a_locked_folder_with_nothing_unsaved_is_still_removed");
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let (tmp, rt) = runtime_with_tmp();
    let _restore = RestoreModes(vec![tmp.path().to_path_buf()]);
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    set_mode(&clone, 0o000);

    assert_eq!(
        RuntimeGuard::new(rt.clone()).unwrap().remove().unwrap(),
        RuntimeRemoval::Removed
    );
    assert!(!rt.exists());
}

/// At the end of a run the outcome the run was given is the outcome recorded,
/// and the end of the run does not fail, when the runtime folder is kept.
#[test]
fn finishing_a_run_whose_runtime_holds_unsaved_work_does_not_fail_or_change_the_outcome() {
    let _procs = fake_proc_scope();
    let s = Scratch::new();
    let base = tempfile::tempdir().unwrap();
    let ws = scoped_workspace(base.path());
    let rt = ws.runtime_dir().to_path_buf();
    let run_dir = ws
        .run_dir()
        .expect("a scoped run has a run folder")
        .to_path_buf();
    let clone = rt.join("tmp/amplihack-rs");
    s.origin.clone_to(&clone);
    make_dirty(&clone);

    ws.finish_checked(Outcome::Success, Vec::new(), None, false)
        .expect("keeping unsaved work never fails the end of a run");

    assert!(clone.join("unsaved.txt").is_file(), "the work survives");
    let report = RunReport::read(&run_dir).unwrap();
    assert_eq!(report.outcome, "success");
    assert!(report.ended_at.is_some(), "the run is recorded as ended");
}

// ---- issue #2886: build output is removed when a run ends ------------------

mod build_output_at_run_end {
    use super::*;
    use crate::test_support::{EnvGuard, env_lock};

    const FLAG: &str = "AMPLIHACK_CLEANUP_PRIVATE_TARGET_DIR";

    fn cargo_target(at: &Path) -> PathBuf {
        std::fs::create_dir_all(at.join("debug/.fingerprint")).unwrap();
        std::fs::write(
            at.join("CACHEDIR.TAG"),
            "Signature: 8a477f597d28d172789f06886806bc55\n",
        )
        .unwrap();
        std::fs::write(at.join("debug/blob"), vec![1u8; 512]).unwrap();
        at.to_path_buf()
    }

    /// A run whose launch claims `claimed` as private, and one linked
    /// worktree in its `owned-paths` holding a `target/`.
    struct Run {
        _base: tempfile::TempDir,
        ws: RunWorkspace,
        claimed: PathBuf,
        worktree_target: PathBuf,
        _scratch: Scratch,
    }

    fn run() -> Run {
        let base = tempfile::tempdir().unwrap();
        let ws = scoped_workspace(base.path());
        let scratch = Scratch::new();
        let main = scratch.root.join("main");
        scratch.origin.clone_to(&main);
        let wt = base.path().join("work/worktrees/feat");
        std::fs::create_dir_all(wt.parent().unwrap()).unwrap();
        crate::test_support::origin_clones::git(
            &main,
            &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
        );
        let worktree_target = cargo_target(&wt.join("target"));
        let run_dir = ws.run_dir().unwrap().to_path_buf();
        std::fs::write(
            run_dir.join("owned-paths"),
            format!("worktree\t{}\tfeat\n", wt.display()),
        )
        .unwrap();
        let claimed = cargo_target(&base.path().join("private-target"));
        Run {
            _base: base,
            ws,
            claimed,
            worktree_target,
            _scratch: scratch,
        }
    }

    fn finish_each_outcome(outcome: Outcome) {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let r = run();
        let _env = EnvGuard::set([
            ("CARGO_TARGET_DIR", r.claimed.to_str().unwrap()),
            (FLAG, "1"),
        ]);
        let _id = EnvGuard::unset(["AMPLIHACK_RUN_ID"]);
        r.ws.finish_checked(outcome, Vec::new(), None, true)
            .expect("removing build output never fails the run");
        assert!(!r.claimed.exists());
        assert!(!r.worktree_target.exists());
    }

    #[test]
    fn success_removes_both() {
        finish_each_outcome(Outcome::Success);
    }

    #[test]
    fn failure_removes_both() {
        finish_each_outcome(Outcome::Failure);
    }

    #[test]
    fn interrupted_removes_both() {
        finish_each_outcome(Outcome::Interrupted);
    }

    #[test]
    fn the_sweep_off_switch_does_not_keep_build_output() {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let r = run();
        let _env = EnvGuard::set([
            ("CARGO_TARGET_DIR", r.claimed.to_str().unwrap()),
            (FLAG, "1"),
            ("AMPLIHACK_CLEANUP_ON_EXIT", "0"),
        ]);
        let _id = EnvGuard::unset(["AMPLIHACK_RUN_ID"]);
        r.ws.finish_checked(Outcome::Success, Vec::new(), None, false)
            .unwrap();
        assert!(!r.claimed.exists());
        assert!(!r.worktree_target.exists());
    }

    #[test]
    fn without_the_flag_the_target_dir_stays_but_the_worktree_target_goes() {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let r = run();
        let _env = EnvGuard::set([("CARGO_TARGET_DIR", r.claimed.to_str().unwrap())]);
        let _flag = EnvGuard::unset([FLAG, "AMPLIHACK_RUN_ID"]);
        r.ws.finish_checked(Outcome::Success, Vec::new(), None, true)
            .unwrap();
        assert!(r.claimed.join("debug/blob").is_file());
        assert!(!r.worktree_target.exists());
    }

    #[test]
    fn a_dry_run_removes_nothing() {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let base = tempfile::tempdir().unwrap();
        let claimed = cargo_target(&base.path().join("t"));
        let _env = EnvGuard::set([("CARGO_TARGET_DIR", claimed.to_str().unwrap()), (FLAG, "1")]);
        let ws = RunWorkspace::dry_runtime().unwrap();
        ws.finish_checked(Outcome::Success, Vec::new(), None, true)
            .unwrap();
        assert!(claimed.join("debug/blob").is_file());
    }

    // ---- issue #3871: hook targets the run created ----------------------

    const NAME_CREATED: &str = "amplihack-precommit-target-0123456789ab";
    const NAME_REUSED: &str = "amplihack-precommit-target-ba9876543210";

    /// A run whose `owned-paths` records one hook target it created and one
    /// it reused, both under `<work root>/targets`.
    fn run_with_hook_targets() -> (tempfile::TempDir, RunWorkspace, PathBuf, PathBuf) {
        let base = tempfile::tempdir().unwrap();
        let ws = scoped_workspace(base.path());
        let targets = base.path().join("work/targets");
        std::fs::create_dir_all(&targets).unwrap();
        std::fs::set_permissions(&targets, std::fs::Permissions::from_mode(0o700)).unwrap();
        let created = cargo_target(&targets.join(NAME_CREATED));
        let reused = cargo_target(&targets.join(NAME_REUSED));
        let checkout = base.path().join("checkout");
        std::fs::write(
            ws.run_dir().unwrap().join("owned-paths"),
            format!(
                "target\t{}\t\tcreated\t{}\ntarget\t{}\t\treused\t{}\n",
                created.display(),
                checkout.display(),
                reused.display(),
                checkout.display()
            ),
        )
        .unwrap();
        (base, ws, created, reused)
    }

    fn finish_with_hook_targets(outcome: Outcome) {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::unset([
            FLAG,
            "AMPLIHACK_RUN_ID",
            "CARGO_TARGET_DIR",
            "AMPLIHACK_BUILD_TARGET_ROOT",
        ]);
        let (_base, ws, created, reused) = run_with_hook_targets();
        ws.finish_checked(outcome, Vec::new(), None, false)
            .expect("removing build output never fails the run");
        assert!(!created.exists(), "{outcome:?}");
        assert!(reused.join("debug/blob").is_file(), "{outcome:?}");
    }

    #[test]
    fn success_removes_the_created_hook_target_and_keeps_the_reused_one() {
        finish_with_hook_targets(Outcome::Success);
    }

    #[test]
    fn failure_removes_the_created_hook_target_and_keeps_the_reused_one() {
        finish_with_hook_targets(Outcome::Failure);
    }

    #[test]
    fn interruption_removes_the_created_hook_target_and_keeps_the_reused_one() {
        finish_with_hook_targets(Outcome::Interrupted);
    }

    // ---- issue #4217: a pause is not the end of the run -----------------

    /// The recorded outcome decides, not the one handed in: a replaced
    /// runtime folder turns a pause into a failure, which removes.
    #[test]
    fn a_pause_recorded_as_a_failure_removes_the_created_hook_target() {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let _env = EnvGuard::unset([
            FLAG,
            "AMPLIHACK_RUN_ID",
            "CARGO_TARGET_DIR",
            "AMPLIHACK_BUILD_TARGET_ROOT",
        ]);
        let (base, ws, created, _reused) = run_with_hook_targets();
        let run_dir = ws.run_dir().unwrap().to_path_buf();
        let runtime = ws.runtime_dir().to_path_buf();
        std::fs::rename(&runtime, base.path().join("moved")).unwrap();
        std::fs::create_dir(&runtime).unwrap();

        ws.finish_checked(Outcome::Paused, Vec::new(), None, false)
            .expect_err("a replaced runtime folder fails the run");

        assert_eq!(RunReport::read(&run_dir).unwrap().outcome, "failure");
        assert!(!created.exists());
    }

    /// Pauses a run that holds all four kinds of build output, reads that
    /// they are still there, resumes it under its run id and ends it with
    /// `end`.
    fn pause_then_end(end: Outcome) {
        let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
        let r = run();
        let _env = EnvGuard::set([
            ("CARGO_TARGET_DIR", r.claimed.to_str().unwrap()),
            (FLAG, "1"),
        ]);
        let _unset = EnvGuard::unset(["AMPLIHACK_RUN_ID", "AMPLIHACK_BUILD_TARGET_ROOT"]);
        let run_dir = r.ws.run_dir().unwrap().to_path_buf();
        let run_id = run_dir.file_name().unwrap().to_str().unwrap().to_string();
        let base = r._base.path().to_path_buf();
        let work = WorkRoot {
            path: base.join("work"),
            explicit: true,
        };
        let tagged = cargo_target(&run_dir.join("build-goal/build.1/cargo-target"));
        let targets = work.path.join("targets");
        std::fs::create_dir_all(&targets).unwrap();
        std::fs::set_permissions(&targets, std::fs::Permissions::from_mode(0o700)).unwrap();
        let hook = cargo_target(&targets.join(NAME_CREATED));
        let mut owned = std::fs::read_to_string(run_dir.join("owned-paths")).unwrap();
        owned.push_str(&format!(
            "target\t{}\t\tcreated\t{}\n",
            hook.display(),
            base.join("checkout").display()
        ));
        std::fs::write(run_dir.join("owned-paths"), owned).unwrap();
        let kept = [&r.claimed, &r.worktree_target, &tagged, &hook];

        r.ws.finish_checked(Outcome::Paused, Vec::new(), None, true)
            .expect("a pause ends the attempt without an error");
        assert_eq!(RunReport::read(&run_dir).unwrap().outcome, "paused");
        for folder in kept {
            assert!(folder.join("debug/blob").is_file(), "{folder:?}");
        }

        let (scope, guard) = RunScope::reopen(work, &run_id, &base).unwrap();
        RunWorkspace::Scoped {
            scope: Box::new(scope),
            guard,
        }
        .finish_checked(end, Vec::new(), None, false)
        .expect("removing build output never fails the run");
        for folder in kept {
            assert!(!folder.exists(), "{end:?}: {folder:?}");
        }
    }

    #[test]
    fn a_paused_run_keeps_build_output_until_it_succeeds() {
        pause_then_end(Outcome::Success);
    }

    #[test]
    fn a_paused_run_keeps_build_output_until_it_fails() {
        pause_then_end(Outcome::Failure);
    }

    #[test]
    fn steps_never_see_the_flag_in_either_mode() {
        let base = tempfile::tempdir().unwrap();
        let scoped = scoped_workspace(base.path());
        let dry = RunWorkspace::dry_runtime().unwrap();
        for ws in [&scoped, &dry] {
            let value = ws
                .env()
                .into_iter()
                .rev()
                .find(|(k, _)| *k == FLAG)
                .map(|(_, v)| v);
            assert_eq!(value, Some(std::ffi::OsString::new()), "cleared, not unset");
        }
    }
}

// ── Issue #2931 (ENOTDIR): a work root that cannot be opened says why ───────
//
// Contract: `open_work_root(root: &Path) -> Result<Directory>` opens the work
// root the way `begin_durable` does (every component without following links,
// so a link component is refused: that control is unchanged). On failure the
// error names the work root and, when one component of it is a symbolic link,
// that component. It reads the link with `symlink_metadata` only, and never
// prints where the link points.

#[cfg(unix)]
mod open_work_root_tests {
    use super::super::open_work_root;
    use std::fs;
    use std::os::unix::fs::DirBuilderExt;

    /// The work root is opened as a private folder, so make it mode 0700.
    fn private_dir(path: &std::path::Path) {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(path)
            .unwrap();
    }

    #[test]
    fn a_plain_folder_opens() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap().join("work");
        private_dir(&root);
        assert!(open_work_root(&root).is_ok());
    }

    #[test]
    fn a_link_component_is_still_refused_and_named() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let hidden_target = base.join("target-folder-with-a-distinct-name");
        private_dir(&hidden_target.join("work"));
        let link = base.join("the-link");
        std::os::unix::fs::symlink(&hidden_target, &link).unwrap();
        let root = link.join("work");

        let error = match open_work_root(&root) {
            Ok(_) => panic!("a work root through a link must stay refused"),
            Err(error) => format!("{error:#}"),
        };
        assert!(
            error.contains(&root.display().to_string()),
            "names the work root: {error}"
        );
        assert!(
            error.contains(&link.display().to_string()),
            "names the first link component: {error}"
        );
        assert!(
            !error.contains("target-folder-with-a-distinct-name"),
            "never prints where the link points: {error}"
        );
    }

    #[test]
    fn a_work_root_below_a_file_names_the_work_root_and_no_link() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let blocker = base.join("blocker");
        fs::write(&blocker, b"not a folder").unwrap();
        let root = blocker.join("work");
        let error = match open_work_root(&root) {
            Ok(_) => panic!("a work root below a file cannot open"),
            Err(error) => format!("{error:#}"),
        };
        assert!(error.contains(&root.display().to_string()), "{error}");
        assert!(!error.contains("symbolic link"), "{error}");
    }
}
