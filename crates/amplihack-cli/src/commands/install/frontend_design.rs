//! Anthropic's `frontend-design` skill as a pinned upstream dependency
//! (issue #3462).
//!
//! The skill is not copied into this repository. `claude-plugin/frontend-design.rev`
//! records one commit of `anthropics/claude-plugins-official`, and an explicit
//! `amplihack install` fetches `SKILL.md` and `LICENSE.txt` at that commit into a
//! cache keyed by the commit, outside the `.claude` tree that every install
//! replaces. Every install then copies the cached pair into the staged
//! `skills/frontend-design/`, before the skills index and the agent packages are
//! built, so each of them sees it.
//!
//! The skill is optional: it is not in the default skill list. A failed fetch
//! prints a warning and the install goes on without it. An implicit re-stage
//! never uses the network; it copies from the cache or prints one line.

use super::InstallMode;
use anyhow::{Context, Result, bail, ensure};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

/// The pinned upstream commit, refreshed by editing this file.
const PINNED_REV: &str = include_str!("../../../../../claude-plugin/frontend-design.rev");
const UPSTREAM_REPO: &str = "anthropics/claude-plugins-official";
const UPSTREAM_DIR: &str = "plugins/frontend-design/skills/frontend-design";
pub(super) const SKILL_NAME: &str = "frontend-design";
const SKILL_FILE: &str = "SKILL.md";
const LICENSE_FILE: &str = "LICENSE.txt";

/// Gets the bytes at a URL. The real one is one HTTPS GET; tests use a fake.
pub(super) trait Fetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>>;
}

/// One HTTPS GET per file on `raw.githubusercontent.com`, with no retry.
pub(super) struct HttpsFetcher;

impl Fetcher for HttpsFetcher {
    fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        crate::update::http_get_raw_github_once(url)
    }
}

/// What [`stage`] did, for the install's status line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Outcome {
    /// Fetched at the pinned commit, cached and placed.
    Fetched,
    /// Placed from the cache for the pinned commit, with no fetch.
    FromCache,
    /// No cache for the pinned commit, and this install may not fetch.
    NotCached,
    /// Not placed. The text says why.
    Failed(String),
}

/// The pinned commit, checked to be a full 40-character hex id.
pub(super) fn pinned_rev() -> Result<&'static str> {
    let rev = PINNED_REV.trim();
    ensure!(
        rev.len() == 40 && rev.bytes().all(|b| b.is_ascii_hexdigit()),
        "claude-plugin/frontend-design.rev does not hold a 40-character commit id"
    );
    Ok(rev)
}

/// The URL of one upstream file at a commit.
pub(super) fn upstream_url(rev: &str, file: &str) -> String {
    format!("https://raw.githubusercontent.com/{UPSTREAM_REPO}/{rev}/{UPSTREAM_DIR}/{file}")
}

/// `~/.amplihack/cache/frontend-design`, beside the staged `.claude` tree.
pub(super) fn cache_root(home: &Path) -> PathBuf {
    home.join(".amplihack").join("cache").join(SKILL_NAME)
}

/// Places the pinned skill in `<claude_dir>/skills/frontend-design/`.
///
/// `fetcher` is `None` where this install may not use the network. Nothing
/// here ends the install: every failure comes back as [`Outcome::Failed`].
pub(super) fn stage(
    claude_dir: &Path,
    cache_root: &Path,
    fetcher: Option<&dyn Fetcher>,
) -> Outcome {
    match stage_inner(claude_dir, cache_root, fetcher) {
        Ok(outcome) => outcome,
        Err(error) => Outcome::Failed(format!("{error:#}")),
    }
}

fn stage_inner(
    claude_dir: &Path,
    cache_root: &Path,
    fetcher: Option<&dyn Fetcher>,
) -> Result<Outcome> {
    let rev = pinned_rev()?;
    let cached = cache_root.join(rev);
    let outcome = if cached.join(SKILL_FILE).is_file() && cached.join(LICENSE_FILE).is_file() {
        Outcome::FromCache
    } else if let Some(fetcher) = fetcher {
        fetch_into_cache(fetcher, rev, cache_root)?;
        Outcome::Fetched
    } else {
        return Ok(Outcome::NotCached);
    };

    let skill = fs::read(cached.join(SKILL_FILE))?;
    let license = fs::read(cached.join(LICENSE_FILE))?;
    check_skill_frontmatter(&skill).with_context(|| {
        format!(
            "the cached {SKILL_FILE} in {} is not usable",
            cached.display()
        )
    })?;

    let target = claude_dir.join("skills").join(SKILL_NAME);
    if target.exists() {
        fs::remove_dir_all(&target)
            .with_context(|| format!("failed to replace {}", target.display()))?;
    }
    fs::create_dir_all(&target)
        .with_context(|| format!("failed to create {}", target.display()))?;
    fs::write(target.join(SKILL_FILE), &skill)?;
    fs::write(target.join(LICENSE_FILE), &license)?;
    Ok(outcome)
}

/// Fetches both files, checks the skill, and publishes the pair into the
/// cache with one rename, so the cache never holds one file without the other.
fn fetch_into_cache(fetcher: &dyn Fetcher, rev: &str, cache_root: &Path) -> Result<()> {
    let skill_url = upstream_url(rev, SKILL_FILE);
    let license_url = upstream_url(rev, LICENSE_FILE);
    let skill = fetcher.fetch(&skill_url)?;
    let license = fetcher.fetch(&license_url)?;
    check_skill_frontmatter(&skill).with_context(|| format!("{skill_url} is not usable"))?;
    ensure!(!license.is_empty(), "{license_url} is empty");

    fs::create_dir_all(cache_root)
        .with_context(|| format!("failed to create {}", cache_root.display()))?;
    let partial = tempfile::Builder::new()
        .prefix(".partial-")
        .tempdir_in(cache_root)
        .with_context(|| format!("failed to create a folder in {}", cache_root.display()))?;
    fs::File::create(partial.path().join(SKILL_FILE))?.write_all(&skill)?;
    fs::File::create(partial.path().join(LICENSE_FILE))?.write_all(&license)?;
    let destination = cache_root.join(rev);
    if destination.exists() {
        fs::remove_dir_all(&destination)
            .with_context(|| format!("failed to replace {}", destination.display()))?;
    }
    fs::rename(partial.keep(), &destination)
        .with_context(|| format!("failed to publish {}", destination.display()))?;
    Ok(())
}

/// The frontmatter every packaged skill needs: `name: frontend-design` and a
/// nonempty `description`. Codex packaging rejects a skill without them.
pub(super) fn check_skill_frontmatter(skill: &[u8]) -> Result<()> {
    let text = std::str::from_utf8(skill).context("the skill is not UTF-8")?;
    let mut lines = text.lines();
    ensure!(lines.next() == Some("---"), "the skill has no frontmatter");
    let mut yaml = Vec::new();
    let mut closed = false;
    for line in lines {
        if line.trim() == "---" {
            closed = true;
            break;
        }
        yaml.push(line);
    }
    ensure!(closed, "the skill frontmatter is not closed");
    let frontmatter: serde_yaml::Value =
        serde_yaml::from_str(&yaml.join("\n")).context("the skill frontmatter is not YAML")?;
    match frontmatter["name"].as_str() {
        Some(SKILL_NAME) => {}
        Some(other) => bail!("the skill is named {other:?}, not {SKILL_NAME:?}"),
        None => bail!("the skill frontmatter has no name"),
    }
    ensure!(
        frontmatter["description"]
            .as_str()
            .is_some_and(|d| !d.trim().is_empty()),
        "the skill frontmatter has no description"
    );
    Ok(())
}

/// Prints the status line for an [`Outcome`].
pub(super) fn report(outcome: &Outcome, mode: InstallMode) {
    match outcome {
        Outcome::Fetched => println!(
            "  ✅ frontend-design skill fetched from {UPSTREAM_REPO} at {}",
            PINNED_REV.trim()
        ),
        Outcome::FromCache => println!("  ✅ frontend-design skill placed from the cache"),
        Outcome::NotCached if mode == InstallMode::Implicit => eprintln!(
            "amplihack: the frontend-design skill is not installed yet; \
             `amplihack install` fetches it"
        ),
        Outcome::NotCached => {}
        Outcome::Failed(reason) => eprintln!(
            "amplihack: warning: the frontend-design skill was not installed ({}/{} at {}): {}. \
             Run `amplihack install` again when GitHub is reachable.",
            UPSTREAM_REPO,
            UPSTREAM_DIR,
            PINNED_REV.trim(),
            super::paths::sanitize_text(reason)
        ),
    }
}
