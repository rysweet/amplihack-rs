//! The `run` loop: run the step, and on failure ask the recovery agent what
//! to do, record its choice, and act on it. It reacts to events only: no
//! waits, no timers and no attempt counter.

use anyhow::{Context, Result, ensure};
use std::path::{Path, PathBuf};

use super::exec::{self, Failed, Ran, Status};
use super::record::{
    self, Choice, Failure, Record, Source, validate_caller_step_id, validate_owner,
};
use super::{RUN_REQUESTER, SCHEMA_VERSION, STEP_RECOVERY_HANDOFF_EXIT, evidence, recover};

pub const UNAVAILABLE: &str = "runner does not expose failed sub-recipe status";

#[derive(clap::Args, Debug)]
pub struct RunArgs {
    #[arg(long)]
    pub step_id: String,
    #[arg(long)]
    pub dir: PathBuf,
    #[arg(long)]
    pub goal: String,
    /// Default handoff owner: `^[A-Za-z0-9._@/-]{1,128}$`.
    #[arg(long)]
    pub owner: Option<String>,
    /// `<name>=<command>`; the command is split on whitespace, no shell.
    #[arg(long = "alternative")]
    pub alternatives: Vec<String>,
    /// The step must not be skipped: `continue_recorded` is not offered.
    #[arg(long)]
    pub essential: bool,
    /// A recorded handoff exits 81, so the recipe stops at this step.
    #[arg(long)]
    pub stop_on_handoff: bool,
    /// `retry_after_repair` is not offered, for either reason: the step
    /// publishes what is in the worktree, so a repair would go out without
    /// review; or every input the step reads was recorded before the first
    /// attempt, so a retry cannot observe one (#2819).
    #[arg(long)]
    pub no_repair: bool,
    /// `retry_after_repair` stays on offer on a recurrence. For a step whose
    /// command reads live state on every run, so a failure that prints the
    /// same lines again can still end differently next time: CI that is
    /// still running, or a session that was cut off (#2966). The evidence
    /// still says it is a recurrence, and the agent judges with it.
    #[arg(long, conflicts_with_all = ["no_repair", "guard"])]
    pub retry_on_recurrence: bool,
    /// The step checks something: only `handoff` and declared alternatives
    /// are offered. Implies `--essential` and `--stop-on-handoff`.
    #[arg(long)]
    pub guard: bool,
    /// Skip the first run and go straight to recovery.
    #[arg(long)]
    pub already_failed: bool,
    /// Run `<dir>/step-failure-recovery.yaml` instead of the bundle's.
    #[arg(long)]
    pub recipe_dir: Option<PathBuf>,
    #[arg(last = true, required = true)]
    pub command: Vec<String>,
}

/// One thing the driver can run: the step itself or a declared alternative.
pub struct Attempt {
    pub step_id: String,
    pub command: Vec<String>,
    /// Declared alternatives; an alternative has none of its own.
    pub alternatives: Vec<(String, Vec<String>)>,
}

/// Checked settings shared by every pass of the loop.
pub struct Run {
    pub dir: PathBuf,
    pub goal: String,
    pub default_owner: String,
    pub essential: bool,
    pub guard: bool,
    pub stop_on_handoff: bool,
    pub no_repair: bool,
    pub retry_on_recurrence: bool,
    pub recipe_dir: Option<PathBuf>,
}

pub fn check_recovery_dir(dir: &Path) -> Result<()> {
    ensure!(
        dir.is_absolute(),
        "the recovery directory must be an absolute path: {}",
        dir.display()
    );
    super::secure_fs::check_dir(dir)
        .with_context(|| format!("unsafe recovery directory {}", dir.display()))
}

/// Checks the arguments and runs the loop. Returns the exit code.
pub fn run(args: RunArgs) -> Result<i32> {
    validate_caller_step_id(&args.step_id)?;
    check_recovery_dir(&args.dir)?;
    let default_owner = match args.owner.as_deref().map(str::trim) {
        Some(owner) if !owner.is_empty() => {
            validate_owner(owner)?;
            owner.to_string()
        }
        _ => RUN_REQUESTER.to_string(),
    };
    let alternatives = recover::parse_alternatives(&args.alternatives)?;
    let settings = Run {
        dir: args.dir,
        goal: args.goal,
        default_owner,
        essential: args.essential || args.guard,
        guard: args.guard,
        stop_on_handoff: args.stop_on_handoff || args.guard,
        no_repair: args.no_repair || args.guard,
        retry_on_recurrence: args.retry_on_recurrence,
        recipe_dir: args.recipe_dir,
    };
    let mut attempt = Attempt {
        step_id: args.step_id,
        command: args.command,
        alternatives,
    };
    let mut pending = args.already_failed.then(|| Failed {
        status: Status::Unavailable,
        output_tail: String::new(),
    });
    loop {
        let failed = match pending.take() {
            Some(failed) => failed,
            None => match exec::execute(&settings.dir, &attempt.step_id, &attempt.command)? {
                Ran::Success(spool) => {
                    exec::pass_through(spool)?;
                    return Ok(0);
                }
                Ran::Failed(failed) => failed,
            },
        };
        let failure = describe(&failed);
        match failed.status {
            Status::Exit(79) => {
                policy(
                    &settings,
                    &attempt,
                    failure,
                    "terminal policy refusal (exit 79)",
                    "review the policy refusal; the operation was refused on purpose",
                )?;
                return Ok(79);
            }
            // Issue #3931: the step paused the run. A pause is not a
            // failure, so no recovery agent starts; exit 86 goes up as it is.
            Status::Exit(code)
                if code == crate::commands::recipe::await_answer::PAUSED_EXIT && run_paused() =>
            {
                eprintln!(
                    "[step-recovery] {} paused the run (exit {code}); passing it on",
                    attempt.step_id
                );
                return Ok(code);
            }
            Status::Exit(code)
                if code == STEP_RECOVERY_HANDOFF_EXIT
                    && recover::earlier_handoff(&settings.dir)?.is_some() =>
            {
                eprintln!(
                    "[step-recovery] {} ended in a recorded handoff (exit {code}); passing it on",
                    attempt.step_id
                );
                return Ok(code);
            }
            Status::Signal(n) => {
                policy(
                    &settings,
                    &attempt,
                    failure,
                    &format!("terminated by signal {n}"),
                    "check why the step was stopped; rerun it if the run should continue",
                )?;
                return Ok(128 + n);
            }
            _ => {}
        }
        let (record, path) = recover::recover(&settings, &attempt, failure)?;
        match record.choice {
            Choice::RetryAfterRepair => {
                eprintln!(
                    "[step-recovery] {}: retrying after repair: {}",
                    attempt.step_id,
                    record.repair.as_deref().unwrap_or_default()
                );
            }
            Choice::AlternativeStep => {
                let name = record.alternative.clone().unwrap_or_default();
                let command = attempt
                    .alternatives
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, c)| c.clone())
                    .context("validated alternative is not declared")?;
                eprintln!(
                    "[step-recovery] {}: running alternative {name}",
                    attempt.step_id
                );
                attempt = Attempt {
                    step_id: format!("{}:alt:{name}", base_id(&attempt.step_id)),
                    command,
                    alternatives: Vec::new(),
                };
            }
            Choice::ContinueRecorded => {
                print_outcome(&record, &path);
                return Ok(0);
            }
            Choice::Handoff => {
                print_outcome(&record, &path);
                return Ok(if settings.stop_on_handoff {
                    STEP_RECOVERY_HANDOFF_EXIT
                } else {
                    0
                });
            }
        }
    }
}

fn base_id(step_id: &str) -> &str {
    step_id
        .split_once(":alt:")
        .map_or(step_id, |(base, _)| base)
}

/// The record's failure block: redacted excerpt, status and signature.
pub fn describe(failed: &Failed) -> Failure {
    let (excerpt, tail) = evidence::excerpt_and_tail(&failed.output_tail);
    let class = super::signature::class_of(&tail);
    let (exit_code, signal, unavailable_reason) = match failed.status {
        Status::Exit(code) => (Some(code), None, None),
        Status::Signal(n) => (None, Some(n), None),
        Status::Unavailable => (None, None, Some(UNAVAILABLE.to_string())),
    };
    Failure {
        exit_code,
        signal,
        unavailable_reason,
        signature: super::signature::signature(exit_code, class, &tail),
        output_excerpt: excerpt,
    }
}

fn policy(run: &Run, attempt: &Attempt, failure: Failure, reason: &str, needs: &str) -> Result<()> {
    let record = Record {
        schema_version: SCHEMA_VERSION,
        step_id: attempt.step_id.clone(),
        failure,
        choice: Choice::Handoff,
        reason: reason.to_string(),
        repair: None,
        alternative: None,
        owner: Some(run.default_owner.clone()),
        needs: Some(needs.to_string()),
        recurrence: false,
        source: Source::Policy,
        recorded_at: record::now_utc(),
    };
    let path = record::append(&run.dir, &record)?;
    eprintln!(
        "[step-recovery] {}: {reason}; recorded in {}",
        attempt.step_id,
        path.display()
    );
    Ok(())
}

/// Prints the `{"step_recovery":…}` outcome line. Never the excerpt.
///
/// A plain text line comes first: the runner parses an output that is one
/// JSON object into an object, and `'step_recovery' in <output>` then never
/// matches. With the text line the output stays a string, so later steps'
/// documented `condition:` works.
pub fn print_outcome(record: &Record, path: &Path) {
    println!(
        "step-recovery: {} recorded for {}",
        record.choice.as_str(),
        record.step_id
    );
    let mut inner = serde_json::json!({
        "choice": record.choice.as_str(),
        "step_id": record.step_id,
        "reason": record.reason,
        "source": record.source,
        "record": path.to_string_lossy(),
    });
    for (key, value) in [("owner", &record.owner), ("needs", &record.needs)] {
        if let Some(v) = value {
            inner[key] = serde_json::Value::String(v.clone());
        }
    }
    println!("{}", serde_json::json!({ "step_recovery": inner }));
    eprintln!(
        "[step-recovery] {}: {} ({:?}): {}; record {}",
        record.step_id,
        record.choice.as_str(),
        record.source,
        record.reason,
        path.display()
    );
}

/// Whether the current run folder (`AMPLIHACK_RUN_DIR`) holds a pause
/// record (issue #3931).
fn run_paused() -> bool {
    std::env::var_os("AMPLIHACK_RUN_DIR")
        .map(PathBuf::from)
        .is_some_and(|dir| {
            dir.is_absolute() && crate::commands::recipe::await_answer::resume::paused_in(&dir)
        })
}
