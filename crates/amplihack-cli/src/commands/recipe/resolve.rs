use super::*;
use crate::commands::install::bundle_compat::is_incompatible_smart_orchestrator;

pub(super) fn resolve_path_from(base_dir: &Path, path: impl AsRef<Path>) -> Result<PathBuf> {
    let path = path.as_ref();
    let display = path.display().to_string();
    if display.trim().is_empty() {
        anyhow::bail!("Path cannot be empty");
    }

    if path.is_absolute() {
        return Ok(path.to_path_buf());
    }

    Ok(base_dir.join(path))
}

pub(crate) fn push_unique_path(paths: &mut Vec<PathBuf>, candidate: PathBuf) {
    if !paths.iter().any(|existing| existing == &candidate) {
        paths.push(candidate);
    }
}

fn resolve_env_path(path: PathBuf) -> PathBuf {
    if path.is_absolute() {
        return path;
    }

    match std::env::current_dir() {
        Ok(cwd) => cwd.join(path),
        Err(_) => path,
    }
}

pub(super) fn amplihack_home_recipe_dir() -> Option<PathBuf> {
    let amplihack_home = amplihack_home_root()?;

    let candidate = amplihack_home.join("amplifier-bundle").join("recipes");
    if candidate.is_dir() {
        return Some(candidate);
    }

    tracing::warn!(
        amplihack_home = %amplihack_home.display(),
        searched = %candidate.display(),
        "AMPLIHACK_HOME root does not contain a usable amplifier-bundle/recipes directory; ignoring for recipe discovery"
    );
    None
}

pub(super) fn amplihack_home_root() -> Option<PathBuf> {
    let raw = std::env::var_os("AMPLIHACK_HOME")?;
    if raw.is_empty() {
        return None;
    }

    let amplihack_home = resolve_env_path(PathBuf::from(&raw));
    if !amplihack_home.is_dir() {
        tracing::warn!(
            amplihack_home = %amplihack_home.display(),
            "AMPLIHACK_HOME set but resolved path is not a directory; ignoring for recipe discovery"
        );
        return None;
    }

    Some(amplihack_home)
}

/// Roots that a *relative* recipe path may be resolved against, in priority order.
///
/// This is used when a user passes something like
/// `amplifier-bundle/recipes/quality-audit-cycle.yaml` from a directory that is
/// not the amplihack-rs repo. The resolver tries each root in order and returns
/// the first one where the joined path actually exists on disk.
///
/// Order:
///   1. cwd (preserves prior bare-name CWD-first semantics)
///   2. working_dir (the recipe runner's stated working directory)
///   3. repo root discovered by walking up from working_dir
///   4. AMPLIHACK_HOME (the installed bundle root)
///   5. ~/.amplihack
fn relative_recipe_path_search_roots(cwd: &Path, working_dir: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    push_unique_path(&mut roots, cwd.to_path_buf());
    push_unique_path(&mut roots, working_dir.to_path_buf());
    if let Some(repo_root) = repo_root_from(working_dir) {
        push_unique_path(&mut roots, repo_root);
    }
    if let Some(amplihack_home) = amplihack_home_root() {
        push_unique_path(&mut roots, amplihack_home);
    }
    if let Ok(home) = super::home_dir() {
        push_unique_path(&mut roots, home.join(".amplihack"));
    }
    roots
}

pub(crate) fn recipe_search_dirs(
    recipe_dir: Option<&str>,
    base_dir: impl AsRef<Path>,
) -> Result<Vec<PathBuf>> {
    let cwd = std::env::current_dir().context("failed to read current directory")?;
    let base_dir = resolve_path_from(&cwd, base_dir)?;

    if let Some(dir) = recipe_dir {
        return Ok(vec![resolve_path_from(&base_dir, dir)?]);
    }

    if let Some(root) = amplihack_utils::bundle_selection::selected_root()? {
        return Ok(vec![root.join("amplifier-bundle/recipes")]);
    }

    let mut dirs = Vec::new();
    if let Some(repo_root) = repo_root_from(&base_dir) {
        push_unique_path(
            &mut dirs,
            repo_root.join("amplifier-bundle").join("recipes"),
        );
    }

    if let Some(amplihack_home_dir) = amplihack_home_recipe_dir() {
        push_unique_path(&mut dirs, amplihack_home_dir);
    }

    push_unique_path(
        &mut dirs,
        super::home_dir()?
            .join(".amplihack")
            .join(".claude")
            .join("recipes"),
    );
    push_unique_path(&mut dirs, base_dir.join("amplifier-bundle").join("recipes"));
    push_unique_path(
        &mut dirs,
        base_dir
            .join("src")
            .join("amplihack")
            .join("amplifier-bundle")
            .join("recipes"),
    );
    push_unique_path(&mut dirs, base_dir.join(".claude").join("recipes"));

    Ok(dirs)
}

pub(crate) fn repo_root_from(base_dir: &Path) -> Option<PathBuf> {
    let mut current = base_dir.to_path_buf();
    loop {
        if current.join(".git").exists() {
            return Some(current);
        }
        if !current.pop() {
            return None;
        }
    }
}

pub(crate) fn find_recipe_path(name: &str, search_dirs: &[PathBuf]) -> Option<PathBuf> {
    for search_dir in search_dirs {
        for extension in RECIPE_FILE_EXTENSIONS {
            let candidate = search_dir.join(format!("{name}.{extension}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

fn find_compatible_recipe_path(name: &str, search_dirs: &[PathBuf]) -> Result<Option<PathBuf>> {
    if !is_smart_orchestrator_input(name) {
        return Ok(find_recipe_path(name, search_dirs));
    }

    let mut stale_candidates = Vec::new();
    for search_dir in search_dirs {
        for extension in RECIPE_FILE_EXTENSIONS {
            let candidate = search_dir.join(format!("{name}.{extension}"));
            if !candidate.is_file() {
                continue;
            }
            if is_incompatible_smart_orchestrator(&candidate)? {
                stale_candidates.push(candidate);
                continue;
            }
            warn_if_stale_smart_orchestrator_was_bypassed(&stale_candidates);
            return Ok(Some(candidate));
        }
    }

    fail_if_only_stale_smart_orchestrators(name, &stale_candidates)?;
    Ok(None)
}

fn is_smart_orchestrator_input(input: &str) -> bool {
    Path::new(input)
        .file_stem()
        .and_then(|value| value.to_str())
        == Some("smart-orchestrator")
}

fn warn_if_stale_smart_orchestrator_was_bypassed(stale_candidates: &[PathBuf]) {
    if stale_candidates.is_empty() {
        return;
    }

    tracing::warn!(
        stale_candidates = %stale_candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", "),
        "skipping stale smart-orchestrator recipe candidates because a compatible fallback exists"
    );
}

fn fail_if_only_stale_smart_orchestrators(input: &str, stale_candidates: &[PathBuf]) -> Result<()> {
    if stale_candidates.is_empty() {
        return Ok(());
    }

    anyhow::bail!(
        "Recipe {input} resolved only to stale or incompatible smart-orchestrator candidates: {}. \
         These recipes contain legacy markers such as orch_helper/importlib/parse-decomposition. \
         Run `amplihack install` to refresh installed assets, or `amplihack update` to install a current bundle.",
        stale_candidates
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

fn looks_like_recipe_path(input: &str) -> bool {
    let candidate = Path::new(input);
    candidate.components().count() > 1
        || candidate
            .extension()
            .and_then(|value| value.to_str())
            .is_some_and(|value| RECIPE_FILE_EXTENSIONS.contains(&value))
}

/// The file `recipe resume` must start a run from, or `None` when the run's
/// recorded recipe name finds the recipe again (issue #3951). A run started
/// by name resumes by name, so it follows an upgrade of the bundle. A run
/// started from a file resumes from that file, as the operator named it: an
/// absolute path is kept as given. A name that is not the recipe's own
/// `name:` would not be found again, so its file is kept too.
pub(super) fn resume_file(input: &str, resolved: &Path, recipe_name: &str) -> Option<PathBuf> {
    if !looks_like_recipe_path(input) && input == recipe_name {
        return None;
    }
    let given = Path::new(input);
    let file = if given.is_absolute() { given } else { resolved };
    Some(std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf()))
}

pub(crate) fn resolve_recipe_path(input: &str, working_dir: impl AsRef<Path>) -> Result<PathBuf> {
    let selected = amplihack_utils::bundle_selection::selected_root()?;
    resolve_recipe_path_with_bundle(input, working_dir.as_ref(), selected.as_deref())
}

/// Select the framework bundle independently of an explicit custom recipe.
/// Resolve the published link once, before reading the entry recipe.
pub(crate) fn select_bundle_root(working_dir: &Path) -> Result<Option<PathBuf>> {
    if let Some(root) = amplihack_utils::bundle_selection::selected_root()? {
        return Ok(Some(root));
    }
    let mut roots = Vec::new();
    for dir in recipe_search_dirs(None, working_dir)? {
        if let Some(bundle) = dir.parent()
            && bundle
                .file_name()
                .is_some_and(|name| name == "amplifier-bundle")
            && let Some(root) = bundle.parent()
        {
            push_unique_path(&mut roots, root.to_path_buf());
        }
    }
    // Then the runtime home the runner gives its steps. The runtime asset
    // roots are not candidates: they put the source checkout around the
    // executable ahead of that home, so a binary built in a checkout would
    // select the checkout for every project and skip the home's bundle.
    if let Some(home) = crate::env_builder::EnvBuilder::new()
        .with_amplihack_home_from(working_dir)
        .var("AMPLIHACK_HOME")
    {
        push_unique_path(&mut roots, PathBuf::from(home));
    }
    for root in roots {
        let bundle = root.join("amplifier-bundle");
        if bundle.join("recipes").is_dir() {
            // Validate an installed publication before canonicalization loses
            // its source. A link outside this installation's releases must
            // never become an apparently ordinary development bundle.
            let bundle = if std::fs::symlink_metadata(&bundle)?.file_type().is_symlink() {
                crate::commands::orch::autodrive::trusted::pin_bundle(&root)?
            } else {
                bundle.canonicalize().context("resolve starting bundle")?
            };
            return Ok(bundle.parent().map(Path::to_path_buf));
        }
    }
    Ok(None)
}

pub(super) fn resolve_recipe_path_with_bundle(
    input: &str,
    working_dir: &Path,
    selected: Option<&Path>,
) -> Result<PathBuf> {
    let cwd = std::env::current_dir().context("failed to read current directory")?;
    let working_dir = resolve_path_from(&cwd, working_dir)?;
    let candidate = Path::new(input);

    if candidate.is_absolute() {
        let pinned;
        let candidate = if let Some(root) = selected {
            // Match publication paths lexically: the published link may have
            // moved since selection. Canonicalize other aliases only when
            // they still resolve into the selected bundle. Custom entries
            // outside framework directories keep their own search directory.
            let bundle = root.join("amplifier-bundle");
            pinned = relative_recipe_path_search_roots(&cwd, &working_dir)
                .into_iter()
                .find_map(|source| {
                    let publication = source.join("amplifier-bundle");
                    if !publication.is_symlink() {
                        return None;
                    }
                    candidate
                        .strip_prefix(publication)
                        .ok()
                        .map(|relative| bundle.join(relative))
                })
                .or_else(|| {
                    candidate
                        .canonicalize()
                        .ok()
                        .filter(|path| path.starts_with(&bundle))
                });
            pinned.as_deref().unwrap_or(candidate)
        } else {
            candidate
        };
        if is_smart_orchestrator_input(input)
            && candidate.is_file()
            && is_incompatible_smart_orchestrator(candidate)?
        {
            fail_if_only_stale_smart_orchestrators(input, &[candidate.to_path_buf()])?;
        }
        return Ok(candidate.to_path_buf());
    }

    if let Some(root) = selected {
        // Framework entries take precedence in the selected release. Custom
        // entry names remain discoverable in user and project directories;
        // runner subrecipe search stays exclusive to the selected bundle.
        if candidate.starts_with("amplifier-bundle") {
            return Ok(root.join(candidate));
        }
        if !looks_like_recipe_path(input) {
            let selected_dirs = [root.join("amplifier-bundle/recipes")];
            if let Some(recipe) = find_compatible_recipe_path(input, &selected_dirs)? {
                return Ok(recipe);
            }
            let mut dirs = Vec::new();
            // Do not search AMPLIHACK_HOME or another installation: publication
            // may have changed since this run selected its framework bundle.
            push_unique_path(
                &mut dirs,
                super::home_dir()?.join(".amplihack/.claude/recipes"),
            );
            if let Some(project) = repo_root_from(&working_dir) {
                push_unique_path(&mut dirs, project.join("amplifier-bundle/recipes"));
            }
            for relative in [
                "amplifier-bundle/recipes",
                "src/amplihack/amplifier-bundle/recipes",
                ".claude/recipes",
            ] {
                push_unique_path(&mut dirs, working_dir.join(relative));
            }
            return find_compatible_recipe_path(input, &dirs)?
                .with_context(|| format!("Recipe not found by name: {input}"));
        }
    }

    if looks_like_recipe_path(input) {
        // For relative path-like inputs (e.g. `amplifier-bundle/recipes/foo.yaml`
        // or a bare `foo.yaml`), try each known root in order and return the
        // first that actually exists. This prevents the runner from claiming
        // a recipe is missing when it lives under AMPLIHACK_HOME or a parent
        // repo root rather than the current working directory.
        let roots = relative_recipe_path_search_roots(&cwd, &working_dir);
        let mut tried = Vec::with_capacity(roots.len());
        let mut stale_candidates = Vec::new();
        for root in &roots {
            let resolved = root.join(candidate);
            if resolved.is_file() {
                if is_smart_orchestrator_input(input)
                    && is_incompatible_smart_orchestrator(&resolved)?
                {
                    stale_candidates.push(resolved);
                    continue;
                }
                warn_if_stale_smart_orchestrator_was_bypassed(&stale_candidates);
                return Ok(resolved);
            }
            tried.push(resolved);
        }
        fail_if_only_stale_smart_orchestrators(input, &stale_candidates)?;

        // Preserve prior fallback behavior: if no root contains the file, return
        // the working_dir-relative path so downstream parsing emits the
        // existing "could not open recipe file" error. The caller then sees a
        // path it can reason about (the one it requested), not an arbitrary
        // search-root path. Tracing carries the full search list for debugging.
        tracing::debug!(
            input = input,
            tried = %tried.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "),
            "resolve_recipe_path: no candidate root contained a file matching input; returning working_dir-relative path"
        );
        return resolve_path_from(&working_dir, candidate);
    }

    let search_dirs = recipe_search_dirs(None, &working_dir)?;
    if let Some(resolved) = find_compatible_recipe_path(input, &search_dirs)? {
        return Ok(resolved);
    }

    anyhow::bail!(
        "Recipe not found by name: {input}. Searched: {}",
        search_dirs
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[cfg(test)]
mod bundle_tests {
    use super::*;

    #[test]
    fn discovery_skips_a_checkout_with_only_tools() {
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path().join("work");
        let installed = temp.path().join("installed");
        std::fs::create_dir_all(work.join(".git")).unwrap();
        std::fs::create_dir_all(work.join("amplifier-bundle/tools")).unwrap();
        std::fs::create_dir_all(installed.join("amplifier-bundle/recipes")).unwrap();
        let _env = crate::test_support::EnvGuard::set([
            ("AMPLIHACK_HOME", installed.to_str().unwrap()),
            ("AMPLIHACK_BUNDLE_ROOT", ""),
        ]);
        assert_eq!(
            select_bundle_root(&work).unwrap(),
            Some(installed.canonicalize().unwrap())
        );
    }

    #[test]
    fn selected_recipe_lookup_does_not_follow_a_republished_bundle() {
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let first = temp.path().join("first");
        let second = temp.path().join("second");
        let work = temp.path().join("work");
        std::fs::create_dir(&work).unwrap();
        for root in [&first, &second] {
            std::fs::create_dir_all(root.join("amplifier-bundle/recipes")).unwrap();
        }
        let recipe = "amplifier-bundle/recipes/entry.yaml";
        std::fs::write(first.join(recipe), "first").unwrap();
        std::fs::write(second.join(recipe), "second").unwrap();
        std::fs::write(second.join("amplifier-bundle/recipes/new.yaml"), "new").unwrap();
        let _env = crate::test_support::EnvGuard::set([
            ("AMPLIHACK_HOME", second.to_str().unwrap()),
            ("AMPLIHACK_BUNDLE_ROOT", first.to_str().unwrap()),
        ]);
        assert_eq!(select_bundle_root(&work).unwrap(), Some(first.clone()));
        assert_eq!(
            resolve_recipe_path("entry", &work).unwrap(),
            first.join(recipe)
        );
        assert_eq!(
            resolve_recipe_path(recipe, &work).unwrap(),
            first.join(recipe)
        );
        assert_eq!(
            recipe_search_dirs(None, &work).unwrap(),
            vec![first.join("amplifier-bundle/recipes")]
        );
        assert!(resolve_recipe_path("new", &work).is_err());
        std::fs::remove_file(first.join(recipe)).unwrap();
        assert!(resolve_recipe_path("entry", &work).is_err());
        assert!(!resolve_recipe_path(recipe, &work).unwrap().exists());
    }

    #[test]
    fn explicit_custom_entry_keeps_the_framework_selection() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("selected");
        std::fs::create_dir_all(root.join("amplifier-bundle/recipes")).unwrap();
        let custom = temp.path().join("custom.yaml");
        std::fs::write(&custom, "custom").unwrap();
        assert_eq!(
            resolve_recipe_path_with_bundle(custom.to_str().unwrap(), temp.path(), Some(&root))
                .unwrap(),
            custom
        );
        assert_eq!(
            resolve_recipe_path_with_bundle("custom.yaml", temp.path(), Some(&root)).unwrap(),
            custom
        );
        let project = temp.path().join("project");
        let custom = project.join("amplifier-bundle/recipes/custom.yaml");
        std::fs::create_dir_all(custom.parent().unwrap()).unwrap();
        std::fs::write(&custom, "custom").unwrap();
        assert_eq!(
            resolve_recipe_path_with_bundle(custom.to_str().unwrap(), &project, Some(&root))
                .unwrap(),
            custom
        );
    }

    #[cfg(unix)]
    #[test]
    fn startup_resolves_the_published_link_and_preserves_inheritance() {
        use std::os::unix::fs::symlink;
        let _lock = crate::test_support::env_lock()
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let work = base.join("work");
        let first = work.join("releases/first");
        let second = work.join("releases/second");
        std::fs::create_dir(&work).unwrap();
        for root in [&first, &second] {
            std::fs::create_dir_all(root.join("amplifier-bundle/recipes")).unwrap();
            std::fs::write(root.join(".complete"), "").unwrap();
        }
        let published = work.join("amplifier-bundle");
        symlink(first.join("amplifier-bundle"), &published).unwrap();
        let _env = crate::test_support::EnvGuard::set([
            ("AMPLIHACK_HOME", work.to_str().unwrap()),
            ("AMPLIHACK_BUNDLE_ROOT", ""),
        ]);
        assert_eq!(select_bundle_root(&work).unwrap(), Some(first.clone()));
        let _inherited = crate::test_support::EnvGuard::set([(
            "AMPLIHACK_BUNDLE_ROOT",
            first.to_str().unwrap(),
        )]);
        std::fs::remove_file(&published).unwrap();
        symlink(second.join("amplifier-bundle"), &published).unwrap();
        assert_eq!(select_bundle_root(&work).unwrap(), Some(first));
        let recipe = published.join("recipes/entry.yaml");
        assert_eq!(
            resolve_recipe_path(recipe.to_str().unwrap(), &work).unwrap(),
            work.join("releases/first/amplifier-bundle/recipes/entry.yaml")
        );
        drop(_inherited);
        assert_eq!(select_bundle_root(&work).unwrap(), Some(second));
    }
}
