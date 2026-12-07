//! Issue #3700: before the `release` job commits and tags its stamp commit,
//! `scripts/release-check-staged.sh` refuses any staged change other than the
//! three manifests, `CHANGELOG.md` and the removal of the entry files that
//! `scripts/release-changelog.sh` moved, and it refuses when git cannot list
//! the staged files.

#![cfg(unix)]

use std::fs;
use std::process::{Command, Output};

use crate::issue_3700_release_changelog::{Fixture, repo_root};

/// A repository holding what the stamp step stages, committed once.
fn released_tree() -> Fixture {
    let repo = Fixture::untagged();
    for name in ["Cargo.toml", "Cargo.lock", "package.json", "src/lib.rs"] {
        repo.write(name, "before\n");
    }
    repo.write("changelog.d/12-first.md", "### First change\n");
    repo.write("changelog.d/34-a \"quote\".md", "### Quote change\n");
    repo.commit_all("a release");
    repo
}

fn check(repo: &Fixture) -> Output {
    let mut command = Command::new("bash");
    amplihack_git::scrub(&mut command);
    command
        .arg(repo_root().join("scripts/release-check-staged.sh"))
        .current_dir(repo.path())
        .env("HOME", repo.path())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap()
}

/// The check refused: it exited 1 and wrote a GitHub Actions error line
/// holding `text`.
fn assert_refused(out: &Output, text: &str) {
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{stdout}");
    assert!(
        stdout
            .lines()
            .any(|line| line.starts_with("::error::") && line.contains(text)),
        "no error line holding {text:?} in:\n{stdout}"
    );
}

#[test]
fn the_manifests_the_change_log_and_moved_entries_pass() {
    let repo = released_tree();
    for name in ["Cargo.toml", "Cargo.lock", "package.json", "CHANGELOG.md"] {
        repo.write(name, "after\n");
    }
    repo.git(&["add", "--", "Cargo.toml", "Cargo.lock", "package.json"]);
    repo.git(&["add", "--", "CHANGELOG.md"]);
    repo.git(&["rm", "-q", "--", "changelog.d/12-first.md"]);
    repo.git(&["rm", "-q", "--", "changelog.d/34-a \"quote\".md"]);

    let out = check(&repo);
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&out.stdout), "");
}

#[test]
fn any_other_staged_change_is_refused_and_named() {
    for (path, text) in [
        ("src/lib.rs", Some("after\n")),
        ("release-assets/amplihack", Some("binary\n")),
        ("changelog.d/56-added.md", Some("### Added\n")),
        (
            "changelog.d/12-first.md",
            Some("### First change, edited\n"),
        ),
        ("src/lib.rs", None),
    ] {
        let repo = released_tree();
        match text {
            Some(text) => {
                repo.write(path, text);
                repo.git(&["add", "--", path]);
            }
            None => {
                repo.git(&["rm", "-q", "--", path]);
            }
        }
        assert_refused(&check(&repo), &format!("unexpected staged file {path}"));
    }
}

/// The listing outside `changelog.d/` and the one inside it are run as one
/// command: if the first fails, the check fails, rather than passing on what
/// the second listed. Here the first cannot read the tree of `src` at HEAD,
/// which it needs to see the staged `src/lib.rs`; the second does not read it.
#[test]
fn a_failure_to_list_the_staged_files_outside_changelog_d_is_refused() {
    let repo = released_tree();
    repo.write("src/lib.rs", "after\n");
    repo.git(&["add", "--", "src/lib.rs"]);
    repo.git(&["rm", "-q", "--", "changelog.d/12-first.md"]);
    let tree = repo.git(&["rev-parse", "HEAD:src"]);
    let tree = tree.trim();
    let object = repo
        .path()
        .join(".git/objects")
        .join(&tree[..2])
        .join(&tree[2..]);
    fs::remove_file(&object).unwrap();

    assert_refused(&check(&repo), "cannot list the staged files");
}
