//! Issue #3700: each pull request writes its change-log entry as its own file
//! under `changelog.d/`, so two open pull requests never change the same
//! lines. The `release` job runs `scripts/release-changelog.sh X DATE` on the
//! stamp commit, which moves the entries that release adds into one
//! `## [X] - DATE` section of `CHANGELOG.md` and removes their files.

#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CHANGELOG: &str = "# Changelog\n\nIntro.\n\n---\n\n## [0.1.0] - 2026-01-01\n\n- First.\n";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A scratch repository whose git sees no host or user configuration.
struct Fixture {
    dir: tempfile::TempDir,
}

impl Fixture {
    /// A repository whose first commit is released as `v0.1.0`.
    fn new() -> Self {
        let fixture = Self::untagged();
        fixture.commit_all("release 0.1.0");
        fixture.git(&["tag", "v0.1.0"]);
        fixture
    }

    /// A repository with `CHANGELOG.md` in the working tree, no commit and
    /// no release tag.
    fn untagged() -> Self {
        let fixture = Fixture {
            dir: tempfile::tempdir().unwrap(),
        };
        fixture.git(&["init", "-q"]);
        fixture.write("CHANGELOG.md", CHANGELOG);
        fixture
    }

    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn git(&self, args: &[&str]) -> String {
        let out = amplihack_git::command_in(self.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@t"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(args)
            .env("HOME", self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.path().join(name)).unwrap()
    }

    fn commit_all(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }

    fn release(&self, args: &[&str]) -> Output {
        let mut command = Command::new("sh");
        amplihack_git::scrub(&mut command);
        command
            .arg(repo_root().join("scripts/release-changelog.sh"))
            .args(args)
            .current_dir(self.path())
            .env("HOME", self.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
    }
}

fn assert_success(out: &Output) {
    assert!(
        out.status.success(),
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn two_entry_files_become_one_release_section_and_are_removed() {
    let repo = Fixture::new();
    repo.write("changelog.d/12-first.md", "### First change\n\n- one\n");
    repo.write(
        "changelog.d/34-second.md",
        "\n### Second change\n\n#### Fixed\n\n- two\n\n",
    );
    repo.commit_all("two entries");

    let out = repo.release(&["0.1.1", "2026-12-07"]);
    assert_success(&out);

    assert_eq!(
        repo.read("CHANGELOG.md"),
        "# Changelog\n\nIntro.\n\n---\n\n\
         ## [0.1.1] - 2026-12-07\n\n\
         ### First change\n\n- one\n\n\
         ### Second change\n\n#### Fixed\n\n- two\n\n\
         ## [0.1.0] - 2026-01-01\n\n- First.\n"
    );
    assert!(!repo.path().join("changelog.d/12-first.md").exists());
    assert!(!repo.path().join("changelog.d/34-second.md").exists());
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status"]),
        "M\tCHANGELOG.md\nD\tchangelog.d/12-first.md\nD\tchangelog.d/34-second.md\n",
        "the release job commits what the script staged"
    );
}

#[test]
fn no_entry_files_changes_nothing() {
    let repo = Fixture::new();
    repo.write("README.md", "Readme.\n");
    repo.commit_all("no entries");

    let out = repo.release(&["0.1.1", "2026-12-07"]);
    assert_success(&out);

    assert_eq!(repo.read("CHANGELOG.md"), CHANGELOG);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}

/// The stamp commit is pushed only as a tag, so `main` still holds the entry
/// files a release moved. The next release moves only the entries added
/// since the commit the previous tag was stamped on.
#[test]
fn entries_an_earlier_release_moved_are_not_moved_again() {
    let repo = Fixture::new();
    repo.write("changelog.d/12-released.md", "### Released change\n");
    repo.commit_all("an entry");

    repo.git(&["checkout", "-q", "--detach"]);
    assert_success(&repo.release(&["0.1.1", "2026-12-06"]));
    repo.git(&["commit", "-q", "-m", "chore(release): stamp v0.1.1"]);
    repo.git(&["tag", "v0.1.1"]);
    repo.git(&["checkout", "-q", "-"]);

    repo.write("changelog.d/34-new.md", "### New change\n");
    repo.commit_all("another entry");

    let out = repo.release(&["0.1.2", "2026-12-07"]);
    assert_success(&out);

    let changelog = repo.read("CHANGELOG.md");
    assert!(
        changelog.starts_with(
            "# Changelog\n\nIntro.\n\n---\n\n\
             ## [0.1.2] - 2026-12-07\n\n### New change\n\n## [0.1.0]"
        ),
        "{changelog}"
    );
    assert!(repo.path().join("changelog.d/12-released.md").exists());
    assert!(!repo.path().join("changelog.d/34-new.md").exists());
}

/// Without an earlier release the script cannot tell which entries are new.
/// It moves none and exits 0, so the release still stamps and tags.
#[test]
fn without_an_earlier_release_tag_nothing_moves_and_the_release_goes_on() {
    let repo = Fixture::untagged();
    repo.write("changelog.d/12-first.md", "### First change\n");
    repo.commit_all("an entry");

    let out = repo.release(&["0.1.1", "2026-12-07"]);
    assert_success(&out);

    assert_eq!(repo.read("CHANGELOG.md"), CHANGELOG);
    assert_eq!(repo.read("changelog.d/12-first.md"), "### First change\n");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        "",
        "nothing staged or changed"
    );
}

/// A previous tag on history the released commit does not share, as in a
/// checkout without the full history, leaves the entries where they are.
#[test]
fn without_a_merge_base_with_the_previous_tag_nothing_moves_and_the_release_goes_on() {
    let repo = Fixture::untagged();
    repo.write("changelog.d/12-first.md", "### First change\n");
    repo.commit_all("an entry");
    let unrelated = repo.git(&["commit-tree", "HEAD^{tree}", "-m", "unrelated"]);
    repo.git(&["tag", "v0.1.0", unrelated.trim()]);

    let out = repo.release(&["0.1.1", "2026-12-07"]);
    assert_success(&out);

    assert_eq!(repo.read("CHANGELOG.md"), CHANGELOG);
    assert_eq!(repo.read("changelog.d/12-first.md"), "### First change\n");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        "",
        "nothing staged or changed"
    );
}

#[test]
fn bad_arguments_are_usage_errors_and_write_nothing() {
    let repo = Fixture::new();
    repo.write("changelog.d/12-first.md", "### First change\n");
    repo.commit_all("an entry");

    for args in [
        vec![],
        vec!["0.1.1"],
        vec!["v0.1.1", "2026-12-07"],
        vec!["0.1.1", "07-12-2026"],
        vec!["0.1.1", "2026-12-07; id"],
        vec!["0.1.1", "2026-12-07", "extra"],
    ] {
        assert_eq!(repo.release(&args).status.code(), Some(2), "{args:?}");
    }
    assert_eq!(repo.read("CHANGELOG.md"), CHANGELOG);
    assert_eq!(repo.git(&["status", "--porcelain"]), "");
}
