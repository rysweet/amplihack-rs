//! Subcommand enums for nested CLI commands.

use clap::{Args, Subcommand, ValueEnum};
use std::path::PathBuf;

use super::{graph_db_backend_value_parser, raw_db_format_value_parser};

pub const MIN_CLEANUP_APPLY_OLDER_THAN_SECS: u64 = 48 * 60 * 60;
pub const MIN_CLEANUP_APPLY_OLDER_THAN_HOURS: u64 = MIN_CLEANUP_APPLY_OLDER_THAN_SECS / (60 * 60);

#[derive(Subcommand, Debug)]
pub enum LiteLlmCommands {
    /// Verify all real clients through an external LiteLLM gateway
    #[command(name = "verify-live")]
    VerifyLive(VerifyLiveArgs),
}

#[derive(Args, Debug, Clone)]
pub struct VerifyLiveArgs {
    /// Real client to verify; repeat to select several (default: all)
    #[arg(long, value_enum, action = clap::ArgAction::Append)]
    pub client: Vec<LiveClient>,

    /// Git worktree containing the exact PR head
    #[arg(long, default_value = ".")]
    pub repo: PathBuf,

    /// Open pull request whose head is being verified
    #[arg(long, value_parser = clap::value_parser!(u64).range(1..))]
    pub pr: u64,

    /// Exact 40-character pull-request head SHA
    #[arg(long, value_parser = parse_git_sha1)]
    pub expected_head: String,

    /// Tracked repository file supplied to every client (repeat 2-24 times)
    #[arg(long = "context", required = true, action = clap::ArgAction::Append)]
    pub context_paths: Vec<PathBuf>,

    /// Owner-only evidence directory outside the worktree
    #[arg(long)]
    pub evidence_dir: Option<PathBuf>,

    /// Maximum seconds allowed for each client execution
    #[arg(long, default_value_t = 180, value_parser = clap::value_parser!(u64).range(10..=900))]
    pub timeout_seconds: u64,
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, ValueEnum)]
pub enum LiveClient {
    All,
    Claude,
    Copilot,
    Rustyclawd,
}

fn parse_git_sha1(value: &str) -> Result<String, String> {
    if value.len() == 40 && value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(value.to_ascii_lowercase())
    } else {
        Err("expected exactly 40 hexadecimal characters".to_string())
    }
}

#[derive(Subcommand, Debug)]
pub enum HygieneCommands {
    /// Conservative local cleanup for stale worktrees, detached Cargo targets, and session artifacts
    Cleanup(HygieneCleanupArgs),
    /// Block generated/runtime artifacts before broad staging, commit, or publication
    ArtifactGuard(HygieneArtifactGuardArgs),
}

#[derive(Args, Debug, Clone)]
#[command(
    after_help = "Modes: pre-commit and pre-publish scan staged, tracked, untracked, and ignored-present artifact paths. staged scans staged paths only. worktree scans tracked, untracked, and ignored-present paths. exit code 0 = clean, exit code 1 = prohibited artifacts found, exit code 2 = configuration, mode, allowlist, Git, or path error. The guard reports clear remediation and does not delete, move, unstage, or rewrite artifacts. Use a narrow repo-controlled allowlist only for intentional generated artifacts. Provenance: tracked artifacts already committed on the baseline and untouched by the change under review are reported as pre-existing and, in the pre-commit and pre-publish gates, do not block (--preexisting block restores the old behaviour; --mode all always fails closed on them)."
)]
pub struct HygieneArtifactGuardArgs {
    /// Repository worktree to scan.
    #[arg(long)]
    pub repo: Option<PathBuf>,

    /// Scan mode: pre-commit, pre-publish, all, staged or worktree. Validated
    /// by the guard, so an unknown value exits 2 with the value escaped.
    #[arg(long, default_value = "pre-commit")]
    pub mode: String,

    /// Optional repo-controlled allowlist file.
    #[arg(long)]
    pub allowlist: Option<PathBuf>,

    /// Revision the change under review is measured against when deciding
    /// whether a tracked artifact is pre-existing. Defaults to the first of
    /// origin/HEAD, origin/main, origin/master, main, master, @{upstream} that
    /// shares a merge base with HEAD. Env: AMPLIHACK_ARTIFACT_GUARD_BASELINE.
    #[arg(long)]
    pub baseline: Option<String>,

    /// What the pre-commit/pre-publish gates do about pre-existing artifacts
    /// (tracked on the baseline, untouched by this change): `report` (default,
    /// print in full and do not block) or `block`. Ignored by the auditing
    /// modes, which always fail closed. Env: AMPLIHACK_ARTIFACT_GUARD_PREEXISTING.
    #[arg(long, value_parser = ["report", "block"])]
    pub preexisting: Option<String>,
}

#[derive(Args, Debug, Clone)]
#[command(
    after_help = "Safety: dry-run by default. --apply requires at least one cleanup category (--worktrees, --cargo-targets, or --sessions) plus an --older-than guardrail of at least 48h. The scanner skips active worktree paths, current repository paths, running session locks, and recent session artifacts."
)]
pub struct HygieneCleanupArgs {
    /// Include stale Git worktree candidates.
    #[arg(long)]
    pub worktrees: bool,

    /// Include detached Cargo target directories outside the current repository.
    #[arg(long = "cargo-targets")]
    pub cargo_targets: bool,

    /// Include stale session artifacts. Alias: --session-artifacts.
    #[arg(long = "sessions", alias = "session-artifacts")]
    pub sessions: bool,

    /// Include all cleanup categories.
    #[arg(long)]
    pub all: bool,

    /// Delete approved candidates. Without --apply this command is a dry-run.
    #[arg(long)]
    pub apply: bool,

    /// Minimum candidate age guardrail. --apply requires at least 48h. Supports h, d, and w suffixes, such as 48h, 14d, or 8w.
    #[arg(long = "older-than", value_name = "guardrail")]
    pub older_than: Option<String>,

    /// Repository whose active worktree and target directory must be protected.
    #[arg(long)]
    pub repo: Option<PathBuf>,

    /// Output format.
    #[arg(long, default_value = "text", value_parser = ["text", "json"])]
    pub format: String,

    /// Include skipped paths in text output. JSON always includes all scanned items.
    #[arg(long = "include-skipped")]
    pub include_skipped: bool,
}

#[derive(Subcommand, Debug)]
pub enum PluginCommands {
    /// Install a plugin
    Install {
        /// Git URL or local directory path
        source: String,
        /// Overwrite existing plugin
        #[arg(long)]
        force: bool,
    },
    /// Uninstall a plugin
    Uninstall {
        /// Plugin name
        plugin_name: String,
    },
    /// Link installed plugin to Claude Code settings
    Link {
        /// Plugin name to link
        #[arg(default_value = "amplihack")]
        plugin_name: String,
    },
    /// Verify installed plugins
    Verify {
        /// Plugin name to verify
        #[arg(default_value = "amplihack")]
        plugin_name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum MemoryCommands {
    /// Show memory tree
    Tree {
        /// Filter by session ID
        #[arg(long = "session")]
        session: Option<String>,
        /// Filter by memory type
        #[arg(long = "type", value_parser = ["conversation", "decision", "pattern", "context", "learning", "artifact"])]
        memory_type: Option<String>,
        /// Maximum tree depth
        #[arg(long)]
        depth: Option<u32>,
        /// Memory backend to use
        #[arg(long, default_value = "graph-db", value_parser = graph_db_backend_value_parser())]
        backend: String,
    },
    /// Export memory to file
    Export {
        /// Name of the agent whose memory to export
        #[arg(long)]
        agent: String,
        /// Output file path (.json) or directory (raw-db)
        #[arg(short, long)]
        output: String,
        /// Export format
        #[arg(short = 'f', long = "format", default_value = "json", value_parser = raw_db_format_value_parser())]
        format: String,
        /// Custom storage path for the agent's graph DB
        #[arg(long = "storage-path")]
        storage_path: Option<String>,
    },
    /// Import memory from file
    Import {
        /// Name of the target agent to import into
        #[arg(long)]
        agent: String,
        /// Input file path (.json) or directory (raw-db)
        #[arg(short, long)]
        input: String,
        /// Import format
        #[arg(short = 'f', long = "format", default_value = "json", value_parser = raw_db_format_value_parser())]
        format: String,
        /// Merge into existing memory
        #[arg(long)]
        merge: bool,
        /// Custom storage path for the agent's graph DB
        #[arg(long = "storage-path")]
        storage_path: Option<String>,
    },
    /// Clean stale memory entries
    Clean {
        /// Session ID pattern to match
        #[arg(long, default_value = "test_*")]
        pattern: String,
        /// Memory backend to use
        #[arg(long, default_value = "graph-db", value_parser = graph_db_backend_value_parser())]
        backend: String,
        /// Actually delete sessions instead of dry-run
        #[arg(long = "no-dry-run")]
        no_dry_run: bool,
        /// Skip confirmation prompt
        #[arg(long)]
        confirm: bool,
    },
    /// Report the memory graph store's size in bytes and its record count
    Status,
    /// Rewrite the memory graph store into a smaller file, keeping a copy first
    Compact,
    /// Get a value from agent memory
    Get {
        /// Agent name
        #[arg(long)]
        agent: String,
        /// Session ID (auto-generated if omitted)
        #[arg(long)]
        session: Option<String>,
        /// Memory key
        key: String,
        /// SQLite db path
        #[arg(long = "db-path")]
        db_path: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Store a value in agent memory
    Store {
        /// Agent name
        #[arg(long)]
        agent: String,
        /// Session ID (auto-generated if omitted)
        #[arg(long)]
        session: Option<String>,
        /// Memory key
        key: String,
        /// Memory value (string)
        value: String,
        /// SQLite db path
        #[arg(long = "db-path")]
        db_path: Option<std::path::PathBuf>,
        /// Storage type
        #[arg(long = "type", default_value = "markdown",
              value_parser = ["markdown", "json", "yaml", "text"])]
        memory_type: String,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// List keys in the current session
    List {
        /// Agent name
        #[arg(long)]
        agent: String,
        /// Session ID (auto-generated if omitted)
        #[arg(long)]
        session: Option<String>,
        /// SQLite db path
        #[arg(long = "db-path")]
        db_path: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Delete a value from agent memory
    Delete {
        /// Agent name
        #[arg(long)]
        agent: String,
        /// Session ID (auto-generated if omitted)
        #[arg(long)]
        session: Option<String>,
        /// Memory key to delete
        key: String,
        /// SQLite db path
        #[arg(long = "db-path")]
        db_path: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ReflectCommands {
    /// Analyze recent assistant responses for patterns
    Analyze {
        /// Session ID
        #[arg(long)]
        session: String,
        /// Path to a JSON array of {role, content} message objects
        #[arg(long)]
        messages: std::path::PathBuf,
        /// Optional error content to feed the contextual analyzer
        #[arg(long)]
        error: Option<String>,
        /// Runtime directory for state/lock files
        #[arg(long = "runtime-dir")]
        runtime_dir: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Show current reflection state for a session
    State {
        /// Session ID
        #[arg(long)]
        session: String,
        /// Runtime directory for state files
        #[arg(long = "runtime-dir")]
        runtime_dir: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Clear reflection state for a session (resets to Idle)
    Clear {
        /// Session ID
        #[arg(long)]
        session: String,
        /// Runtime directory for state files
        #[arg(long = "runtime-dir")]
        runtime_dir: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum BuilderCommands {
    /// Build a Claude session transcript from a messages.json file
    Claude {
        /// Session ID
        #[arg(long)]
        session: String,
        /// Path to messages.json
        #[arg(long)]
        messages: std::path::PathBuf,
        /// Working directory used for relative output paths
        #[arg(long = "working-dir")]
        working_dir: Option<std::path::PathBuf>,
        /// Optional output file (markdown). Otherwise prints to stdout.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// Output format for `--out` is always markdown; this flag controls
        /// the metadata response printed to stdout.
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Build a Codex aggregate codex from a directory of session JSON files
    Codex {
        /// Directory containing session JSON files
        #[arg(long)]
        input_dir: std::path::PathBuf,
        /// Optional focus area; switches to focused-codex mode
        #[arg(long)]
        focus: Option<String>,
        /// Optional output file (markdown). Otherwise prints to stdout.
        #[arg(long)]
        out: Option<std::path::PathBuf>,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
    /// Run the export-on-compact integration over a JSON payload file
    ExportOnCompact {
        /// Path to a JSON file describing the compact event
        #[arg(long)]
        input: std::path::PathBuf,
        /// Root directory under which exports are stored
        #[arg(long = "root-dir")]
        root_dir: std::path::PathBuf,
        /// Output format
        #[arg(long, default_value = "text", value_parser = ["text", "json"])]
        format: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum RemoteCommands {
    /// Execute an amplihack command synchronously on a remote Azure VM.
    Exec {
        /// Amplihack command mode to run remotely.
        #[arg(value_parser = ["auto", "ultrathink", "analyze", "fix"])]
        command: String,
        /// Task prompt for the remote command.
        prompt: String,
        /// Maximum turns for auto mode.
        #[arg(long = "max-turns", default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=50))]
        max_turns: u32,
        /// Azure VM size.
        #[arg(long = "vm-size", default_value = "Standard_D2s_v3")]
        vm_size: String,
        /// Specific VM to reuse.
        #[arg(long = "vm-name")]
        vm_name: Option<String>,
        /// Do not clean up the VM after execution.
        #[arg(long = "keep-vm")]
        keep_vm: bool,
        /// Always provision a fresh VM.
        #[arg(long = "no-reuse")]
        no_reuse: bool,
        /// Maximum execution time in minutes.
        #[arg(long = "timeout", default_value_t = 120, value_parser = clap::value_parser!(u64).range(5..=480))]
        timeout: u64,
        /// Azure region.
        #[arg(long = "region")]
        region: Option<String>,
        /// Reuse an existing bastion tunnel on this local port.
        #[arg(long = "port")]
        port: Option<u16>,
        /// Extra arguments forwarded to azlin after `--`.
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        azlin_args: Vec<String>,
    },
    /// List detached remote sessions.
    List {
        /// Filter by session status.
        #[arg(long = "status", value_parser = ["pending", "running", "completed", "failed", "killed"])]
        status: Option<String>,
        /// Output in JSON format.
        #[arg(long = "json")]
        json: bool,
    },
    /// Start one or more detached remote sessions. Requires ANTHROPIC_API_KEY.
    Start {
        /// Prompts to start.
        #[arg(required = true)]
        prompts: Vec<String>,
        /// Claude command mode.
        #[arg(long = "command", default_value = "auto", value_parser = ["auto", "ultrathink", "analyze", "fix"])]
        command: String,
        /// Maximum turns.
        #[arg(long = "max-turns", default_value_t = 10, value_parser = clap::value_parser!(u32).range(1..=50))]
        max_turns: u32,
        /// VM size tier (s=1, m=2, l=4, xl=8 sessions).
        #[arg(long = "size", default_value = "l", value_parser = ["s", "m", "l", "xl"])]
        size: String,
        /// Azure region.
        #[arg(long = "region", default_value = "eastus")]
        region: String,
        /// Reuse an existing bastion tunnel on this local port.
        #[arg(long = "port")]
        port: Option<u16>,
    },
    /// Show output from a detached remote session.
    Output {
        /// Session ID.
        session_id: String,
        /// Lines to capture from tmux.
        #[arg(long = "lines", default_value_t = 100, value_parser = clap::value_parser!(u32).range(1..))]
        lines: u32,
        /// Repeatedly refresh output.
        #[arg(long = "follow")]
        follow: bool,
    },
    /// Terminate a running detached session.
    Kill {
        /// Session ID.
        session_id: String,
        /// Continue state cleanup even if tmux kill fails.
        #[arg(long = "force")]
        force: bool,
    },
    /// Show remote VM pool and session status.
    Status {
        /// Output in JSON format.
        #[arg(long = "json")]
        json: bool,
    },
}

/// `amplihack config` subcommands (issue #1606). See
/// docs/reference/user-config.md.
#[derive(Subcommand, Debug)]
pub enum ConfigCommands {
    /// Print a key's effective value (empty line when unset)
    Get {
        /// Key, as `<table>.<key>`
        key: String,
        /// Also print where the value came from
        #[arg(long)]
        show_origin: bool,
    },
    /// Validate and save a value in the user file (or, with --project, the
    /// project file)
    Set {
        /// Key, as `<table>.<key>`
        key: String,
        /// Value (a negative number is passed through and rejected by the
        /// schema, not taken for a flag)
        #[arg(allow_hyphen_values = true)]
        value: String,
        /// Write `.amplihack/config.toml` at the git root instead
        #[arg(long)]
        project: bool,
    },
    /// Remove a key from the user file (or, with --project, the project file)
    Unset {
        /// Key, as `<table>.<key>`
        key: String,
        /// Edit the project file instead
        #[arg(long)]
        project: bool,
    },
    /// Print every key with its effective value
    List {
        /// Also print where each value came from
        #[arg(long)]
        show_origin: bool,
    },
    /// Open the user (or project) file in $VISUAL or $EDITOR, then check it
    Edit {
        /// Edit the project file instead
        #[arg(long)]
        project: bool,
    },
    /// Print the paths of the config files
    Path,
}

#[derive(Subcommand, Debug)]
pub enum RecipeCommands {
    /// Run a recipe
    Run {
        /// Bypass historical recovery for this launch and its delegated recipes.
        #[arg(long)]
        fresh: bool,
        /// Recipe path
        recipe_path: String,
        /// Set context variable (key=value)
        #[arg(short = 'c', long = "context")]
        context: Vec<String>,
        /// Read context from a file holding one JSON object; non-string
        /// values become text. Overridden by --context-from-file and -c.
        #[arg(long = "context-file", value_name = "PATH")]
        context_file: Option<String>,
        /// Set KEY to the raw UTF-8 contents of PATH (repeatable).
        /// Overrides --context-file; overridden by -c.
        #[arg(long = "context-from-file", value_name = "KEY=PATH")]
        context_from_file: Vec<String>,
        /// Show what would be executed
        #[arg(long)]
        dry_run: bool,
        /// Show detailed output
        #[arg(short, long)]
        verbose: bool,
        /// Unsupported; progress is streamed to stderr by default.
        #[arg(long = "progress")]
        progress: bool,
        /// Output format
        #[arg(short, long, default_value = "table", value_parser = ["table", "json", "yaml"])]
        format: String,
        /// Working directory for execution
        #[arg(short = 'w', long = "working-dir")]
        working_dir: Option<String>,
        /// Has no effect, and a warning says so (issue #3869). Kept so that
        /// existing commands still parse; the value is passed to the recipe
        /// runner as AMPLIHACK_STEP_TIMEOUT, which only records it. No step
        /// has a time limit: the runner is started with
        /// `--timeout-action report`, so a step's own `timeout:` only prints
        /// one line when the step passes it.
        #[arg(long = "step-timeout")]
        step_timeout: Option<u64>,
        /// Run in a new tmux session with a private log, print the session
        /// name and log path, and return. The default comes from
        /// `recipe.detach` (`amplihack config`).
        #[arg(long, overrides_with = "no_detach")]
        detach: bool,
        /// Run in the foreground even when `recipe.detach = "tmux"`.
        #[arg(long, overrides_with = "detach")]
        no_detach: bool,
        #[command(flatten)]
        governor: crate::commands::governor::GovernorArgs,
    },
    /// Add an instruction that every later agent step of a recipe run
    /// receives after its own prompt
    ///
    /// Builds (smart-orchestrator, default-workflow and the like) and drives
    /// (auto-drive) are both recipe runs, and both take guidance this way.
    ///
    /// The run is found from what it recorded when it started, so this works
    /// from any shell, whatever AMPLIHACK_WORK_ROOT is set to.
    Guide {
        /// The run to guide, in any of these forms: a detached session name;
        /// a run ID, either the run folder name or the correlation id that
        /// `recipe stop` takes; a GitHub issue, as <number>, #<number> or an
        /// issue URL; or the pull request URL of an auto-drive
        /// (https://github.com/<owner>/<repo>/pull/<n>).
        ///
        /// Quote #<number>, which most shells read as a comment: '#2783'. A
        /// bare number is tried as a run ID before an issue number.
        target: String,
        /// `-` reads the instruction from stdin, as does giving nothing.
        /// Any other value here is refused: instruction text is never
        /// accepted on the command line (PR #2567, issue #2582). Leading
        /// hyphens are allowed so `--text` gets that refusal, not clap's
        /// error; `guide.rs` reads `--from-step` and `--file` after `-`.
        #[arg(hide = true, num_args = 0.., allow_hyphen_values = true, value_parser = clap::value_parser!(std::ffi::OsString))]
        text: Vec<std::ffi::OsString>,
        /// Read the instruction from this file instead of stdin
        #[arg(long = "file", value_name = "PATH")]
        file: Option<std::path::PathBuf>,
        /// Allow the command inside a recipe run (`AMPLIHACK_RECIPE_RUN_ID`
        /// set). The entry is then shown to later steps as coming from an
        /// agent step in this run, not from the operator.
        #[arg(long = "from-step")]
        from_step: bool,
    },
    /// Read the guidance a run has received, or wait for more
    ///
    /// Reads the folders AMPLIHACK_RUN_GUIDANCE_DIRS lists, then the folder
    /// of the pull request named. Allowed inside recipe runs. JSON output
    /// never holds guidance text.
    Guidance {
        #[command(subcommand)]
        command: GuidanceCommands,
    },
    /// Stop a recipe run and its whole process tree: a tmux session started
    /// by `recipe run --detach`, or a run id from its log pointer
    Stop {
        /// tmux session name or run id
        target: String,
    },
    /// List the runs on this host that wait for their owner, and the runs
    /// that ended with open decisions. Read-only.
    ///
    /// One line per run: kind, age, owner, question and run id, separated by
    /// tabs. A waiting run is listed while it is live and its turn tool waits
    /// for guidance; a run with open decisions until guidance answers it or
    /// its pull request is merged or closed; a paused run (`recipe await`)
    /// while its pause record exists, with or without a process.
    Waiting {
        /// Print a JSON array instead of lines
        #[arg(long)]
        json: bool,
    },
    /// Pause this recipe run until an event happens, leaving no process
    ///
    /// Checks the event once. Already happened: prints
    /// {"event":"occurred","result":...} and exits 0. Otherwise writes
    /// <run folder>/await.json, prints {"event":"paused",...} and exits 86.
    /// `recipe resume` starts the run again. See
    /// docs/reference/await-answer.md.
    Await(AwaitArgs),
    /// Start a paused run again once its event has happened
    ///
    /// Checks the event of the run's pause record once. Not yet: exits 86
    /// and starts nothing. Happened: starts the recorded recipe again in the
    /// same run folder, under the same run id, with the saved context and
    /// await_result. Refused while an attempt of the run is alive. See
    /// docs/reference/await-answer.md.
    Resume {
        /// A run id, or the absolute path of a run's await.json
        target: String,
        /// Print the event check as one JSON object
        #[arg(long)]
        json: bool,
    },
    /// Close a run once its pull request is merged or closed, or as a hand-off
    ///
    /// merged and closed remove the worktrees and branches the run owns (the
    /// remote head branch only when --pr is verified in that state with that
    /// head). Every outcome records the close in cleanup-record.json,
    /// removes the pause record and closes run.json. Refused while another
    /// attempt of the run is alive. See docs/reference/await-answer.md.
    #[command(name = "close-run")]
    CloseRun {
        /// The run id
        run_id: String,
        /// merged, closed or handoff
        #[arg(long = "outcome", value_name = "OUTCOME")]
        outcome: String,
        /// The run's pull request: a URL, or a number with --repo
        #[arg(long = "pr", value_name = "PR")]
        pr: Option<String>,
        /// owner/repo of a numeric --pr
        #[arg(long = "repo", value_name = "OWNER/REPO")]
        repo: Option<String>,
        /// Print the record entry as one JSON object
        #[arg(long)]
        json: bool,
    },
    /// Internal: the process `recipe run --detach` starts in its tmux pane.
    #[command(name = "detached-child", hide = true)]
    DetachedChild {
        /// The run's log, opened first so a start-up error has somewhere to go
        #[arg(long)]
        log: std::path::PathBuf,
        /// The private run spec written by `recipe run --detach`
        spec: std::path::PathBuf,
    },
    /// List available recipes
    List {
        /// Directory to search for recipes
        recipe_dir: Option<String>,
        /// Output format
        #[arg(short, long, default_value = "table", value_parser = ["table", "json", "yaml"])]
        format: String,
        /// Filter by tags
        #[arg(short, long)]
        tags: Vec<String>,
        /// Show full details
        #[arg(short, long)]
        verbose: bool,
    },
    /// Validate a recipe file
    Validate {
        /// Recipe file path
        file: String,
        /// Show details
        #[arg(short, long)]
        verbose: bool,
        /// Output format
        #[arg(short, long, default_value = "table", value_parser = ["table", "json", "yaml"])]
        format: String,
    },
    /// Show recipe details
    Show {
        /// Recipe name
        name: String,
        /// Output format
        #[arg(short, long, default_value = "table", value_parser = ["table", "json", "yaml"])]
        format: String,
        /// Hide step details
        #[arg(long)]
        no_steps: bool,
        /// Hide context variables
        #[arg(long)]
        no_context: bool,
    },
}

/// `amplihack recipe await` (issue #3931).
#[derive(clap::Args, Debug, Clone, Default)]
pub struct AwaitArgs {
    /// question, answer, pr-merge, check, or the name of a configured
    /// source ([await.sources.<name>] in the user config)
    #[arg(long = "kind", value_name = "KIND")]
    pub kind: String,
    /// The event's parameters, one JSON object
    #[arg(long = "params", value_name = "JSON")]
    pub params: Option<String>,
    /// The run folder, whose name is the run id; default AMPLIHACK_RUN_DIR
    #[arg(long = "run-dir", value_name = "PATH")]
    pub run_dir: Option<String>,
    /// The recipe `recipe resume` starts again
    #[arg(long = "recipe", value_name = "RECIPE")]
    pub recipe: Option<String>,
    /// The step that resumes the work
    #[arg(long = "step", value_name = "STEP")]
    pub step: Option<String>,
    /// The pull request URL the pause is about
    #[arg(long = "target", value_name = "URL")]
    pub target: Option<String>,
    /// Who answers
    #[arg(long = "owner", value_name = "OWNER")]
    pub owner: Option<String>,
    /// The question asked
    #[arg(long = "question", value_name = "TEXT")]
    pub question: Option<String>,
    /// A file holding the recipe context to save, one JSON object; keys
    /// that name a secret are left out
    #[arg(long = "context-file", value_name = "PATH")]
    pub context_file: Option<PathBuf>,
    /// The working directory `recipe resume` starts the recipe in
    #[arg(long = "working-dir", value_name = "PATH")]
    pub working_dir: Option<String>,
    /// The drive's state folder
    #[arg(long = "autodrive-state-dir", value_name = "PATH")]
    pub autodrive_state_dir: Option<String>,
    /// The guidance entry a question's answer must be newer than; default
    /// the newest entry now
    #[arg(long = "guidance-mark", value_name = "ENTRY")]
    pub guidance_mark: Option<String>,
    /// Write the pause record and exit 86 even when the event has already
    /// happened, so `recipe resume` starts the run again at once
    #[arg(long = "pause-if-answered")]
    pub pause_if_answered: bool,
    /// The `await_result` a resumed run was given. When this step's own pause
    /// (kind and step, or kind and params without a step) has its answer, the
    /// step succeeds with it and asks nothing
    #[arg(long = "answered", value_name = "JSON")]
    pub answered: Option<String>,
}

/// The pull request whose guidance folder `recipe guidance` reads after the
/// folders `AMPLIHACK_RUN_GUIDANCE_DIRS` lists (issue #3129). Give a URL or
/// `--pr` with `--pr-repo`, or neither.
#[derive(clap::Args, Debug, Clone)]
pub struct PrFolderArgs {
    /// A pull request URL: https://github.com/<owner>/<repo>/pull/<n>
    #[arg(value_name = "TARGET")]
    pub target: Option<String>,
    /// The pull request number; needs --pr-repo
    #[arg(long = "pr", value_name = "N")]
    pub pr: Option<String>,
    /// The repository of --pr, as <owner>/<repo>
    #[arg(long = "pr-repo", value_name = "OWNER/REPO")]
    pub pr_repo: Option<String>,
}

/// `amplihack recipe guidance` subcommands (issue #3129). See
/// docs/reference/recipe-cli-reference.md#amplihack-recipe-guidance.
#[derive(Subcommand, Debug)]
pub enum GuidanceCommands {
    /// Print every entry, oldest first, marking those after --since as NEW
    Show {
        #[command(flatten)]
        folder: PrFolderArgs,
        /// An entry file name; entries whose names sort after it are NEW.
        /// Empty or absent: every entry is NEW.
        #[arg(long = "since", value_name = "ENTRY")]
        since: Option<String>,
        /// Leave out entries an agent step added with `recipe guide
        /// --from-step`, from both the plain and the JSON output
        #[arg(long = "operator-only")]
        operator_only: bool,
        /// Print one JSON line (schema 1) of metadata, never guidance text
        #[arg(long = "json")]
        json: bool,
    },
    /// Wait until an entry after --since arrives, or COMMAND finishes
    ///
    /// Prints one JSON line: {"event":"guidance","entry":"<name>"},
    /// {"event":"command","exit":N} or {"event":"unarmed"} (exit 3).
    Wait {
        #[command(flatten)]
        folder: PrFolderArgs,
        /// An entry file name, or empty: an entry whose name sorts after it
        /// ends the wait
        #[arg(long = "since", value_name = "ENTRY", required = true)]
        since: String,
        /// A command to run while waiting, after `--`. Its stdout goes to
        /// stderr; guidance arriving first stops it with SIGTERM.
        #[arg(last = true, value_name = "COMMAND", value_parser = clap::value_parser!(std::ffi::OsString))]
        command: Vec<std::ffi::OsString>,
    },
    /// Internal: run by an agent step's hooks. Prints the guidance this step
    /// (AMPLIHACK_GUIDANCE_STEP_ID) has not been given yet, and records it.
    #[command(hide = true)]
    Deliver,
    /// Wait until an agent step of any recipe run in this work root, on
    /// HARNESS, makes a tool call, which shows its model service answers
    ///
    /// The goal loop runs it under `recipe guidance wait --`, so guidance
    /// or a stop signal also ends it. There is no timeout.
    #[command(hide = true)]
    HarnessWait {
        /// claude, codex, copilot, gemini or agy
        #[arg(long = "harness", value_name = "HARNESS", value_parser = clap::builder::PossibleValuesParser::new(crate::run_guidance::harness_event::HARNESSES))]
        harness: String,
    },
    /// Wait until the login of HARNESS changes, or until the limit's reset:
    /// --reset-at, else the one its account reading states (Codex only)
    ///
    /// The goal loop runs it under `recipe guidance wait --` for a run whose
    /// turns failed twice on a usage limit, so guidance or a stop signal
    /// also ends it. It reads the login file only after a write to it.
    #[command(hide = true)]
    LimitWait {
        /// claude, codex, copilot, gemini or agy
        #[arg(long = "harness", value_name = "HARNESS", value_parser = clap::builder::PossibleValuesParser::new(crate::run_guidance::harness_event::HARNESSES))]
        harness: String,
        /// The reset the limit stop itself stated, in Unix seconds. One
        /// already past ends the wait at once
        #[arg(long = "reset-at", value_name = "SECONDS", value_parser = clap::value_parser!(i64).range(0..))]
        reset_at: Option<i64>,
    },
}

#[derive(Subcommand, Debug)]
pub enum QueryCodeCommands {
    /// Show code graph statistics
    Stats,
    /// Show related code context for a memory
    Context {
        /// Memory identifier
        memory_id: String,
    },
    /// List indexed files
    Files {
        /// Optional path substring filter
        #[arg(long)]
        pattern: Option<String>,
    },
    /// List indexed functions
    Functions {
        /// Optional file substring filter
        #[arg(long)]
        file: Option<String>,
    },
    /// List indexed classes
    Classes {
        /// Optional file substring filter
        #[arg(long)]
        file: Option<String>,
    },
    /// Search files, functions, and classes by name
    Search {
        /// Search term
        name: String,
    },
    /// Find functions calling a given function
    Callers {
        /// Function name substring
        name: String,
    },
    /// Find functions called by a given function
    Callees {
        /// Function name substring
        name: String,
    },
}

#[derive(Subcommand, Debug)]
pub enum ModeCommands {
    /// Detect current mode
    Detect,
    /// Switch to plugin mode
    ToPlugin,
    /// Switch to local mode
    ToLocal,
}

#[derive(Subcommand, Debug)]
pub enum MultitaskCommands {
    /// Run parallel workstreams from a JSON config file
    Run {
        /// Path to workstreams JSON config file
        config: String,
        /// Execution mode
        #[arg(long, default_value = "recipe", value_parser = ["recipe", "classic"])]
        mode: String,
        /// Recipe name for recipe mode
        #[arg(long, default_value = "default-workflow")]
        recipe: String,
        /// Override workstream runtime budget in seconds
        #[arg(long = "max-runtime")]
        max_runtime: Option<u64>,
        /// Timeout policy for active workstreams
        #[arg(long = "timeout-policy", value_parser = ["interrupt-preserve", "continue-preserve"])]
        timeout_policy: Option<String>,
        /// Show what would be executed without launching
        #[arg(long)]
        dry_run: bool,
    },
    /// Clean up workstreams with merged PRs
    Cleanup {
        /// Path to workstreams JSON config file
        config: String,
        /// Show what would be deleted without deleting
        #[arg(long)]
        dry_run: bool,
    },
    /// Show status of existing workstreams
    Status {
        /// Base directory for workstream artifacts
        #[arg(long = "base-dir")]
        base_dir: Option<String>,
    },
}

/// `amplihack signal <...>` — first-class Signal onboarding + fleet distribution
/// (issue #921). The subcommand is ALWAYS registered; its implementation is
/// gated behind the `signal` cargo feature (a feature-less build exits with a
/// clean "rebuild with --features signal" error, never a silent no-op).
#[derive(Subcommand, Debug)]
pub enum SignalCommands {
    /// Onboard THIS host: detect/install signal-cli, link a Signal device,
    /// start a local JSON-RPC daemon, and write ~/.amplihack/signal-config.toml.
    Setup(SignalSetupArgs),
    /// Roll onboarding out across an Azure Linux (azlin) fleet: every VM ends up
    /// with its OWN local signal-cli daemon + config. Resumable and per-VM
    /// isolated (one VM failing never aborts the rest).
    Distribute(SignalDistributeArgs),
    /// Drive an agent session from a fresh, operator-only Signal group for a
    /// topic. All agent output is posted to the group; every operator message
    /// becomes the next `copilot --session-id` turn with full session context.
    /// Least-privilege by default (read-only tools), fail-closed membership
    /// verification, loopback-only daemon.
    Chat(SignalChatArgs),
}

#[derive(Args, Debug, Clone)]
pub struct SignalSetupArgs {
    /// Loopback `host:port` for the local signal-cli JSON-RPC daemon. Must be
    /// loopback (127.0.0.0/8, ::1, localhost); a routable/wildcard bind is
    /// refused. Overridable via AMPLIHACK_SIGNAL_ENDPOINT. When omitted the
    /// default 127.0.0.1:7583 is used (see `--port` for a shorthand).
    #[arg(long)]
    pub endpoint: Option<String>,

    /// Loopback port shorthand: binds `127.0.0.1:<port>`. Takes precedence over
    /// `--endpoint` and the AMPLIHACK_SIGNAL_* environment variables.
    #[arg(long)]
    pub port: Option<u16>,

    /// Device name registered with Signal for this host (default: amplihack-<hostname>).
    #[arg(long = "device-name")]
    pub device_name: Option<String>,

    /// Re-write the config even if one is present. NEVER re-links an already
    /// linked device (an unsafe ratchet reset).
    #[arg(long)]
    pub force: bool,

    /// After onboarding this host, also distribute to every VM in the resource
    /// group (equivalent to running `signal distribute` afterwards).
    #[arg(long = "all-vms")]
    pub all_vms: bool,

    /// Resource group to use with `--all-vms`.
    #[arg(long = "resource-group")]
    pub resource_group: Option<String>,
}

#[derive(Args, Debug, Clone)]
pub struct SignalDistributeArgs {
    /// Azure resource group whose VMs are enumerated via `az vm list` (unless
    /// `--vms` is given).
    #[arg(long = "resource-group")]
    pub resource_group: String,

    /// Explicit comma-separated VM list, bypassing `az vm list` discovery.
    #[arg(long)]
    pub vms: Option<String>,

    /// Loopback `host:port` each VM's local daemon will bind. Defaults to
    /// 127.0.0.1:7583 (see `--port` for a shorthand).
    #[arg(long)]
    pub endpoint: Option<String>,

    /// Loopback port shorthand: each VM binds `127.0.0.1:<port>`. Takes
    /// precedence over `--endpoint` and the AMPLIHACK_SIGNAL_* env vars.
    #[arg(long)]
    pub port: Option<u16>,

    /// Bounded concurrency for the rollout. Defaults to sequential (1) so each
    /// per-VM QR/link step can be presented one at a time.
    #[arg(long)]
    pub concurrency: Option<usize>,

    /// Retry VMs already recorded as terminal-success (otherwise skipped).
    #[arg(long)]
    pub force: bool,
}

/// `amplihack signal chat <topic>` — drive an agent session from a Signal
/// group. See `docs/SIGNAL_CHAT.md` for the full security and failure
/// contract. Least-privilege by default: with no `--allow-tool` the driven
/// agent gets only read-only investigation tools.
#[derive(Args, Debug, Clone)]
pub struct SignalChatArgs {
    /// Free-text topic for the session. Used as the first turn's prompt and to
    /// derive the group name `amplihack-<host>[-<tmux>]-<slug(topic)>`.
    pub topic: String,

    /// Add one tool to the scoped Copilot allowlist. Repeatable, order-preserving
    /// (maps to `copilot --allow-tool <TOOL>`). With none given the agent gets
    /// the read-only default (`view`/`grep`/`glob`).
    #[arg(long = "allow-tool")]
    pub allow_tool: Vec<String>,

    /// Explicit opt-in to grant **all** Copilot tools (`--allow-all-tools`, not
    /// the wider `--allow-all`). Overrides `--allow-tool`. Dangerous: an accepted
    /// group message can then invoke any tool.
    #[arg(long = "dangerous-all-tools")]
    pub dangerous_all_tools: bool,

    /// Override the generated group name entirely.
    #[arg(long = "group-name")]
    pub group_name: Option<String>,

    /// Override the `<host>` token used in the generated group name (default:
    /// system hostname).
    #[arg(long)]
    pub host: Option<String>,

    /// Max reconnect attempts (bounded exponential backoff) before a clean
    /// shutdown when the daemon is down. Defaults to 10.
    #[arg(long = "retry-budget")]
    pub retry_budget: Option<u32>,

    /// Bounded turn-queue capacity (also settable via
    /// `AMPLIHACK_SIGNAL_INBOX_CAPACITY`). Defaults to 32.
    #[arg(long = "inbox-capacity")]
    pub inbox_capacity: Option<usize>,

    /// Explicit, documented opt-in to allow a **non-loopback** signal-cli daemon
    /// endpoint. Without it, a non-`127.0.0.1` endpoint fails closed (exit 2).
    #[arg(long = "unsafe-remote-endpoint")]
    pub unsafe_remote_endpoint: bool,
}
