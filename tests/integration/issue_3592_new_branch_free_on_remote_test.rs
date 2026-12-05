//! Issue #3592: a branch that build setup creates new from the base takes a
//! name that no branch on the remote has, and gets no upstream until its
//! first push. A branch the run was asked to continue (`existing_branch`)
//! keeps its name and its upstream, and a clean branch that setup resumes is
//! linked to the remote branch of its name.
//!
//! Each test runs the setup step of a recipe as the runner runs it, against
//! a bare remote and clones under the test's own temporary folder, with a
//! private `HOME` and with `AMPLIHACK_HOME` and `CODEX_HOME` unset. The
//! bundle's tools are found through the clone's own `amplifier-bundle/tools`.
//!
//! The first part of an issue is built by one clone, pushed and merged. A
//! second clone then sets up a build with the same task, which derives the
//! same name. Results are read from refs, branch configuration and the
//! step's JSON, never from messages.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;
use tempfile::TempDir;

fn workspace_root() -> PathBuf {
    let mut p = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    p.pop();
    p.pop();
    p
}

#[derive(Clone, Copy, Debug)]
enum Recipe {
    Workflow,
    Consensus,
}

/// The shell of the recipe's setup step: the `command:` of step 4, or the
/// fenced block the consensus step gives its agent to run.
fn setup_script(recipe: Recipe) -> String {
    let (file, id) = match recipe {
        Recipe::Workflow => ("workflow-worktree.yaml", "step-04-setup-worktree"),
        Recipe::Consensus => ("consensus-issue-worktree.yaml", "step3-setup-worktree"),
    };
    let path = workspace_root().join("amplifier-bundle/recipes").join(file);
    let doc: serde_yaml::Value = serde_yaml::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let step = doc["steps"]
        .as_sequence()
        .unwrap()
        .iter()
        .find(|s| s["id"].as_str() == Some(id))
        .unwrap_or_else(|| panic!("{file} has no step {id}"));
    match recipe {
        Recipe::Workflow => step["command"].as_str().unwrap().to_owned(),
        Recipe::Consensus => {
            let prompt = step["prompt"].as_str().unwrap();
            let start = prompt.find("```bash\n").expect("a bash block") + "```bash\n".len();
            let end = start + prompt[start..].find("\n```").expect("the block's end");
            prompt[start..end].to_owned()
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = amplihack_git::command_in(dir)
        .args(["-c", "user.name=T", "-c", "user.email=t@example.invalid"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} in {}: {out:?}",
        dir.display()
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// `git config --get`, or `None` when the key is not set.
fn config(dir: &Path, key: &str) -> Option<String> {
    let out = amplihack_git::command_in(dir)
        .args(["config", "--get", key])
        .output()
        .unwrap();
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

struct World {
    _tmp: TempDir,
    base: PathBuf,
    origin: PathBuf,
    home: PathBuf,
}

impl World {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let base = tmp.path().canonicalize().unwrap();
        let origin = base.join("origin.git");
        let home = base.join("home");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&origin).unwrap();
        git(&origin, &["init", "-q", "--bare", "-b", "main"]);
        let seed = base.join("seed");
        fs::create_dir_all(&seed).unwrap();
        git(&seed, &["init", "-q", "-b", "main"]);
        fs::write(seed.join("a.txt"), "a\n").unwrap();
        git(&seed, &["add", "."]);
        git(&seed, &["commit", "-qm", "base"]);
        git(&seed, &["push", "-q", origin.to_str().unwrap(), "main"]);
        World {
            _tmp: tmp,
            base,
            origin,
            home,
        }
    }

    /// A new clone of the remote with the bundle's tools in
    /// `amplifier-bundle/tools`, kept out of `git status`.
    fn clone(&self, name: &str) -> PathBuf {
        let dir = self.base.join(name);
        git(
            &self.base,
            &[
                "clone",
                "-q",
                self.origin.to_str().unwrap(),
                dir.to_str().unwrap(),
            ],
        );
        let tools = dir.join("amplifier-bundle/tools");
        fs::create_dir_all(&tools).unwrap();
        for entry in fs::read_dir(workspace_root().join("amplifier-bundle/tools")).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_file() {
                fs::copy(entry.path(), tools.join(entry.file_name())).unwrap();
            }
        }
        let exclude = dir.join(".git/info/exclude");
        let mut text = fs::read_to_string(&exclude).unwrap_or_default();
        text.push_str("amplifier-bundle/\nworktrees/\n");
        fs::write(&exclude, text).unwrap();
        dir
    }

    /// Run the setup step in `repo` and return its JSON.
    fn setup(&self, recipe: Recipe, repo: &Path, existing_branch: &str) -> Value {
        let mut cmd = crate::isolated_amplihack::isolated("bash");
        cmd.arg("-c")
            .arg(setup_script(recipe))
            .current_dir(repo)
            .env("HOME", &self.home)
            .env("XDG_RUNTIME_DIR", self.base.join("runtime"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("REPO_PATH", repo)
            .env("BRANCH_PREFIX", "feat")
            .env("ISSUE_NUMBER", "3592")
            .env("TASK_DESCRIPTION", "widget parser")
            .env("EXISTING_BRANCH", existing_branch)
            .env("PR_NUMBER", "")
            .env("WORKTREE_DIR", "")
            .env_remove("AMPLIHACK_HOME")
            .env_remove("CODEX_HOME");
        let out = cmd.output().unwrap();
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success(),
            "{recipe:?} setup: {}\nstdout: {stdout}\nstderr: {}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
        let line = stdout
            .lines()
            .rev()
            .find(|l| l.trim_start().starts_with('{'))
            .unwrap_or_else(|| panic!("no JSON line in: {stdout}"));
        serde_json::from_str(line).unwrap()
    }

    fn remote_ref(&self, branch: &str) -> String {
        git(
            &self.origin,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                &format!("refs/heads/{branch}"),
            ],
        )
    }

    /// The first part of the issue: built on the derived branch, pushed and
    /// merged into `main`, which then moves on. Returns the derived name.
    fn first_part_merged(&self, recipe: Recipe) -> String {
        let first = self.clone("first");
        let made = self.setup(recipe, &first, "");
        let derived = made["branch_name"].as_str().unwrap().to_owned();
        let wt = PathBuf::from(made["worktree_path"].as_str().unwrap());
        fs::write(wt.join("part-one.txt"), "one\n").unwrap();
        git(&wt, &["add", "part-one.txt"]);
        git(&wt, &["commit", "-qm", "part one"]);
        git(&wt, &["push", "-q", "-u", "origin", &derived]);
        git(
            &first,
            &["merge", "-q", "--no-ff", "-m", "merge part one", &derived],
        );
        fs::write(first.join("later.txt"), "later\n").unwrap();
        git(&first, &["add", "later.txt"]);
        git(&first, &["commit", "-qm", "later work on main"]);
        git(&first, &["push", "-q", "origin", "main"]);
        derived
    }
}

fn new_build_takes_a_free_name(recipe: Recipe) {
    let w = World::new();
    let derived = w.first_part_merged(recipe);
    let merged_tip = w.remote_ref(&derived);
    assert!(
        !merged_tip.is_empty(),
        "the first part's branch is on the remote"
    );

    let second = w.clone("second");
    let made = w.setup(recipe, &second, "");
    let branch = made["branch_name"].as_str().unwrap().to_owned();
    let wt = PathBuf::from(made["worktree_path"].as_str().unwrap());

    assert_ne!(branch, derived, "the new build's branch has another name");
    assert_eq!(
        w.remote_ref(&branch),
        "",
        "the remote has no branch of the new name"
    );
    assert_eq!(
        git(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{branch}")
    );
    assert_eq!(
        git(&wt, &["rev-parse", "HEAD"]),
        w.remote_ref("main"),
        "the new branch starts at the base"
    );
    assert_eq!(config(&wt, &format!("branch.{branch}.merge")), None);
    assert_eq!(config(&wt, &format!("branch.{branch}.remote")), None);
    if matches!(recipe, Recipe::Workflow) {
        // The step's JSON is the run's record of the replaced name.
        assert_eq!(made["derived_branch_name"].as_str(), Some(derived.as_str()));
    }

    // The first push gives the branch its upstream, and the merged branch on
    // the remote is as it was.
    fs::write(wt.join("part-two.txt"), "two\n").unwrap();
    git(&wt, &["add", "part-two.txt"]);
    git(&wt, &["commit", "-qm", "part two"]);
    git(&wt, &["push", "-q", "-u", "origin", "HEAD"]);
    assert_eq!(
        config(&wt, &format!("branch.{branch}.merge")),
        Some(format!("refs/heads/{branch}"))
    );
    assert_eq!(w.remote_ref(&branch), git(&wt, &["rev-parse", "HEAD"]));
    assert_eq!(w.remote_ref(&derived), merged_tip);
}

fn existing_branch_is_reused_with_its_upstream(recipe: Recipe) {
    let w = World::new();
    let derived = w.first_part_merged(recipe);
    let merged_tip = w.remote_ref(&derived);

    let second = w.clone("second");
    let made = w.setup(recipe, &second, &derived);
    let wt = PathBuf::from(made["worktree_path"].as_str().unwrap());

    assert_eq!(made["branch_name"].as_str(), Some(derived.as_str()));
    assert_eq!(
        git(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{derived}")
    );
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), merged_tip);
    assert_eq!(
        config(&wt, &format!("branch.{derived}.remote")).as_deref(),
        Some("origin")
    );
    assert_eq!(
        config(&wt, &format!("branch.{derived}.merge")),
        Some(format!("refs/heads/{derived}"))
    );
    assert_eq!(w.remote_ref(&derived), merged_tip);
}

/// A clean branch that setup resumes, while the remote has a branch of its
/// name, is linked to that branch, so a plain `git push` of a new commit
/// goes there. With `drop_worktree` setup attaches the branch to a new
/// worktree; without it, setup reuses the branch's worktree.
fn a_resumed_branch_is_linked_to_its_remote_branch(recipe: Recipe, drop_worktree: bool) {
    let w = World::new();
    let repo = w.clone("only");
    let made = w.setup(recipe, &repo, "");
    let branch = made["branch_name"].as_str().unwrap().to_owned();
    let wt = PathBuf::from(made["worktree_path"].as_str().unwrap());
    // The branch goes to the remote at the base, and the push links nothing.
    git(&wt, &["push", "-q", "origin", &branch]);
    assert_eq!(config(&wt, &format!("branch.{branch}.remote")), None);
    assert_eq!(config(&wt, &format!("branch.{branch}.merge")), None);
    if drop_worktree {
        git(&repo, &["worktree", "remove", wt.to_str().unwrap()]);
    }

    let again = w.setup(recipe, &repo, "");
    assert_eq!(again["branch_name"].as_str(), Some(branch.as_str()));
    let wt = PathBuf::from(again["worktree_path"].as_str().unwrap());
    assert_eq!(
        git(&wt, &["symbolic-ref", "HEAD"]),
        format!("refs/heads/{branch}")
    );
    assert_eq!(
        config(&wt, &format!("branch.{branch}.remote")).as_deref(),
        Some("origin")
    );
    assert_eq!(
        config(&wt, &format!("branch.{branch}.merge")),
        Some(format!("refs/heads/{branch}"))
    );

    fs::write(wt.join("more.txt"), "more\n").unwrap();
    git(&wt, &["add", "more.txt"]);
    git(&wt, &["commit", "-qm", "more work"]);
    // With push.default=simple a plain push needs an upstream of the same name.
    git(&wt, &["-c", "push.default=simple", "push", "-q"]);
    assert_eq!(w.remote_ref(&branch), git(&wt, &["rev-parse", "HEAD"]));
}

#[test]
fn a_reused_clean_branch_is_linked_to_the_remote_branch_of_its_name() {
    a_resumed_branch_is_linked_to_its_remote_branch(Recipe::Workflow, false);
}

#[test]
fn a_reattached_clean_branch_is_linked_to_the_remote_branch_of_its_name() {
    a_resumed_branch_is_linked_to_its_remote_branch(Recipe::Workflow, true);
}

#[test]
fn a_consensus_build_links_a_reused_clean_branch_to_the_remote_branch() {
    a_resumed_branch_is_linked_to_its_remote_branch(Recipe::Consensus, false);
}

#[test]
fn a_consensus_build_links_a_reattached_clean_branch_to_the_remote_branch() {
    a_resumed_branch_is_linked_to_its_remote_branch(Recipe::Consensus, true);
}

#[test]
fn a_new_build_takes_a_name_the_remote_does_not_have() {
    new_build_takes_a_free_name(Recipe::Workflow);
}

#[test]
fn a_new_consensus_build_takes_a_name_the_remote_does_not_have() {
    new_build_takes_a_free_name(Recipe::Consensus);
}

#[test]
fn existing_branch_reuses_the_remote_branch_and_links_its_upstream() {
    existing_branch_is_reused_with_its_upstream(Recipe::Workflow);
}

#[test]
fn existing_branch_in_a_consensus_build_reuses_the_remote_branch() {
    existing_branch_is_reused_with_its_upstream(Recipe::Consensus);
}

/// A name the remote does not have is kept as derived: the first build of an
/// issue is not renamed.
#[test]
fn a_first_build_keeps_the_derived_name() {
    let w = World::new();
    let repo = w.clone("only");
    let made = w.setup(Recipe::Workflow, &repo, "");
    assert_eq!(made["branch_name"], made["derived_branch_name"]);
    let branch = made["branch_name"].as_str().unwrap();
    let wt = PathBuf::from(made["worktree_path"].as_str().unwrap());
    assert_eq!(git(&wt, &["rev-parse", "HEAD"]), w.remote_ref("main"));
    assert_eq!(config(&wt, &format!("branch.{branch}.merge")), None);
}
