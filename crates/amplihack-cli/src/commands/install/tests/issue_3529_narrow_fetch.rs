//! Issue #3529: the release-tag fetch transfers only the paths the install
//! reads. A bare stand-in repository, served over `file://` with filters
//! allowed, takes the place of the code host through a `url.insteadOf` in a
//! private git config, which also turns HTTP and HTTPS off. No test here
//! uses the network.

use super::super::InstallMode;
use super::super::clone::which_git_in;
use super::super::framework_source::BinaryIdentity;
use super::super::run_install_with_fetcher;
use super::super::tag_fetch::{BoundedHttpGet, ReleaseTagFetcher, SourceFetchFailed, TagFetcher};
use super::issue_1955_support::*;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// The URL the fetcher uses. The private git config rewrites it.
const REPO_URL: &str = "https://github.com/rysweet/amplihack-rs";
const VERSION: &str = "1.2.99";
const LONG: Duration = Duration::from_secs(60);

/// Paths outside the ones the install reads. Each has content no other file
/// has, so its blob belongs to it alone. The last three share a prefix with a
/// path the install reads.
const DECOYS: [&str; 8] = [
    "README.md",
    "skills/decoy-skill/SKILL.md",
    "docs/other.md",
    "docs/claude/other/page.md",
    "docs/claude/commands/other/command.md",
    "docs/claude/commands/amplihack-old/command.md",
    "amplifier-bundle-extra/notes.md",
    "crates/decoy/Cargo.toml",
];

/// Is `rel` inside a path the install reads? Written out here, apart from the
/// list in the code, so the test states what the fetch must transfer.
fn install_reads(rel: &str) -> bool {
    rel == "Cargo.toml"
        || rel.starts_with("amplifier-bundle/")
        || rel.starts_with("docs/claude/commands/amplihack/")
}

/// The git on PATH, read under the lock that tests changing PATH take.
fn real_git() -> PathBuf {
    let _env = crate::test_support::env_lock()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    which_git_in(&std::env::var_os("PATH").unwrap()).unwrap()
}

/// Runs git with the stand-in's private config and no inherited repository
/// variables. The caller has taken the environment lock, or runs alone in its own
/// process, because other tests set hostile `GIT_*` values process-wide.
fn run_git(git: &Path, config: &Path, dir: &Path, args: &[&str]) -> String {
    let output = Command::new(git)
        .args(args)
        .current_dir(dir)
        .env("HOME", config.parent().unwrap())
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", config)
        .env("GIT_NO_LAZY_FETCH", "1")
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.invalid")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.invalid")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_OBJECT_DIRECTORY")
        .env_remove("GIT_ALTERNATE_OBJECT_DIRECTORIES")
        .env_remove("GIT_CONFIG_PARAMETERS")
        .env_remove("GIT_CONFIG_COUNT")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// A release tag in a bare repository, and the tree it was made from.
struct StandIn {
    git: PathBuf,
    /// The private git config: the `insteadOf`, and no HTTP or HTTPS.
    config: PathBuf,
    /// The tree committed and tagged, with its own `.git`.
    source: PathBuf,
    bare: PathBuf,
}

impl StandIn {
    /// A complete release tree at `version`, changed by `shape`, tagged in a
    /// bare repository that allows filters and any object to be requested.
    fn new(git: &Path, base: &Path, version: &str, shape: impl FnOnce(&Path)) -> Self {
        let source = base.join("source");
        write_release_tree(&source, version);
        shape(&source);
        let bare = base.join("stand-in.git");
        let config = base.join("git-home/.gitconfig");
        fs::create_dir_all(config.parent().unwrap()).unwrap();
        fs::write(
            &config,
            format!(
                "[url \"file://{}\"]\n\tinsteadOf = {REPO_URL}\n\
                 [protocol \"https\"]\n\tallow = never\n\
                 [protocol \"http\"]\n\tallow = never\n",
                bare.display()
            ),
        )
        .unwrap();
        run_git(git, &config, &source, &["init", "--quiet"]);
        run_git(git, &config, &source, &["add", "-A"]);
        run_git(
            git,
            &config,
            &source,
            &["commit", "--quiet", "--no-gpg-sign", "-m", "release"],
        );
        run_git(git, &config, &source, &["tag", &format!("v{version}")]);
        run_git(
            git,
            &config,
            base,
            &[
                "clone",
                "--quiet",
                "--bare",
                source.to_str().unwrap(),
                bare.to_str().unwrap(),
            ],
        );
        for setting in ["uploadpack.allowFilter", "uploadpack.allowAnySHA1InWant"] {
            run_git(git, &config, &bare, &["config", setting, "true"]);
        }
        Self {
            git: git.to_path_buf(),
            config,
            source,
            bare,
        }
    }

    /// The variables that point the fetcher's git at this stand-in.
    fn env(&self) -> [(&'static str, &OsStr); 3] {
        [
            ("HOME", self.config.parent().unwrap().as_os_str()),
            ("GIT_CONFIG_NOSYSTEM", OsStr::new("1")),
            ("GIT_CONFIG_GLOBAL", self.config.as_os_str()),
        ]
    }

    /// `(path, blob)` for every file and symlink in the tag.
    fn tag_blobs(&self, version: &str) -> BTreeMap<String, String> {
        run_git(
            &self.git,
            &self.config,
            &self.bare,
            &["ls-tree", "-r", "--full-tree", &format!("v{version}")],
        )
        .lines()
        .filter_map(|line| {
            let (meta, path) = line.split_once('\t')?;
            let mut fields = meta.split(' ');
            let (_mode, kind, oid) = (fields.next()?, fields.next()?, fields.next()?);
            (kind == "blob").then(|| (path.to_string(), oid.to_string()))
        })
        .collect()
    }

    /// The object ids in `repo`'s own store. Listing them starts no download.
    fn local_objects(&self, repo: &Path) -> BTreeSet<String> {
        run_git(
            &self.git,
            &self.config,
            repo,
            &[
                "cat-file",
                "--batch-all-objects",
                "--batch-check=%(objectname)",
            ],
        )
        .lines()
        .map(str::to_string)
        .collect()
    }
}

/// A release tree as a tag has it: the bundle with its home instructions and a
/// symlink inside it, the root `Cargo.toml`, two slash commands, and decoys.
fn write_release_tree(root: &Path, version: &str) {
    release_tree(root, version);
    let bundle = root.join("amplifier-bundle");
    fs::write(
        bundle.join("context/AMPLIHACK_HOME_CLAUDE.md"),
        "# home instructions\n",
    )
    .unwrap();
    std::os::unix::fs::symlink("marker.txt", bundle.join("agents/link-to-marker")).unwrap();
    fs::write(
        root.join("docs/claude/commands/amplihack/second-command.md"),
        "# second command\n",
    )
    .unwrap();
    for decoy in DECOYS {
        let path = root.join(decoy);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, format!("decoy content of {decoy}\n")).unwrap();
    }
}

/// Files and symlinks under `root`, outside `.git`, with their contents or
/// link targets.
fn files_under(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            if rel == ".git" {
                continue;
            }
            let meta = fs::symlink_metadata(&path).unwrap();
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.insert(rel, target.to_str().unwrap().as_bytes().to_vec());
            } else if meta.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(rel, fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn no_tarball() -> Box<BoundedHttpGet> {
    Box::new(|_: &str, _: Duration| anyhow::bail!("the tarball route is not used here"))
}

fn expect_failed(result: anyhow::Result<PathBuf>) {
    let err = result.expect_err("the fetch must fail");
    assert!(
        matches!(
            err.downcast_ref::<SourceFetchFailed>(),
            Some(SourceFetchFailed::Failed { .. })
        ),
        "expected SourceFetchFailed::Failed, got: {err:#}"
    );
}

fn version() -> semver::Version {
    semver::Version::parse(VERSION).unwrap()
}

// ── Test 1: the git route transfers only what the install reads ──

#[test]
fn the_git_route_transfers_only_the_paths_the_install_reads() {
    let git = real_git();
    let temp = crate::test_support::tempdir_outside_framework_roots();
    let stand_in = StandIn::new(&git, temp.path(), VERSION, |_| {});
    let tarball_calls = std::rc::Rc::new(std::cell::Cell::new(0));
    let counted = std::rc::Rc::clone(&tarball_calls);
    let fetcher = ReleaseTagFetcher {
        git: Some(git.clone()),
        http: Box::new(move |_: &str, _: Duration| {
            counted.set(counted.get() + 1);
            anyhow::bail!("the tarball route is not used here")
        }),
    };
    let dest = temp.path().join("dest");
    let env = stand_in.env();
    let vars: Vec<(&str, Option<&OsStr>)> = env.iter().map(|(k, v)| (*k, Some(*v))).collect();

    let (root, local) = crate::test_support::with_env(&vars, || {
        let root = fetcher
            .fetch(&version(), &dest, LONG)
            .unwrap_or_else(|e| panic!("{e:#}"));
        let local = stand_in.local_objects(&root);
        (root, local)
    });

    assert_eq!(tarball_calls.get(), 0, "the git route must be enough");
    let expected: BTreeMap<String, Vec<u8>> = files_under(&stand_in.source)
        .into_iter()
        .filter(|(rel, _)| install_reads(rel))
        .collect();
    assert!(expected.contains_key("amplifier-bundle/agents/link-to-marker"));
    assert!(expected.contains_key("docs/claude/commands/amplihack/second-command.md"));
    let fetched = files_under(&root);
    assert_eq!(
        fetched.keys().collect::<Vec<_>>(),
        expected.keys().collect::<Vec<_>>(),
        "the work tree must contain exactly the files the install reads"
    );
    assert!(
        fetched == expected,
        "the fetched files must match the tag's"
    );

    let blobs = stand_in.tag_blobs(VERSION);
    let read_blobs: BTreeSet<&String> = blobs
        .iter()
        .filter(|(path, _)| install_reads(path))
        .map(|(_, oid)| oid)
        .collect();
    let all_blobs: BTreeSet<&String> = blobs.values().collect();
    let transferred: Vec<&String> = local.iter().filter(|oid| all_blobs.contains(oid)).collect();
    for oid in &transferred {
        assert!(
            read_blobs.contains(oid),
            "a file outside the paths the install reads was transferred: {oid}"
        );
    }
    assert_eq!(
        transferred.len(),
        read_blobs.len(),
        "every file the install reads must be there"
    );
    for decoy in DECOYS {
        let oid = &blobs[decoy];
        assert!(!local.contains(oid), "{decoy} was transferred");
    }
}

/// Every entry under `root`: its kind, permission bits, and contents or link
/// target. The one time-recording field, the time in each release's
/// `.complete` marker, is left out.
fn install_snapshot(root: &Path) -> BTreeMap<String, String> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path
                .strip_prefix(root)
                .unwrap()
                .to_str()
                .unwrap()
                .to_string();
            let meta = fs::symlink_metadata(&path).unwrap();
            let mode = meta.permissions().mode() & 0o7777;
            if meta.file_type().is_symlink() {
                let target = fs::read_link(&path).unwrap();
                out.insert(rel, format!("link {}", target.display()));
            } else if meta.is_dir() {
                out.insert(rel, format!("dir {mode:o}"));
                walk(root, &path, out);
            } else if rel.starts_with(".amplihack/releases/") && rel.ends_with("/.complete") {
                out.insert(rel, format!("file {mode:o} <time>"));
            } else {
                let body = fs::read(&path).unwrap();
                out.insert(rel, format!("file {mode:o} {body:?}"));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

/// Points the fetcher's git at `stand_in` for the rest of the test.
fn use_stand_in(fx: &mut InstallEnv, stand_in: &StandIn) {
    for (name, value) in stand_in.env().into_iter().skip(1) {
        fx.env.set(name, value);
    }
    fx.env.unset("AMPLIHACK_HOME");
    fx.env.unset("CODEX_HOME");
}

/// `install --force-refresh` with `fetcher` as the only source.
fn install_from(fetcher: &dyn TagFetcher) -> anyhow::Result<()> {
    let binary = BinaryIdentity {
        version: crate::VERSION.to_string(),
        may_fetch: true,
    };
    run_install_with_fetcher(
        None,
        false,
        true,
        false,
        InstallMode::Explicit,
        &binary,
        fetcher,
    )
}

fn empty_directory(dir: &Path) {
    for entry in fs::read_dir(dir).unwrap() {
        remove(entry.unwrap().path());
    }
}

#[test]
fn an_install_from_the_narrow_fetch_matches_an_install_from_the_full_tree() {
    if crate::test_support::isolated_install_test() {
        return;
    }
    let git = real_git();
    let temp = crate::test_support::tempdir_outside_framework_roots();
    let stand_in = StandIn::new(&git, temp.path(), crate::VERSION, |_| {});
    let full_tree = {
        let (git, config, bare) = (git.clone(), stand_in.config.clone(), stand_in.bare.clone());
        FakeFetcher::new(move |destination| {
            let tag = format!("v{}", crate::VERSION);
            run_git(
                &git,
                &config,
                destination,
                &[
                    "clone",
                    "--quiet",
                    "--branch",
                    &tag,
                    &format!("file://{}", bare.display()),
                    "repo",
                ],
            );
            Ok(destination.join("repo"))
        })
    };
    let narrow = ReleaseTagFetcher {
        git: Some(git.clone()),
        http: no_tarball(),
    };
    // One HOME for both installs, so paths recorded in the install are equal.
    let mut fx = InstallEnv::new();
    use_stand_in(&mut fx, &stand_in);
    assert!(install_snapshot(&fx.home).is_empty());

    install_from(&full_tree).unwrap_or_else(|e| panic!("{e:#}"));
    let from_full_tree = install_snapshot(&fx.home);
    empty_directory(&fx.home);
    install_from(&narrow).unwrap_or_else(|e| panic!("{e:#}"));
    let from_narrow_fetch = install_snapshot(&fx.home);

    assert_eq!(full_tree.call_count(), 1);
    for installed in [
        ".claude/commands/amplihack/second-command.md",
        ".amplihack/CLAUDE.md",
    ] {
        assert!(
            from_full_tree.contains_key(installed),
            "{installed} must be installed: {:?}",
            from_full_tree.keys().collect::<Vec<_>>()
        );
    }
    let differences: Vec<String> = from_full_tree
        .keys()
        .chain(from_narrow_fetch.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|rel| from_full_tree.get(*rel) != from_narrow_fetch.get(*rel))
        .map(|rel| {
            format!(
                "{rel}:\n  full tree: {:?}\n  narrow fetch: {:?}",
                from_full_tree.get(rel),
                from_narrow_fetch.get(rel)
            )
        })
        .collect();
    assert!(
        differences.is_empty(),
        "the two installs differ:\n{}",
        differences.join("\n")
    );
}

// ── Test 2: a tree without a path the install reads is rejected ──

/// `(case, change to a complete tree, whether the fetch succeeds)`.
type Case = (&'static str, fn(&Path), bool);

fn remove(path: PathBuf) {
    if fs::symlink_metadata(&path).unwrap().is_dir() {
        fs::remove_dir_all(path).unwrap();
    } else {
        fs::remove_file(path).unwrap();
    }
}

const MISSING_PATH_CASES: [Case; 4] = [
    ("complete", |_| {}, true),
    (
        "no bundle",
        |root| remove(root.join("amplifier-bundle")),
        false,
    ),
    (
        "no Cargo.toml",
        |root| remove(root.join("Cargo.toml")),
        false,
    ),
    (
        "no commands",
        |root| remove(root.join("docs/claude/commands/amplihack")),
        false,
    ),
];

#[test]
fn a_tag_without_a_path_the_install_reads_is_rejected_by_the_git_route() {
    let git = real_git();
    let wrong_kind: [Case; 2] = [
        (
            "Cargo.toml is a directory",
            |root| {
                remove(root.join("Cargo.toml"));
                fs::create_dir_all(root.join("Cargo.toml")).unwrap();
                fs::write(root.join("Cargo.toml/inner.toml"), "[package]\n").unwrap();
            },
            false,
        ),
        (
            "the bundle is a symlink",
            |root| {
                let bundle = root.join("amplifier-bundle");
                fs::rename(&bundle, root.join("bundle-elsewhere")).unwrap();
                std::os::unix::fs::symlink("bundle-elsewhere", bundle).unwrap();
            },
            false,
        ),
    ];
    for (case, shape, succeeds) in MISSING_PATH_CASES.into_iter().chain(wrong_kind) {
        let temp = crate::test_support::tempdir_outside_framework_roots();
        let stand_in = StandIn::new(&git, temp.path(), VERSION, shape);
        let fetcher = ReleaseTagFetcher {
            git: Some(git.clone()),
            http: no_tarball(),
        };
        let env = stand_in.env();
        let vars: Vec<(&str, Option<&OsStr>)> = env.iter().map(|(k, v)| (*k, Some(*v))).collect();

        let result = crate::test_support::with_env(&vars, || {
            fetcher.fetch(&version(), &temp.path().join("dest"), LONG)
        });

        if succeeds {
            result.unwrap_or_else(|e| panic!("{case}: {e:#}"));
        } else {
            expect_failed(result);
        }
    }
}

fn gzip_tar_of(tree: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    {
        let encoder = flate2::write::GzEncoder::new(&mut bytes, flate2::Compression::fast());
        let mut builder = tar::Builder::new(encoder);
        builder.follow_symlinks(false);
        builder
            .append_dir_all(tree.file_name().unwrap(), tree)
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
    }
    bytes
}

#[test]
fn a_tag_tarball_without_a_path_the_install_reads_is_rejected() {
    for (case, shape, succeeds) in MISSING_PATH_CASES {
        let temp = crate::test_support::tempdir_outside_framework_roots();
        let tree = temp.path().join(format!("amplihack-rs-{VERSION}"));
        write_release_tree(&tree, VERSION);
        shape(&tree);
        let archive = gzip_tar_of(&tree);
        let fetcher = ReleaseTagFetcher {
            git: None,
            http: Box::new(move |_: &str, _: Duration| Ok(archive.clone())),
        };
        let dest = temp.path().join("dest");
        fs::create_dir_all(&dest).unwrap();

        let result = fetcher.fetch(&version(), &dest, LONG);

        if succeeds {
            result.unwrap_or_else(|e| panic!("{case}: {e:#}"));
        } else {
            expect_failed(result);
        }
    }
}

#[test]
fn an_install_from_a_tag_without_the_commands_installs_nothing() {
    if crate::test_support::isolated_install_test() {
        return;
    }
    let git = real_git();
    let temp = crate::test_support::tempdir_outside_framework_roots();
    let stand_in = StandIn::new(&git, temp.path(), crate::VERSION, |root| {
        remove(root.join("docs/claude/commands/amplihack"))
    });
    let fetcher = ReleaseTagFetcher {
        git: Some(git.clone()),
        http: no_tarball(),
    };
    let mut fx = InstallEnv::new();
    use_stand_in(&mut fx, &stand_in);
    let marker = super::super::fetch_backoff::marker_path(&fx.home.join(".amplihack"));

    let err = install_from(&fetcher).expect_err("a tag without the commands must not be installed");

    assert!(
        matches!(
            err.downcast_ref::<SourceFetchFailed>(),
            Some(SourceFetchFailed::Failed { .. })
        ),
        "expected SourceFetchFailed::Failed, got: {err:#}"
    );
    let written: Vec<String> = install_snapshot(&fx.home)
        .into_keys()
        .filter(|rel| fx.home.join(rel) != marker && rel != ".amplihack")
        .collect();
    assert!(
        written.is_empty(),
        "only the fetch's failure record may be written: {written:?}"
    );
}
