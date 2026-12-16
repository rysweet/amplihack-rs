//! Issue #2626: a checkout made by `--checkout-repo` has the repository's
//! pre-commit and pre-push hooks before its first commit.
//!
//! The clone is real: `https://github.com/` is rewritten to a local bare
//! origin through the child's own git config, and a stub `pre-commit` on the
//! child's PATH writes the two hook scripts the way `pre-commit install` does.
//! The process PATH and HOME are never changed.

use super::resolve_checkout_repo_in_with;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    bin: PathBuf,
    gitconfig: PathBuf,
}

impl Fixture {
    fn new(config_in_repo: bool) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let gitconfig = root.join("gitconfig");
        fs::write(
            &gitconfig,
            format!(
                "[user]\n\tname = Fixture\n\temail = fixture@example.invalid\n\
                 [init]\n\tdefaultBranch = main\n\
                 [url \"file://{}/origin/\"]\n\tinsteadOf = https://github.com/\n",
                root.display()
            ),
        )
        .unwrap();
        let fixture = Self {
            _temp: temp,
            root,
            bin,
            gitconfig,
        };

        let seed = fixture.root.join("seed");
        fs::create_dir_all(&seed).unwrap();
        fixture.git(&seed, &["init", "-q"]);
        fs::write(seed.join("README.md"), "fixture\n").unwrap();
        if config_in_repo {
            fs::write(seed.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();
        }
        fixture.git(&seed, &["add", "-A"]);
        fixture.git(&seed, &["commit", "-q", "-m", "seed"]);
        let origin = fixture.root.join("origin/owner/repo.git");
        fs::create_dir_all(origin.parent().unwrap()).unwrap();
        fixture.git(
            &fixture.root,
            &[
                "clone",
                "-q",
                "--bare",
                seed.to_str().unwrap(),
                origin.to_str().unwrap(),
            ],
        );
        fixture
    }

    /// A stub `pre-commit` whose `install` writes both hook scripts into the
    /// checkout's hooks directory, or fails while the fixture's `install-off`
    /// file exists. It sits first on the child's PATH, so a real `pre-commit`
    /// on the host is never reached.
    fn add_stub_pre_commit(&self) {
        let stub = self.bin.join("pre-commit");
        fs::write(
            &stub,
            "#!/bin/sh\n\
             [ \"$1\" = install ] || exit 3\n\
             [ ! -e \"$STUB_OFF\" ] || exit 5\n\
             dir=$(git rev-parse --path-format=absolute --git-path hooks) || exit 4\n\
             mkdir -p \"$dir\"\n\
             for h in pre-commit pre-push; do\n\
               printf '#!/bin/sh\\necho %s >> \"%s/ran\"\\n' \"$h\" \"$dir\" > \"$dir/$h\"\n\
               chmod +x \"$dir/$h\"\n\
             done\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn configure(&self, command: &mut Command) {
        let path = format!(
            "{}:{}",
            self.bin.display(),
            std::env::var("PATH").unwrap_or_default()
        );
        command
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("STUB_OFF", self.root.join("install-off"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", &self.gitconfig);
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let mut command = amplihack_git::command_in(dir);
        command.args(args);
        self.configure(&mut command);
        let output = command.output().unwrap();
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn checkout(&self) -> PathBuf {
        resolve_checkout_repo_in_with("owner/repo", &self.root.join("checkouts"), &|c| {
            self.configure(c)
        })
        .unwrap()
    }

    fn hooks_dir(&self, checkout: &Path) -> PathBuf {
        PathBuf::from(self.git(
            checkout,
            &["rev-parse", "--path-format=absolute", "--git-path", "hooks"],
        ))
    }
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[test]
fn fresh_checkout_has_both_hooks_and_its_first_commit_runs_pre_commit() {
    let fixture = Fixture::new(true);
    fixture.add_stub_pre_commit();

    let checkout = fixture.checkout();
    let hooks = fixture.hooks_dir(&checkout);
    assert!(is_executable(&hooks.join("pre-commit")));
    assert!(is_executable(&hooks.join("pre-push")));

    fs::write(checkout.join("change.txt"), "x\n").unwrap();
    fixture.git(&checkout, &["add", "change.txt"]);
    fixture.git(&checkout, &["commit", "-q", "-m", "first"]);
    let ran = fs::read_to_string(hooks.join("ran")).unwrap();
    assert_eq!(ran.lines().collect::<Vec<_>>(), ["pre-commit"]);
}

#[test]
fn reused_checkout_without_hooks_gets_them() {
    let fixture = Fixture::new(true);
    fixture.add_stub_pre_commit();
    fs::write(fixture.root.join("install-off"), "").unwrap();
    let checkout = fixture.checkout();
    let hooks = fixture.hooks_dir(&checkout);
    assert!(
        !hooks.join("pre-push").exists(),
        "a failed install leaves no hook"
    );

    fs::remove_file(fixture.root.join("install-off")).unwrap();
    assert_eq!(fixture.checkout(), checkout);
    assert!(is_executable(&hooks.join("pre-commit")));
    assert!(is_executable(&hooks.join("pre-push")));
}

#[test]
fn checkout_without_pre_commit_config_is_left_alone() {
    let fixture = Fixture::new(false);
    fixture.add_stub_pre_commit();

    let checkout = fixture.checkout();
    let hooks = fixture.hooks_dir(&checkout);
    assert!(!hooks.join("pre-commit").exists());
    assert!(!hooks.join("pre-push").exists());
}
