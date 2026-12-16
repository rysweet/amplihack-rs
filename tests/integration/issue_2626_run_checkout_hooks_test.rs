//! Issue #2626: a run's checkout runs the repository's pre-commit and pre-push
//! hooks from its first commit and its first push.
//!
//! Runs `amplifier-bundle/recipes/tests/test-issue-2626-run-checkout-hooks.sh`,
//! which drives the shipped setup steps and helpers against a local bare
//! remote with a stand-in `pre-commit`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::isolated_amplihack::isolated;

const SCRIPT: &str = "amplifier-bundle/recipes/tests/test-issue-2626-run-checkout-hooks.sh";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|path| path.join("amplifier-bundle/recipes").is_dir())
        .map(Path::to_path_buf)
        .expect("workspace must contain amplifier-bundle/recipes")
}

#[test]
fn run_checkout_hooks_shell_contract_passes() {
    let script = workspace_root().join(SCRIPT);
    assert!(script.is_file(), "missing {}", script.display());

    let fixture = tempfile::Builder::new()
        .prefix("issue-2626-hooks-")
        .tempdir()
        .expect("create owned fixture parent");
    let tmp = fixture.path().join("tmp");
    fs::create_dir(&tmp).expect("create owned TMPDIR");

    let out = isolated("bash")
        .arg(&script)
        .current_dir(fixture.path())
        .env("PATH", std::env::var_os("PATH").expect("host tool PATH"))
        .env("HOME", fixture.path())
        .env("TMPDIR", &tmp)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run the #2626 shell test");

    assert!(
        out.status.success(),
        "test-issue-2626-run-checkout-hooks.sh failed ({:?})\n--- stdout ---\n{}\n--- stderr ---\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    let left: Vec<_> = fs::read_dir(&tmp)
        .expect("list owned TMPDIR")
        .map(|entry| entry.expect("TMPDIR entry").file_name())
        .collect();
    assert!(left.is_empty(), "the shell test left {left:?} in TMPDIR");
}

// --- consensus publish with the pre-push hook removed -----------------------
//
// Runs consensus-publish's step9-commit, its recovery call and step10-create-pr,
// taken by id, through the real `recipe-runner-rs`, in a linked worktree whose
// repository has a `.pre-commit-config.yaml`. A stand-in `gh` on PATH records
// its calls. Skipped when the runner is not installed; CI installs it.

const BRANCH: &str = "feat/x";

fn runner() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("RECIPE_RUNNER_RS_PATH").map(PathBuf::from)
        && p.is_file()
    {
        return Some(p);
    }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|d| d.join("recipe-runner-rs"))
        .find(|c| c.is_file())
}

fn write_executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    fs::write(path, body).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

struct PublishFixture {
    temp: tempfile::TempDir,
}

impl PublishFixture {
    fn p(&self, rel: &str) -> PathBuf {
        self.temp.path().join(rel)
    }

    fn git(&self, dir: &Path, args: &[&str]) -> String {
        let out = isolated("git")
            .current_dir(dir)
            .env("HOME", self.p("home"))
            .env("TMPDIR", self.p("tmp"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
            ])
            .args(["-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .expect("run fixture git");
        assert!(
            out.status.success(),
            "fixture git {args:?} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A bare remote, a clone with the repository's config, and a linked
    /// worktree on a new branch with one uncommitted change. The clone's
    /// hooks folder has a pre-commit hook and, when `with_pre_push`, a
    /// pre-push hook; each records its name when it runs.
    fn new(with_pre_push: bool) -> Self {
        let f = PublishFixture {
            temp: tempfile::tempdir().expect("tempdir"),
        };
        for d in ["home", "tmp", "bin", "recipes", "work", "src"] {
            fs::create_dir_all(f.p(d)).unwrap();
        }
        let remote = f.p("remote.git").display().to_string();
        let (src, wt) = (f.p("src"), f.p("wt"));
        f.git(
            &f.p("tmp"),
            &["init", "-q", "--bare", "-b", "main", &remote],
        );
        f.git(&src, &["init", "-q", "-b", "main"]);
        f.git(&src, &["remote", "add", "origin", &remote]);
        fs::write(src.join(".pre-commit-config.yaml"), "repos: []\n").unwrap();
        fs::write(src.join("README.md"), "base\n").unwrap();
        f.git(&src, &["add", "-A"]);
        f.git(&src, &["commit", "-q", "-m", "base"]);
        f.git(&src, &["push", "-q", "origin", "main"]);
        f.git(&src, &["fetch", "-q", "origin"]);
        let wt_s = wt.display().to_string();
        f.git(
            &src,
            &[
                "worktree",
                "add",
                "-q",
                "--no-track",
                "-b",
                BRANCH,
                &wt_s,
                "origin/main",
            ],
        );
        fs::write(wt.join("change.txt"), "the run's change\n").unwrap();

        let log = f.p("hooks.log").display().to_string();
        let mut hooks = vec!["pre-commit"];
        if with_pre_push {
            hooks.push("pre-push");
        }
        for h in hooks {
            write_executable(
                &src.join(".git/hooks").join(h),
                &format!("#!/bin/sh\necho {h} >> '{log}'\n"),
            );
        }
        write_executable(
            &f.p("bin/amplihack"),
            "#!/bin/sh\n[ \"$1\" = hygiene ] && exit 0\necho \"fixture amplihack: $*\" >&2\nexit 99\n",
        );
        write_executable(
            &f.p("bin/gh"),
            &format!(
                "#!/bin/sh\necho \"$*\" >> '{}'\necho https://example.invalid/pull/1\n",
                f.p("gh.log").display()
            ),
        );
        f
    }

    fn recipe(&self) -> PathBuf {
        let path = workspace_root().join("amplifier-bundle/recipes/consensus-publish.yaml");
        let source: serde_yaml::Value =
            serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        let step = |id: &str| {
            source["steps"]
                .as_sequence()
                .unwrap()
                .iter()
                .find(|s| s["id"].as_str() == Some(id))
                .cloned()
                .unwrap_or_else(|| panic!("consensus-publish has no step {id}"))
        };
        let mut ctx = source["context"].as_mapping().cloned().unwrap_or_default();
        let mut setup = serde_yaml::Mapping::new();
        setup.insert(
            "worktree_path".into(),
            self.p("wt").display().to_string().into(),
        );
        setup.insert("branch_name".into(), BRANCH.into());
        ctx.insert("worktree_setup".into(), serde_yaml::Value::Mapping(setup));
        ctx.insert("task_description".into(), "run checkout hooks".into());
        ctx.insert("is_critical_code".into(), "false".into());
        let mut recipe = serde_yaml::Mapping::new();
        recipe.insert("name".into(), "fixture-consensus-publish".into());
        recipe.insert("version".into(), "1.0.0".into());
        recipe.insert("context".into(), serde_yaml::Value::Mapping(ctx));
        recipe.insert(
            "steps".into(),
            serde_yaml::Value::Sequence(vec![
                step("step9-commit"),
                step("step9-push-recovery"),
                step("step10-create-pr"),
            ]),
        );
        let out = self.p("recipes/fixture-consensus-publish.yaml");
        fs::write(&out, serde_yaml::to_string(&recipe).unwrap()).unwrap();
        out
    }

    /// Runs the recipe; returns the exit code and the runner's JSON.
    fn run(&self, runner: &Path) -> (i32, serde_json::Value, String) {
        let path = format!(
            "{}:{}",
            self.p("bin").display(),
            std::env::var("PATH").unwrap_or_default()
        );
        let out = isolated(runner)
            .current_dir(self.p("work"))
            .env("PATH", path)
            .env("HOME", self.p("home"))
            .env("TMPDIR", self.p("tmp"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AMPLIHACK_HOME", workspace_root())
            .env("RECIPE_RUNNER_NO_UPDATE_CHECK", "1")
            .env("AMPLIHACK_GIT_AUTHOR_NAME", "Fixture")
            .env("AMPLIHACK_GIT_AUTHOR_EMAIL", "fixture@example.com")
            .env("AMPLIHACK_GIT_COMMITTER_NAME", "Fixture")
            .env("AMPLIHACK_GIT_COMMITTER_EMAIL", "fixture@example.com")
            .env_remove("AMPLIHACK_PACKAGE_RECIPE_DIR")
            .env_remove("RECIPE_RUNNER_RECIPE_DIRS")
            .arg(self.recipe())
            .args(["--output-format", "json", "-C"])
            .arg(self.p("work"))
            .arg("-R")
            .arg(self.p("recipes"))
            .output()
            .expect("spawn recipe-runner-rs");
        let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
        let json = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!(
                "runner stdout is not JSON ({e}); stdout:\n{}\nstderr:\n{stderr}",
                String::from_utf8_lossy(&out.stdout)
            )
        });
        (out.status.code().unwrap_or(-1), json, stderr)
    }

    fn status(json: &serde_json::Value, id: &str) -> String {
        json["step_results"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|r| r["step_id"] == id)
            .and_then(|r| r["status"].as_str())
            .unwrap_or("absent")
            .to_string()
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.p(name)).unwrap_or_default()
    }

    fn remote_has_branch(&self) -> bool {
        isolated("git")
            .args(["--git-dir"])
            .arg(self.p("remote.git"))
            .args([
                "rev-parse",
                "-q",
                "--verify",
                &format!("refs/heads/{BRANCH}"),
            ])
            .output()
            .expect("git rev-parse")
            .status
            .success()
    }
}

#[test]
fn consensus_publish_without_pre_push_hook_fails_and_opens_no_pull_request() {
    let Some(runner) = runner() else {
        eprintln!("skipping: recipe-runner-rs not installed (CI installs it)");
        return;
    };
    let f = PublishFixture::new(false);
    let (code, json, stderr) = f.run(&runner);
    let debug = || format!("exit={code}\nstderr:\n{stderr}\njson:\n{json:#}");
    assert_ne!(code, 0, "the run must end at the hooks stop; {}", debug());
    assert_eq!(
        PublishFixture::status(&json, "step9-commit"),
        "failed",
        "{}",
        debug()
    );
    assert_ne!(
        PublishFixture::status(&json, "step10-create-pr"),
        "completed",
        "{}",
        debug()
    );
    assert!(
        !f.read("gh.log").contains("pr create"),
        "gh pr create ran after the stop: {}",
        f.read("gh.log")
    );
    assert!(
        !f.remote_has_branch(),
        "the branch reached the remote; {}",
        debug()
    );
    assert!(
        !f.read("hooks.log").contains("pre-push"),
        "a pre-push hook ran"
    );
    // The failed step keeps the helper's stderr, which names the missing hook.
    let error = json["step_results"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|r| r["step_id"] == "step9-commit")
        .and_then(|r| r["error"].as_str())
        .unwrap_or_default();
    assert!(
        error.contains("pre-push"),
        "step9-commit's error does not name the missing hook; {}",
        debug()
    );
}

#[test]
fn consensus_publish_with_both_hooks_pushes_and_opens_the_pull_request() {
    let Some(runner) = runner() else {
        eprintln!("skipping: recipe-runner-rs not installed (CI installs it)");
        return;
    };
    let f = PublishFixture::new(true);
    let (code, json, stderr) = f.run(&runner);
    let debug = || format!("exit={code}\nstderr:\n{stderr}\njson:\n{json:#}");
    assert_eq!(code, 0, "{}", debug());
    assert_eq!(
        PublishFixture::status(&json, "step10-create-pr"),
        "completed",
        "{}",
        debug()
    );
    assert!(f.read("gh.log").contains("pr create"), "{}", debug());
    assert!(
        f.remote_has_branch(),
        "the push did not publish; {}",
        debug()
    );
    assert!(
        f.read("hooks.log").contains("pre-push"),
        "the push ran no pre-push hook"
    );
}
