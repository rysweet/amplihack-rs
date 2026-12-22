use super::*;
use crate::commands::governor::{self, AdmitRequest, Denied, GovernorArgs};

mod auth_limit;
mod binary;
/// Issues #964/#1903/#2814 — the named checkout's `core.bare`, before and after.
mod checkout_bare;
/// Issue #1570: `--context-file` and `--context-from-file`.
pub(crate) mod context_sources;
/// Issue #2582: recipe context reaches the runner in a 0600 file when it can.
mod context_transport;
mod correlation;
/// Issue #3427: a build that delivered nothing does not end as a success.
pub(crate) mod delivery;
pub(crate) mod execute;
/// Issue #1267 — transient vs terminal classification of a failed run.
mod failure_class;
/// Issue #1437 — evidence gathering and the marker tables `failure_class` reads.
pub(crate) mod failure_evidence;
mod failure_markers;
pub(crate) mod format;
pub(crate) mod gemini_runner_retries;
/// Issue #1618: the usage-limit patterns of every agent harness, in one place.
pub(crate) mod limit_patterns;
mod limit_reset;
/// Issue #3869: start warnings for time-limit settings that have no effect.
pub(crate) mod limit_warnings;
/// Issue #1976 — a nested run watches its parent `recipe run`.
pub(crate) mod orphan_record;
pub(crate) mod parent_watch;
mod recovery;
/// Issue #1976 — context keys that were removed, refused before any work.
pub(crate) mod removed_keys;
/// Issue #1267 — bounded mechanical retry for transient transport faults.
mod retry;
mod run_binary;
/// Issue #3869: the runner's stdout, read with no time limit.
#[cfg(unix)]
mod stdout_drain;
/// Issue #1619 — an instance overrides the model tier of one named step.
pub(crate) mod step_tiers;
/// Issue #1606: SIGHUP/SIGINT/SIGTERM stop the whole recipe tree.
pub(crate) mod stop_signal;
/// Issue #1437 — a failed step's terminating exit status, from the runner's envelope.
mod termination;

pub use context_sources::resolve_context_args;
/// Issue #1569: the auto-switch rerun supervisor uses the same classifier, so
/// it and the runner never disagree about what a usage limit is.
pub(crate) use failure_class::{FailureClass, classify_failure_text};
pub(crate) use limit_warnings::{warn_if_runner_limit_set, warn_if_step_timeout_set};
pub(crate) use removed_keys::reject_removed_context_keys;

#[cfg(test)]
use execute::execute_recipe_via_rust;
use format::format_recipe_run_result;

#[cfg(test)]
fn execute_recipe_via_rust_for_test(
    recipe_path: &Path,
    context: &BTreeMap<String, String>,
    dry_run: bool,
    verbose: bool,
    working_dir: &Path,
    search_dirs: &[PathBuf],
    step_timeout: Option<u64>,
) -> Result<RecipeRunResult> {
    let inherited_identity = [
        (
            "AMPLIHACK_TREE_ID",
            option_env!("AMPLIHACK_TREE_ID").map(std::ffi::OsStr::new),
        ),
        (
            "AMPLIHACK_SESSION_DEPTH",
            option_env!("AMPLIHACK_SESSION_DEPTH").map(std::ffi::OsStr::new),
        ),
    ];
    let is_outer_orchestration = inherited_identity
        .iter()
        .all(|(key, inherited)| std::env::var_os(key).as_deref() == *inherited);
    // #1984: the one list of outer-run variables, RUN_DIR and RUN_ID included.
    let _restore = is_outer_orchestration.then(crate::test_support::clear_outer_run_env);

    // A test that has not chosen otherwise must not run the end-of-run sweep:
    // it resolves the work root from the inherited `AMPLIHACK_WORK_ROOT` or
    // `$HOME/.amplihack/work`, so it walks (and may delete in) the
    // developer's real run folders, and on a full work root it outlasts the
    // timing bounds the recipe-run tests assert. Tests that exercise the
    // sweep set `AMPLIHACK_CLEANUP_ON_EXIT` themselves.
    let _no_sweep = std::env::var_os(crate::commands::cleanup::CLEANUP_ON_EXIT_ENV)
        .is_none()
        .then(|| {
            crate::test_support::EnvGuard::set([(
                crate::commands::cleanup::CLEANUP_ON_EXIT_ENV,
                "0",
            )])
        });

    execute_recipe_via_rust(
        recipe_path,
        context,
        context,
        dry_run,
        verbose,
        working_dir,
        search_dirs,
        step_timeout,
        crate::env_builder::resolve_agent_binary_in(working_dir),
    )
}

/// Build the ordered, deduplicated list of sub-recipe search dirs to forward
/// to recipe-runner-rs as `-R` flags (issue #494).
///
/// Order:
///   1. The recipe's own parent directory (so co-located sub-recipes win).
///   2. Canonical `recipe_search_dirs(None, working_dir)` output (anchored,
///      env, and home-based dirs; same list amplihack uses to resolve
///      top-level recipes).
///
/// Duplicates are removed using `push_unique_path` (path equality only — no
/// canonicalisation here; upstream is responsible for resolving symlinks).
fn build_search_dirs(recipe_path: &Path, working_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = recipe_path.parent()
        && !parent.as_os_str().is_empty()
    {
        push_unique_path(&mut dirs, parent.to_path_buf());
    }
    for dir in recipe_search_dirs(None, working_dir)? {
        push_unique_path(&mut dirs, dir);
    }
    Ok(dirs)
}

#[allow(clippy::too_many_arguments)]
pub fn run_recipe(
    recipe_path: &str,
    context_args: &[String],
    dry_run: bool,
    verbose: bool,
    format: &str,
    working_dir: Option<&str>,
    step_timeout: Option<u64>,
    governor: &GovernorArgs,
) -> Result<()> {
    run_recipe_with(
        recipe_path,
        context_args,
        dry_run,
        verbose,
        format,
        working_dir,
        step_timeout,
        &RootSandboxPreflight::live().governed(governor),
        &mut io::stderr(),
    )
}

/// CLI launch with explicit fresh execution; internal callers retain the default.
#[allow(clippy::too_many_arguments)]
pub fn run_recipe_fresh(
    recipe_path: &str,
    context_args: &[String],
    dry_run: bool,
    verbose: bool,
    format: &str,
    working_dir: Option<&str>,
    step_timeout: Option<u64>,
    governor: &GovernorArgs,
    fresh: bool,
) -> Result<()> {
    run_recipe_with_options(
        recipe_path,
        context_args,
        dry_run,
        verbose,
        format,
        working_dir,
        step_timeout,
        &RootSandboxPreflight::live().governed(governor),
        &mut io::stderr(),
        fresh,
    )
}

/// Where the issue #1482 pre-flight gets the agent binary and the
/// root-sandbox decision; injected so tests reach the call in
/// [`run_recipe_with`] whatever uid and configuration they run under.
pub(crate) struct RootSandboxPreflight {
    /// Resolves the run's agent binary, with its source and the launcher
    /// context evidence, from the working dir. Called once; the pre-flight,
    /// the stderr notice and every step use that one answer.
    pub(crate) agent_binary: fn(&Path) -> amplihack_utils::agent_binary::Resolution,
    pub(crate) decision: fn() -> amplihack_utils::root_sandbox::SkipPermissionsEnv,
    /// Issue #1811: the capacity governor's flags. `None` (every in-process
    /// caller but the CLI) runs without asking the governor.
    pub(crate) governor: Option<GovernorArgs>,
}

impl RootSandboxPreflight {
    fn live() -> Self {
        Self {
            agent_binary: crate::env_builder::resolve_agent_binary_in,
            decision: amplihack_utils::root_sandbox::detect,
            governor: None,
        }
    }

    fn governed(mut self, governor: &GovernorArgs) -> Self {
        self.governor = Some(governor.clone());
        self
    }
}

/// [`run_recipe`] with the root-sandbox pre-flight's inputs injected and its
/// output (the notice, or the refusal) written to `preflight_out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_recipe_with(
    recipe_path: &str,
    context_args: &[String],
    dry_run: bool,
    verbose: bool,
    format: &str,
    working_dir: Option<&str>,
    step_timeout: Option<u64>,
    preflight: &RootSandboxPreflight,
    preflight_out: &mut dyn Write,
) -> Result<()> {
    run_recipe_with_options(
        recipe_path,
        context_args,
        dry_run,
        verbose,
        format,
        working_dir,
        step_timeout,
        preflight,
        preflight_out,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn run_recipe_with_options(
    recipe_path: &str,
    context_args: &[String],
    dry_run: bool,
    verbose: bool,
    format: &str,
    working_dir: Option<&str>,
    step_timeout: Option<u64>,
    preflight: &RootSandboxPreflight,
    preflight_out: &mut dyn Write,
    fresh: bool,
) -> Result<()> {
    // Issue #1976: also checked in the CLI before --detach; this copy covers
    // the detached pane's child and every caller inside the crate.
    reject_removed_context_keys(context_args, &mut io::stderr())?;
    let format = OutputFormat::parse(format)?;
    let (context, errors) = parse_context_args(context_args);
    if !errors.is_empty() {
        for error in errors {
            writeln!(io::stderr(), "Error: {error}")?;
        }
        return Err(exit_error(1));
    }

    // An explicit -w wins. Otherwise repo_path names the execution checkout,
    // resolved against the invoking directory before the runner starts.
    let context_checkout = working_dir
        .is_none()
        .then(|| context.get("repo_path"))
        .flatten()
        .filter(|path| !path.is_empty());
    let working_dir = working_dir
        .or(context_checkout.map(String::as_str))
        .unwrap_or(".");
    let abs_working_dir = validate_path(working_dir, false)?;
    // Issue #1606: `recipe.verbose` turns --verbose on; it cannot turn it off.
    let verbose = verbose || crate::user_config::recipe_verbose(&abs_working_dir);
    // Issue #1606: --step-timeout, then an inherited AMPLIHACK_STEP_TIMEOUT
    // (passed through untouched, as before), then `recipe.step_timeout`.
    let step_timeout = step_timeout.or_else(|| {
        let inherited =
            std::env::var_os(limit_warnings::STEP_TIMEOUT_ENV).is_some_and(|v| !v.is_empty());
        if inherited {
            None
        } else {
            crate::user_config::recipe_step_timeout(&abs_working_dir)
        }
    });
    let bundle_root = super::resolve::select_bundle_root(&abs_working_dir)?;
    let validated_path = super::resolve::resolve_recipe_path_with_bundle(
        recipe_path,
        &abs_working_dir,
        bundle_root.as_deref(),
    )?;
    let recipe = parse_recipe_from_path(&validated_path)?;
    // Keep operator inputs separate from defaults for authorization. Auto-drive
    // expands context only after selecting its pinned trusted entrypoint.
    let (mut merged_context, inferred) =
        if crate::commands::orch::autodrive::trusted::applies(&recipe.name) {
            (context.clone(), Vec::new())
        } else {
            infer_missing_context(&recipe.context, &context)
        };
    if context_checkout.is_some() {
        // Preserve raw explicit inputs for authorization. Derived context uses
        // the same resolved path as cwd, so a relative path is not joined twice.
        merged_context.insert(
            "repo_path".into(),
            abs_working_dir.to_string_lossy().into_owned(),
        );
    }
    if verbose {
        writeln!(io::stderr(), "Executing recipe: {}", recipe.name)?;
        if dry_run {
            writeln!(io::stderr(), "DRY RUN MODE - No actual execution")?;
        }
        if !inferred.is_empty() {
            writeln!(
                io::stderr(),
                "[context] Inferred {} variable(s): {}",
                inferred.len(),
                inferred.join(", ")
            )?;
        }
    }
    // Recovery normalisation rewrites the derived context only. `context`, the
    // raw operator inputs, is passed on untouched as `explicit_inputs`: it is
    // the sole source of auto-drive authority and must never be normalised,
    // defaulted or recovered (#2329).
    recovery::normalize(&mut merged_context, &abs_working_dir);
    // Issue #1481: resolve the agent binary once, from the directory the steps
    // run in, and hand that one answer to both the #1482 pre-flight and the
    // runner. Resolving the pre-flight's copy from the process cwd let the two
    // disagree: it could wave through a run whose steps then launched claude
    // as root, or refuse a run that would never have launched claude.
    let agent_binary = (preflight.agent_binary)(&abs_working_dir);
    if !dry_run
        && let Err(error) = preflight_root_sandbox(
            &recipe,
            &agent_binary.binary,
            &(preflight.decision)(),
            preflight_out,
        )
    {
        writeln!(preflight_out, "Error: {error}")?;
        return Err(exit_error(1));
    }
    // Never refuses: the user may know better than the capacity file.
    crate::commands::profile::capacity_recipe_warning(preflight_out);
    // Issue #1811: the capacity governor may hold or refuse the run; the
    // slot is held until the runner returns. A dry run starts nothing.
    let governed = preflight.governor.as_ref().filter(|_| !dry_run);
    let request = AdmitRequest::recipe(governed, &recipe.name);
    let _slot = governor::admit(request).map_err(Denied::report)?;
    let search_dirs = match &bundle_root {
        Some(root) => {
            let mut dirs = Vec::new();
            if let Some(parent) = validated_path.parent() {
                push_unique_path(&mut dirs, parent.to_path_buf());
            }
            push_unique_path(&mut dirs, root.join("amplifier-bundle/recipes"));
            dirs
        }
        None => build_search_dirs(&validated_path, &abs_working_dir)?,
    };
    let resume_file = super::resolve::resume_file(recipe_path, &validated_path, &recipe.name);
    let result = match execute::execute_recipe_via_rust_fresh(
        &validated_path,
        resume_file.as_deref(),
        &merged_context,
        &context,
        dry_run,
        verbose,
        &abs_working_dir,
        &search_dirs,
        step_timeout,
        agent_binary,
        fresh,
        bundle_root.as_deref(),
    ) {
        Ok(result) => result,
        Err(error) => {
            // Issue #1326: preserve a distinguishing exit status when the failure
            // carries one (e.g. EXIT_ORCHESTRATION_UNAVAILABLE = 79 for a policy
            // refusal). Collapsing everything to 1 is what made a terminal refusal
            // indistinguishable from a transient fault, which is what agents then
            // retried around. Such errors have already reported themselves, so do
            // not print them a second time.
            if let Some(code) = crate::command_error::exit_code(&error) {
                return Err(exit_error(code));
            }
            // Issue #3286: a failed trusted-bundle check gets the runner's
            // marker, so a supervising loop reads it as not retryable rather
            // than `unknown`. The marker goes first and the error line last,
            // so the log's last line is the error itself.
            // Issue #3580: so does a pinned bundle that lacks a required
            // file, which a goal loop then reports under its own signal.
            if failure_class::is_untrusted_bundle(&error)
                || failure_class::is_missing_bundle_asset(&error)
            {
                failure_class::emit_failure_class_marker(
                    &failure_class::classify_error(&error),
                    1,
                    "terminal",
                );
            }
            writeln!(io::stderr(), "Error: {error:#}")?;
            // Issue #1606: a stopped run exits the way a killed process does.
            if let Some(stopped) = error.downcast_ref::<stop_signal::StoppedBySignal>() {
                return Err(exit_error(stopped.exit_code()));
            }
            return Err(exit_error(1));
        }
    };

    println!("{}", format_recipe_run_result(&result, format, false)?);

    if result.success {
        Ok(())
    } else if execute::was_paused(&result) {
        // Issue #3931: a pause, not a failure. `recipe resume` goes on. A
        // drive that failed and then paused keeps its run-level class (a
        // usage limit, say); a pause from `recipe await` carries none.
        failure_class::emit_final_failure_class_marker(&result);
        Err(exit_error(
            crate::commands::recipe::await_answer::PAUSED_EXIT,
        ))
    } else {
        failure_class::emit_final_failure_class_marker(&result);
        Err(exit_error(termination::failed_run_exit_code(&result)))
    }
}

/// Issue #1482: fail before the runner starts, rather than inside the first
/// agent step, when agent steps would launch `claude
/// --dangerously-skip-permissions` as root and Claude Code would refuse it.
///
/// Sub-recipe steps count as agent steps: what they run is not known here.
///
/// When amplihack sets `IS_SANDBOX=1` by itself, the notice is written to
/// `notices` (stderr) once, here. The nested `amplihack claude` processes
/// print it too, but the recipe runner keeps their stderr in temp files and
/// shows it only when a step fails, so this is the copy the user sees.
fn preflight_root_sandbox(
    recipe: &RecipeDoc,
    agent_binary: &str,
    decision: &amplihack_utils::root_sandbox::SkipPermissionsEnv,
    notices: &mut dyn Write,
) -> Result<()> {
    if agent_binary != "claude" {
        return Ok(());
    }
    let launches_agents = recipe.steps.iter().any(|step| {
        matches!(
            super::show_validate::infer_step_type(step),
            "agent" | "recipe"
        )
    });
    if !launches_agents {
        return Ok(());
    }
    decision.check().map_err(|error| {
        anyhow::anyhow!("recipe pre-flight failed for '{}': {error}", recipe.name)
    })?;
    if let Some(notice) = decision.notice() {
        writeln!(notices, "{notice}")?;
    }
    Ok(())
}

fn parse_context_args(context_args: &[String]) -> (BTreeMap<String, String>, Vec<String>) {
    let mut context = BTreeMap::new();
    let mut errors = Vec::new();

    for arg in context_args {
        if let Some((key, value)) = arg.split_once('=') {
            context.insert(key.to_string(), value.to_string());
        } else {
            errors.push(format!(
                "Invalid context format '{arg}'. Use key=value format (e.g., -c 'question=What is X?' -c 'var=value')"
            ));
        }
    }

    (context, errors)
}

fn infer_missing_context(
    recipe_defaults: &BTreeMap<String, Value>,
    user_context: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut merged = recipe_defaults
        .iter()
        .map(|(key, value)| (key.clone(), scalar_to_context_value(value)))
        .collect::<BTreeMap<_, _>>();

    for (key, value) in user_context {
        merged.insert(key.clone(), value.clone());
    }

    let mut inferred = Vec::new();
    let keys = merged.keys().cloned().collect::<Vec<_>>();
    for key in keys {
        if merged.get(&key).is_some_and(|value| !value.is_empty()) {
            continue;
        }

        let env_key = format!("AMPLIHACK_CONTEXT_{}", key.to_uppercase());
        if let Ok(value) = std::env::var(&env_key)
            && !value.is_empty()
        {
            merged.insert(key.clone(), value);
            inferred.push(format!("{key} (from ${env_key})"));
            continue;
        }

        if key == "task_description"
            && let Ok(value) = std::env::var("AMPLIHACK_TASK_DESCRIPTION")
            && !value.is_empty()
        {
            merged.insert(key.clone(), value);
            inferred.push(format!("{key} (from $AMPLIHACK_TASK_DESCRIPTION)"));
        } else if key == "repo_path" {
            let value = std::env::var("AMPLIHACK_REPO_PATH").unwrap_or_else(|_| ".".to_string());
            if value != "." {
                inferred.push(format!("{key} (from $AMPLIHACK_REPO_PATH)"));
            }
            merged.insert(key.clone(), value);
        }
    }

    (merged, inferred)
}

fn scalar_to_context_value(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(v) => {
            if *v {
                "true".to_string()
            } else {
                "false".to_string()
            }
        }
        Value::Number(v) => v.to_string(),
        Value::String(v) => v.clone(),
        other => serde_yaml::to_string(other)
            .unwrap_or_default()
            .trim()
            .to_string(),
    }
}

#[cfg(test)]
mod tests_agent_harness_summary;
#[cfg(test)]
mod tests_agy_limit;
#[cfg(test)]
mod tests_autodrive_final_status;
#[cfg(test)]
mod tests_autodrive_health_log;
#[cfg(test)]
mod tests_autodrive_success;
#[cfg(test)]
mod tests_bundle_helpers;
#[cfg(test)]
mod tests_context;
#[cfg(test)]
mod tests_execute;
#[cfg(test)]
mod tests_failure_class;
#[cfg(test)]
mod tests_failure_class_1437;
#[cfg(all(test, unix))]
mod tests_failure_class_3286;
#[cfg(test)]
mod tests_format;
#[cfg(test)]
mod tests_gemini_limit;
#[cfg(all(test, unix))]
mod tests_issue_3049_release_pin;
#[cfg(test)]
mod tests_limit_codex_2952;
#[cfg(test)]
mod tests_limit_kind;
#[cfg(test)]
mod tests_limit_patterns;
#[cfg(test)]
mod tests_limit_reset;
#[cfg(all(test, unix))]
mod tests_merge_guard_pin;
#[cfg(test)]
mod tests_model_tiers_summary;
#[cfg(test)]
mod tests_parent_watch;
#[cfg(test)]
mod tests_root_sandbox;
#[cfg(test)]
mod tests_runner_git_environment;
#[cfg(all(test, target_os = "linux"))]
mod tests_runner_limit;
#[cfg(test)]
mod tests_step_tiers;
#[cfg(test)]
mod tests_teardown;
#[cfg(test)]
mod tests_terminal_record;
#[cfg(test)]
mod tests_termination;
#[cfg(test)]
mod tests_termination_contract;

#[cfg(all(test, unix))]
mod test_runner;
