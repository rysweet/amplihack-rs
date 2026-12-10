//! Issue #3722: `amplihack memory status` and `amplihack memory compact` work
//! on a store reached through a symbolic link. The link is resolved once; the
//! backup and the temporary files go beside the file it points to, and the
//! link is left as it is. A broken link, or a link to a folder, is refused and
//! nothing changes. The engine names its sidecar files after the path a
//! session opened, so a session through the link keeps its write-ahead log
//! beside the link: status counts it, and compact refuses while it holds
//! bytes. Each test runs the binary with `HOME` in its own temporary
//! folder and asserts numbers, paths and file-system state, not wording.
#![cfg(unix)]

use crate::isolated_amplihack::isolated;
use crate::support::amplihack_bin::amplihack_bin;
use amplihack_memory::cli_memory::ffi_test_support::{SeedLearning, seed_graph_learnings};
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::Output;

const SEEDED_RECORDS: u64 = 7;

fn run(home: &Path, command: &str) -> Output {
    isolated(amplihack_bin())
        .args(["memory", command])
        .env("HOME", home)
        .output()
        .expect("run amplihack memory")
}

fn memory(home: &Path, command: &str) -> Output {
    let output = run(home, command);
    assert!(
        output.status.success(),
        "amplihack memory {command} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// Every number printed after `: ` on stdout.
fn numbers(output: &Output) -> Vec<u64> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.rsplit_once(": "))
        .filter_map(|(_, value)| value.trim().parse().ok())
        .collect()
}

/// The value of the `path:` line on stdout.
fn printed_path(output: &Output) -> PathBuf {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("path: "))
        .map(PathBuf::from)
        .expect("a path line")
}

/// A store at `store` with three sessions of one learning each: three
/// session nodes, one agent node and three learnings make seven records.
fn seed_store(store: &Path) {
    let contents = (1..=3)
        .map(|i| format!("Agent general: learning {i} from the build"))
        .collect::<Vec<_>>();
    let sessions = (1..=3).map(|i| format!("session-{i}")).collect::<Vec<_>>();
    let learnings = sessions
        .iter()
        .zip(&contents)
        .map(|(session_id, content)| SeedLearning {
            session_id,
            agent_id: "general",
            content,
            task: "find why the build fails",
        })
        .collect::<Vec<_>>();
    seed_graph_learnings(store, &learnings, false).expect("seed the store");
}

/// `HOME/.amplihack/memory_graph.db` as a link to `target`.
fn link_store(home: &Path, target: &Path) -> PathBuf {
    let dir = home.join(".amplihack");
    fs::create_dir_all(&dir).unwrap();
    let link = dir.join("memory_graph.db");
    symlink(target, &link).unwrap();
    link
}

fn names_in(dir: &Path) -> Vec<String> {
    let mut names = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    names.sort();
    names
}

/// Each `memory_graph.db*` entry under `HOME/.amplihack` with its
/// `symlink_metadata` length and link target, and every entry of
/// `target_dir` with its size.
fn snapshot(home: &Path, target_dir: &Path) -> Vec<(String, u64, Option<PathBuf>)> {
    let store_dir = home.join(".amplihack");
    let mut entries = Vec::new();
    for name in names_in(&store_dir) {
        if name.starts_with("memory_graph.db") {
            let path = store_dir.join(&name);
            let meta = fs::symlink_metadata(&path).unwrap();
            entries.push((
                format!("home/{name}"),
                meta.len(),
                fs::read_link(&path).ok(),
            ));
        }
    }
    for name in names_in(target_dir) {
        let meta = fs::symlink_metadata(target_dir.join(&name)).unwrap();
        entries.push((format!("target/{name}"), meta.len(), None));
    }
    entries
}

#[test]
fn status_and_compact_work_on_the_file_a_link_points_to() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("memory_graph.db");
    seed_store(&target);
    let link = link_store(home.path(), &target);
    let link_target = fs::read_link(&link).unwrap();
    let resolved = fs::canonicalize(&target).unwrap();
    let bytes_before = fs::metadata(&target).unwrap().len();

    let status = memory(home.path(), "status");
    assert_eq!(printed_path(&status), resolved);
    let found = numbers(&status);
    assert!(
        found.contains(&bytes_before),
        "{bytes_before} not in {found:?}"
    );
    assert!(found.contains(&SEEDED_RECORDS), "{found:?}");

    let compacted = memory(home.path(), "compact");
    assert_eq!(printed_path(&compacted), resolved);
    assert!(
        numbers(&compacted).contains(&SEEDED_RECORDS),
        "{:?}",
        numbers(&compacted)
    );

    let target_names = names_in(resolved.parent().unwrap());
    let backups = target_names
        .iter()
        .filter(|name| name.starts_with("memory_graph.db.backup-"))
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1, "{target_names:?}");
    let backup = resolved.parent().unwrap().join(backups[0]);
    assert_eq!(fs::metadata(&backup).unwrap().len(), bytes_before);

    let home_names = names_in(&home.path().join(".amplihack"))
        .into_iter()
        .filter(|name| name.starts_with("memory_graph.db"))
        .collect::<Vec<_>>();
    assert_eq!(home_names, vec!["memory_graph.db".to_string()]);
    for names in [&target_names, &home_names] {
        assert!(
            !names
                .iter()
                .any(|name| name.contains(".compact-export") || name.contains(".compact-new")),
            "{names:?}"
        );
    }

    let meta = fs::symlink_metadata(&link).unwrap();
    assert!(meta.file_type().is_symlink());
    assert_eq!(fs::read_link(&link).unwrap(), link_target);
    assert!(fs::symlink_metadata(&target).unwrap().is_file());

    let again = numbers(&memory(home.path(), "status"));
    assert!(again.contains(&SEEDED_RECORDS), "{again:?}");
}

fn assert_refused_without_change(home: &Path, target_dir: &Path, link: &Path) {
    let before = snapshot(home, target_dir);
    for command in ["status", "compact"] {
        let output = run(home, command);
        assert!(
            !output.status.success(),
            "memory {command} succeeded: {}",
            String::from_utf8_lossy(&output.stdout)
        );
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stderr.contains(&link.display().to_string()),
            "memory {command} stderr does not name {}: {stderr}",
            link.display()
        );
        assert_eq!(snapshot(home, target_dir), before, "after memory {command}");
    }
}

#[test]
fn a_broken_link_is_refused_and_nothing_changes() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let link = link_store(home.path(), &elsewhere.path().join("memory_graph.db"));

    assert_refused_without_change(home.path(), elsewhere.path(), &link);
}

#[test]
fn a_link_to_a_folder_is_refused_and_nothing_changes() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let folder = elsewhere.path().join("memory_graph.db");
    fs::create_dir(&folder).unwrap();
    let link = link_store(home.path(), &folder);

    assert_refused_without_change(home.path(), elsewhere.path(), &link);
}

/// A write-ahead log beside the link, as a session that opened the store
/// through the link and stopped uncleanly leaves it.
#[test]
fn a_log_beside_the_link_is_counted_by_status_and_stops_compact() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("memory_graph.db");
    seed_store(&target);
    let link = link_store(home.path(), &target);
    let log = home.path().join(".amplihack").join("memory_graph.db.wal");
    let log_bytes = 4096_u64;
    fs::write(&log, vec![7_u8; log_bytes as usize]).unwrap();
    let main_bytes = fs::metadata(&target).unwrap().len();

    let status = memory(home.path(), "status");
    let stdout = String::from_utf8_lossy(&status.stdout).into_owned();
    let line = |name: &str| {
        stdout
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap_or_else(|| panic!("no `{name}` line in {stdout}"))
            .to_string()
    };
    assert_eq!(PathBuf::from(line("link: ")), link);
    assert_eq!(
        line("link memory_graph.db.wal bytes: ")
            .parse::<u64>()
            .unwrap(),
        log_bytes
    );
    let total: u64 = line("total bytes: ").parse().unwrap();
    assert!(total >= main_bytes + log_bytes, "{stdout}");

    let before = snapshot(home.path(), elsewhere.path());
    let output = run(home.path(), "compact");
    assert!(
        !output.status.success(),
        "memory compact succeeded: {}",
        String::from_utf8_lossy(&output.stdout)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("memory_graph.db.wal"), "{stderr}");
    assert!(stderr.contains(&log_bytes.to_string()), "{stderr}");
    assert!(stderr.contains(&link.display().to_string()), "{stderr}");
    assert_eq!(snapshot(home.path(), elsewhere.path()), before);
    assert_eq!(fs::read(&log).unwrap(), vec![7_u8; log_bytes as usize]);
}

/// An empty log beside the link holds no writes, so compact runs.
#[test]
fn an_empty_log_beside_the_link_does_not_stop_compact() {
    let home = tempfile::tempdir().unwrap();
    let elsewhere = tempfile::tempdir().unwrap();
    let target = elsewhere.path().join("memory_graph.db");
    seed_store(&target);
    link_store(home.path(), &target);
    let log = home.path().join(".amplihack").join("memory_graph.db.wal");
    fs::write(&log, b"").unwrap();

    let compacted = memory(home.path(), "compact");
    assert!(
        numbers(&compacted).contains(&SEEDED_RECORDS),
        "{:?}",
        numbers(&compacted)
    );
    assert_eq!(fs::metadata(&log).unwrap().len(), 0);
}
