//! Issue #3462: the pinned `frontend-design` skill. A fake fetcher stands in
//! for the network, and every install runs in a temporary home.

use super::frontend_design::{self, Fetcher, Outcome};
use super::helpers::*;
use super::*;
use crate::commands::directory::index::{index_path, read_index};
use std::cell::RefCell;
use std::fs;
use std::path::Path;

const SKILL: &str = "---\nname: frontend-design\ndescription: Interface fixture.\n---\nbody\n";
const LICENSE: &str = "licence fixture\n";

/// Answers from a fixed pair of bodies and records every URL asked for.
struct FakeFetcher {
    skill: Result<&'static str, &'static str>,
    urls: RefCell<Vec<String>>,
}

impl FakeFetcher {
    fn serving(skill: &'static str) -> Self {
        Self {
            skill: Ok(skill),
            urls: RefCell::default(),
        }
    }

    fn failing() -> Self {
        Self {
            skill: Err("connection reset"),
            urls: RefCell::default(),
        }
    }

    fn calls(&self) -> usize {
        self.urls.borrow().len()
    }
}

impl Fetcher for FakeFetcher {
    fn fetch(&self, url: &str) -> anyhow::Result<Vec<u8>> {
        self.urls.borrow_mut().push(url.to_string());
        match (url.ends_with("/SKILL.md"), self.skill) {
            (true, Ok(body)) => Ok(body.as_bytes().to_vec()),
            (false, Ok(_)) => Ok(LICENSE.as_bytes().to_vec()),
            (_, Err(message)) => anyhow::bail!("{message}"),
        }
    }
}

fn placed(claude_dir: &Path) -> std::path::PathBuf {
    claude_dir.join("skills").join(frontend_design::SKILL_NAME)
}

fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

#[test]
fn fetch_places_both_files_and_a_second_stage_reads_the_cache() {
    let temp = tempfile::tempdir().unwrap();
    let claude = temp.path().join("claude");
    let cache = temp.path().join("cache");
    let fetcher = FakeFetcher::serving(SKILL);

    let first = frontend_design::stage(&claude, &cache, Some(&fetcher));
    assert_eq!(first, Outcome::Fetched);
    assert_eq!(fetcher.calls(), 2);
    assert_eq!(
        fs::read_to_string(placed(&claude).join("SKILL.md")).unwrap(),
        SKILL
    );
    assert_eq!(
        fs::read_to_string(placed(&claude).join("LICENSE.txt")).unwrap(),
        LICENSE
    );

    let rev = frontend_design::pinned_rev().unwrap();
    for url in fetcher.urls.borrow().iter() {
        assert!(url.contains(rev), "{url} is not at the pinned commit");
        crate::update::validate_raw_github_url(url).unwrap();
    }

    let again = tempfile::tempdir().unwrap();
    let second = frontend_design::stage(again.path(), &cache, Some(&fetcher));
    assert_eq!(second, Outcome::FromCache);
    assert_eq!(fetcher.calls(), 2, "a cached commit is not fetched again");
    assert_eq!(
        fs::read_to_string(placed(again.path()).join("SKILL.md")).unwrap(),
        SKILL
    );
}

#[test]
fn without_a_fetcher_and_without_a_cache_nothing_is_placed() {
    let temp = tempfile::tempdir().unwrap();
    let claude = temp.path().join("claude");
    let outcome = frontend_design::stage(&claude, &temp.path().join("cache"), None);
    assert_eq!(outcome, Outcome::NotCached);
    assert!(!placed(&claude).exists());
}

#[test]
fn a_failed_fetch_places_nothing_and_caches_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let claude = temp.path().join("claude");
    let cache = temp.path().join("cache");
    let outcome = frontend_design::stage(&claude, &cache, Some(&FakeFetcher::failing()));
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    assert!(!placed(&claude).exists());
    assert_eq!(entries(&cache), 0);
}

#[test]
fn a_skill_without_usable_frontmatter_is_not_placed_or_cached() {
    for body in [
        "no frontmatter\n",
        "---\nname: frontend-design\n---\nbody\n",
        "---\ndescription: Interface fixture.\n---\nbody\n",
        "---\nname: something-else\ndescription: Interface fixture.\n---\nbody\n",
        "---\nname: frontend-design\ndescription: Interface fixture.\nbody\n",
    ] {
        let temp = tempfile::tempdir().unwrap();
        let claude = temp.path().join("claude");
        let cache = temp.path().join("cache");
        let outcome = frontend_design::stage(&claude, &cache, Some(&FakeFetcher::serving(body)));
        assert!(
            matches!(outcome, Outcome::Failed(_)),
            "{body:?} gave {outcome:?}"
        );
        assert!(!placed(&claude).exists(), "{body:?} was placed");
        assert_eq!(entries(&cache), 0, "{body:?} was cached");
    }
}

#[test]
fn the_upstream_url_uses_the_pinned_commit_on_the_raw_host_only() {
    let rev = frontend_design::pinned_rev().unwrap();
    let url = frontend_design::upstream_url(rev, "SKILL.md");
    assert!(url.starts_with("https://raw.githubusercontent.com/"));
    assert!(url.contains(&format!("/{rev}/")));
    crate::update::validate_raw_github_url(&url).unwrap();
    for other in [
        "http://raw.githubusercontent.com/a/b/c",
        "https://github.com/a/b/c",
        "https://raw.githubusercontent.com.example.org/a",
        "https://example.org/https://raw.githubusercontent.com/",
    ] {
        assert!(
            crate::update::validate_raw_github_url(other).is_err(),
            "{other}"
        );
    }
}

/// A full install with the cache already filled for the pinned commit places
/// the skill in the staged tree and lists it in the skills index.
#[test]
fn install_places_the_cached_skill_and_indexes_it() {
    let _guard = crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let temp = tempfile::tempdir().unwrap();
    let mut env = crate::test_support::EnvGuard::capture(&[
        "AMPLIHACK_AGENT_BINARY",
        "AMPLIHACK_SKIP_MMDC",
        "AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH",
        "AMPLIHACK_HOME",
        "HOME",
        "PATH",
    ]);
    env.assign("HOME", temp.path());
    env.clear("AMPLIHACK_HOME");
    env.assign("AMPLIHACK_AGENT_BINARY", "claude");
    env.assign("AMPLIHACK_SKIP_MMDC", "1");
    let bin_dir = temp.path().join("stub_bin");
    let hooks_stub = create_exe_stub(&bin_dir, "amplihack-hooks");
    create_exe_stub(&bin_dir, "recipe-runner-rs");
    env.assign("AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH", &hooks_stub);
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![bin_dir];
    dirs.extend(std::env::split_paths(&path));
    env.assign("PATH", std::env::join_paths(dirs).unwrap());
    create_source_repo(temp.path());

    let cached =
        frontend_design::cache_root(temp.path()).join(frontend_design::pinned_rev().unwrap());
    fs::create_dir_all(&cached).unwrap();
    fs::write(cached.join("SKILL.md"), SKILL).unwrap();
    fs::write(cached.join("LICENSE.txt"), LICENSE).unwrap();

    local_install(temp.path(), None).unwrap();

    let staged = temp.path().join(".amplihack/.claude");
    assert_eq!(
        fs::read_to_string(placed(&staged).join("SKILL.md")).unwrap(),
        SKILL
    );
    assert_eq!(
        fs::read_to_string(placed(&staged).join("LICENSE.txt")).unwrap(),
        LICENSE
    );
    let index = read_index(&index_path(&staged))
        .unwrap()
        .expect("index written");
    assert!(
        index
            .iter()
            .any(|entry| entry.name == frontend_design::SKILL_NAME),
        "the index has no frontend-design row"
    );
}
