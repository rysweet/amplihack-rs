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

    /// Releases HEAD as `version` the way the release job does: the stamp
    /// commit is tagged on a detached HEAD, so the branch keeps its entry
    /// files. The release must have an entry to move.
    fn stamp(&self, version: &str, date: &str) -> Output {
        self.git(&["checkout", "-q", "--detach"]);
        let out = self.release(&[version, date]);
        assert_success(&out);
        let subject = format!("chore(release): stamp v{version}");
        self.git(&["commit", "-q", "-m", &subject]);
        self.git(&["tag", &format!("v{version}")]);
        self.git(&["checkout", "-q", "-"]);
        out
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

/// The script wrote to stderr a line that GitHub Actions shows as a warning
/// on the run summary, and that line holds `text`.
fn assert_warning(out: &Output, text: &str) {
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr
            .lines()
            .any(|line| line.starts_with("::warning::release-changelog: ") && line.contains(text)),
        "no warning holding {text:?} in:\n{stderr}"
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
    assert_warning(&out, "no change-log entry to move since v0.1.0");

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

    repo.stamp("0.1.1", "2026-12-06");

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
    assert_warning(&out, "no vM.N.P tag below v0.1.1");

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
    assert_warning(&out, "no merge base of HEAD and v0.1.0");

    assert_eq!(repo.read("CHANGELOG.md"), CHANGELOG);
    assert_eq!(repo.read("changelog.d/12-first.md"), "### First change\n");
    assert_eq!(
        repo.git(&["status", "--porcelain"]),
        "",
        "nothing staged or changed"
    );
}

/// Tags are ordered by number, not as text. The release after v0.1.9 is
/// v0.1.10, and the release after that compares with v0.1.10, not v0.1.9. In
/// text order either release would move an entry a second time.
#[test]
fn the_previous_release_is_the_newest_tag_below_in_numeric_order() {
    let repo = Fixture::new();
    repo.write("changelog.d/09-ninth.md", "### Ninth change\n");
    repo.commit_all("an entry");
    repo.stamp("0.1.9", "2026-12-05");

    repo.write("changelog.d/10-tenth.md", "### Tenth change\n");
    repo.commit_all("another entry");
    let out = repo.stamp("0.1.10", "2026-12-06");
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("(previous release: v0.1.9)"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let tagged = repo.git(&["show", "v0.1.10:CHANGELOG.md"]);
    assert!(
        tagged.contains("## [0.1.10] - 2026-12-06\n\n### Tenth change\n\n## [0.1.0]"),
        "{tagged}"
    );

    repo.write("changelog.d/11-eleventh.md", "### Eleventh change\n");
    repo.commit_all("a third entry");
    let out = repo.release(&["0.1.11", "2026-12-07"]);
    assert_success(&out);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("(previous release: v0.1.10)"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    let changelog = repo.read("CHANGELOG.md");
    assert!(
        changelog.contains("## [0.1.11] - 2026-12-07\n\n### Eleventh change\n\n## [0.1.0]"),
        "{changelog}"
    );
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status"]),
        "M\tCHANGELOG.md\nD\tchangelog.d/11-eleventh.md\n"
    );
}

/// An entry the script cannot move does not stop the release. It stays in
/// `changelog.d/`, a warning on the run summary names it, and the other
/// entries are moved.
#[test]
fn entries_that_cannot_be_moved_are_named_in_warnings_and_the_rest_are_moved() {
    let repo = Fixture::new();
    repo.write("changelog.d/12-first.md", "### First change\n");
    repo.write("changelog.d/34-empty.md", "");
    repo.write("changelog.d/56-blank.md", "\n  \n\t\n");
    repo.write(
        "changelog.d/78-directory.md/note.md",
        "### In a directory\n",
    );
    std::os::unix::fs::symlink("missing.md", repo.path().join("changelog.d/90-link.md")).unwrap();
    repo.write("changelog.d/91-a\"quote.md", "### Quoted name\n");
    repo.commit_all("entries");

    let out = repo.release(&["0.1.1", "2026-12-07"]);
    assert_success(&out);

    assert_eq!(
        repo.read("CHANGELOG.md"),
        "# Changelog\n\nIntro.\n\n---\n\n\
         ## [0.1.1] - 2026-12-07\n\n### First change\n\n\
         ## [0.1.0] - 2026-01-01\n\n- First.\n"
    );
    assert_eq!(
        repo.git(&["diff", "--cached", "--name-status"]),
        "M\tCHANGELOG.md\nD\tchangelog.d/12-first.md\n"
    );
    for (name, reason) in [
        ("changelog.d/34-empty.md", "it has no text"),
        ("changelog.d/56-blank.md", "it has no text"),
        ("changelog.d/78-directory.md", "it is not a regular file"),
        ("changelog.d/90-link.md", "it is not a regular file"),
        ("\"changelog.d/91-a\\\"quote.md\"", "git quotes its name"),
    ] {
        assert_warning(&out, &format!("{name} is not moved: {reason}"));
    }
    for name in [
        "34-empty.md",
        "56-blank.md",
        "78-directory.md/note.md",
        "91-a\"quote.md",
    ] {
        assert!(
            repo.path().join("changelog.d").join(name).exists(),
            "{name}"
        );
    }
    assert!(
        fs::symlink_metadata(repo.path().join("changelog.d/90-link.md")).is_ok(),
        "the link stays"
    );
}

/// With core.quotePath on, git prints a name holding a byte above 0x7f in
/// quotes, and git reads a path holding `*` as a pattern unless told it is
/// literal. Both entries are moved, and no other entry is removed.
#[test]
fn entry_names_with_non_ascii_or_pattern_characters_are_moved_as_written() {
    let repo = Fixture::new();
    repo.write("changelog.d/12-released.md", "### Released change\n");
    repo.commit_all("an entry");
    repo.stamp("0.1.1", "2026-12-06");

    repo.write("changelog.d/1*.md", "### Star change\n");
    repo.write("changelog.d/3800-café.md", "### Café change\n");
    repo.commit_all("two entries");

    let out = repo.release(&["0.1.2", "2026-12-07"]);
    assert_success(&out);
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("::warning::"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let changelog = repo.read("CHANGELOG.md");
    assert!(
        changelog.starts_with(
            "# Changelog\n\nIntro.\n\n---\n\n\
             ## [0.1.2] - 2026-12-07\n\n### Star change\n\n### Café change\n\n## [0.1.0]"
        ),
        "{changelog}"
    );
    assert!(
        repo.path().join("changelog.d/12-released.md").exists(),
        "the pattern changelog.d/1*.md would match the released entry too"
    );
    assert_eq!(
        repo.git(&[
            "-c",
            "core.quotePath=false",
            "diff",
            "--cached",
            "--name-status"
        ]),
        "M\tCHANGELOG.md\nD\tchangelog.d/1*.md\nD\tchangelog.d/3800-café.md\n"
    );
}

/// The release skips an entry it cannot move instead of failing, so this
/// check finds such an entry while its pull request is open. Every file
/// under `changelog.d/` is a regular file named in ASCII letters, digits and
/// hyphens with `.md` at the end, as `CONTRIBUTING.md` asks, and holds text.
#[test]
fn every_entry_file_in_the_repository_is_one_a_release_moves() {
    for entry in fs::read_dir(repo_root().join("changelog.d")).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().to_string_lossy().into_owned();
        let plain = name.strip_suffix(".md").is_some_and(|stem| {
            !stem.is_empty() && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        });
        assert!(
            plain,
            "changelog.d/{name}: name an entry <issue>-<a few words>.md in ASCII letters, digits and hyphens"
        );
        assert!(
            fs::symlink_metadata(entry.path()).unwrap().is_file(),
            "changelog.d/{name} is a regular file"
        );
        let text = fs::read_to_string(entry.path()).unwrap();
        assert!(
            text.lines().any(|line| !line.trim().is_empty()),
            "changelog.d/{name} has text"
        );
    }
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
