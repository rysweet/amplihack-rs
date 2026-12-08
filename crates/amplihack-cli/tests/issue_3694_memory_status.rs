//! Issue #3694: `amplihack memory status` reports the memory graph store's
//! size in bytes and its record count, and `amplihack memory compact` keeps
//! a copy before it rewrites the store. Each test runs the binary with
//! `HOME` in its own temporary folder and asserts numbers, not wording.

use crate::isolated_amplihack::isolated;
use crate::support::amplihack_bin::amplihack_bin;
use amplihack_memory::cli_memory::ffi_test_support::{SeedLearning, seed_graph_learnings};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Output;

/// Every number printed after `: ` on stdout.
fn numbers(output: &Output) -> Vec<u64> {
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.rsplit_once(": "))
        .filter_map(|(_, value)| value.trim().parse().ok())
        .collect()
}

fn memory(home: &Path, command: &str) -> Output {
    let output = isolated(amplihack_bin())
        .args(["memory", command])
        .env("HOME", home)
        .output()
        .expect("run amplihack memory");
    assert!(
        output.status.success(),
        "amplihack memory {command} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    output
}

/// A store under `home` with three sessions of one learning each: three
/// session nodes, one agent node and three learnings make seven records.
fn seeded_store(home: &Path) -> PathBuf {
    let store = home.join(".amplihack").join("memory_graph.db");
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
    seed_graph_learnings(&store, &learnings, false).expect("seed the store");
    store
}

const SEEDED_RECORDS: u64 = 7;

#[test]
fn status_reports_the_main_file_bytes_and_the_record_count() {
    let home = tempfile::tempdir().unwrap();
    let store = seeded_store(home.path());
    let main_bytes = fs::metadata(&store).unwrap().len();

    let found = numbers(&memory(home.path(), "status"));

    assert!(found.contains(&main_bytes), "{main_bytes} not in {found:?}");
    assert!(
        found.contains(&SEEDED_RECORDS),
        "{SEEDED_RECORDS} not in {found:?}"
    );
}

/// The store and its sidecar files under `home`.
fn store_files(home: &Path) -> Vec<String> {
    fs::read_dir(home.join(".amplihack"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .filter(|name| name.starts_with("memory_graph.db"))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn status_of_an_absent_store_creates_nothing() {
    let home = tempfile::tempdir().unwrap();

    memory(home.path(), "status");

    // The binary's start-up writes its own files into any HOME; status adds
    // no store file and no sidecar.
    assert_eq!(store_files(home.path()), Vec::<String>::new());
}

#[test]
fn compact_keeps_a_backup_of_the_store_and_every_record() {
    let home = tempfile::tempdir().unwrap();
    let store = seeded_store(home.path());
    let bytes_before = fs::metadata(&store).unwrap().len();

    let compacted = numbers(&memory(home.path(), "compact"));
    let status = numbers(&memory(home.path(), "status"));

    let backups = fs::read_dir(store.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("memory_graph.db.backup-")
        })
        .collect::<Vec<_>>();
    assert_eq!(backups.len(), 1, "{backups:?}");
    assert_eq!(fs::metadata(&backups[0]).unwrap().len(), bytes_before);
    let bytes_after = fs::metadata(&store).unwrap().len();
    assert!(compacted.contains(&bytes_before), "{compacted:?}");
    assert!(compacted.contains(&bytes_after), "{compacted:?}");
    assert!(compacted.contains(&SEEDED_RECORDS), "{compacted:?}");
    assert!(status.contains(&SEEDED_RECORDS), "{status:?}");
}
