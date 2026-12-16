//! Issue #2626: `install_repo_hooks` puts both hook types in a checkout that
//! has a `.pre-commit-config.yaml`, and never installs over `core.hooksPath`.
#![cfg(unix)]

use amplihack_git::{RepoHooksOutcome, install_repo_hooks_with};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture {
    _temp: tempfile::TempDir,
    root: PathBuf,
    repo: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().to_path_buf();
        let bin = root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let stub = bin.join("pre-commit");
        fs::write(
            &stub,
            "#!/bin/sh\n\
             echo \"$@\" >> \"$STUB_CALLS\"\n\
             dir=$(git rev-parse --path-format=absolute --git-path hooks) || exit 4\n\
             mkdir -p \"$dir\"\n\
             for h in pre-commit pre-push; do printf '#!/bin/sh\\n' > \"$dir/$h\"; chmod +x \"$dir/$h\"; done\n",
        )
        .unwrap();
        fs::set_permissions(&stub, fs::Permissions::from_mode(0o755)).unwrap();
        fs::write(root.join("gitconfig"), "").unwrap();
        let repo = root.join("repo");
        fs::create_dir_all(&repo).unwrap();
        let fixture = Self {
            _temp: temp,
            root,
            repo,
        };
        fixture.git(&["init", "-q"]);
        fs::write(fixture.repo.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();
        fixture
    }

    fn configure(&self, command: &mut Command) {
        let path = format!(
            "{}:{}",
            self.root.join("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        command
            .env("PATH", path)
            .env("HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", self.root.join("gitconfig"))
            .env("STUB_CALLS", self.root.join("calls"));
    }

    fn git(&self, args: &[&str]) {
        let mut command = amplihack_git::command_in(&self.repo);
        command.args(args);
        self.configure(&mut command);
        assert!(command.status().unwrap().success(), "git {args:?}");
    }

    fn install(&self) -> RepoHooksOutcome {
        install_repo_hooks_with(&self.repo, &|c| self.configure(c))
    }

    fn calls(&self) -> String {
        fs::read_to_string(self.root.join("calls")).unwrap_or_default()
    }
}

fn hook(dir: &Path, name: &str) -> PathBuf {
    dir.join(name)
}

#[test]
fn installs_both_hook_types_once() {
    let fixture = Fixture::new();
    let hooks = fixture.repo.join(".git/hooks");

    match fixture.install() {
        RepoHooksOutcome::Installed { hooks_dir } => {
            assert_eq!(
                hooks_dir.canonicalize().unwrap(),
                hooks.canonicalize().unwrap()
            )
        }
        other => panic!("expected Installed, got {other:?}"),
    }
    assert_eq!(
        fixture.calls().trim(),
        "install --allow-missing-config --hook-type pre-commit --hook-type pre-push"
    );
    assert!(hook(&hooks, "pre-commit").is_file());
    assert!(hook(&hooks, "pre-push").is_file());

    assert_eq!(fixture.install(), RepoHooksOutcome::Present);
    assert_eq!(fixture.calls().lines().count(), 1, "no second install");
}

#[test]
fn a_non_executable_pre_push_is_reinstalled() {
    let fixture = Fixture::new();
    fixture.install();
    let pre_push = fixture.repo.join(".git/hooks/pre-push");
    fs::set_permissions(&pre_push, fs::Permissions::from_mode(0o644)).unwrap();

    assert!(matches!(
        fixture.install(),
        RepoHooksOutcome::Installed { .. }
    ));
    assert_eq!(fixture.calls().lines().count(), 2);
}

#[test]
fn never_installs_over_core_hooks_path() {
    let fixture = Fixture::new();
    fixture.git(&["config", "core.hooksPath", "custom-hooks"]);

    assert_eq!(
        fixture.install(),
        RepoHooksOutcome::HooksPathConfigured {
            missing: vec!["pre-commit".into(), "pre-push".into()]
        }
    );
    assert_eq!(fixture.calls(), "", "pre-commit install must not run");
    assert!(!fixture.repo.join("custom-hooks").exists());
}

#[test]
fn a_repository_without_pre_commit_config_is_left_alone() {
    let fixture = Fixture::new();
    fs::remove_file(fixture.repo.join(".pre-commit-config.yaml")).unwrap();

    assert_eq!(fixture.install(), RepoHooksOutcome::NotConfigured);
    assert_eq!(fixture.calls(), "");
}
