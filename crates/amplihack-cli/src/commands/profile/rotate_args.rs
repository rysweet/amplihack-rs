//! The `profile rotate` command line: its subcommands and tuning flags.
//! Split from `rotate/mod.rs`, which re-exports them; built on every
//! platform, as the command line is.

/// `profile rotate`: one cycle, or a subcommand. Tuning flags of `start` and
/// `watch` go after the subcommand.
#[derive(Debug, clap::Args)]
#[command(args_conflicts_with_subcommands = true)]
pub struct RotateArgs {
    #[command(subcommand)]
    pub action: Option<RotateAction>,
    /// Measure and decide, print what would happen, and change nothing
    #[arg(long)]
    pub dry_run: bool,
    #[command(flatten)]
    pub tune: TuneFlags,
}

#[derive(Debug, clap::Subcommand)]
pub enum RotateAction {
    /// Start `rotate watch` as a detached background process
    Start(WatchFlags),
    /// Run cycles in the foreground: on a limit record, at a recorded reset, and at least every --interval seconds
    Watch(WatchFlags),
    /// Stop the background rotator
    Stop,
    /// Show whether the rotator runs, the live profile and the last cycle
    Status,
    /// Show, or set, whether launches start the rotator while auto-switch is on
    Autostart {
        #[arg(value_parser = ["on", "off"])]
        state: Option<String>,
    },
    /// Show the rotation owner that launches defer to, or clear it
    Owner {
        #[command(subcommand)]
        action: Option<OwnerAction>,
    },
}

/// `profile rotate owner` subcommands.
#[derive(Debug, Clone, Copy, clap::Subcommand)]
pub enum OwnerAction {
    /// Remove the owner marker, so launches start the rotator again
    Clear,
}

/// Thresholds and margins. Kept as text so the error can name the flag; see
/// `settings::resolve`.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct TuneFlags {
    /// Swap when the live session usage reaches N% (default 85)
    #[arg(long, value_name = "N")]
    pub session_at: Option<String>,
    /// Swap when the live weekly usage reaches N% (default 90)
    #[arg(long, value_name = "N")]
    pub week_at: Option<String>,
    /// Points of room now a target needs over a live login that still has room (default 5; at least 1 applies)
    #[arg(long, value_name = "N")]
    pub margin: Option<String>,
    /// Points of headroom that justify a swap below the thresholds (default 30)
    #[arg(long, value_name = "N")]
    pub upgrade_margin: Option<String>,
    /// Seconds after a swap during which no upgrade happens, and no move from a live login that still has room to one at or above --session-at; 0 disables (default 3600)
    #[arg(long, value_name = "SECS")]
    pub hold: Option<String>,
    /// Use plan logins above N% only after those at or below it and before credits (default 95)
    #[arg(long, value_name = "N")]
    pub target_week_max: Option<String>,
    /// Move onto an overflow profile only when the earliest plan reset is more than SECS away; 0 means at once (default 1800)
    #[arg(long, value_name = "SECS")]
    pub overflow_wait: Option<String>,
    /// 1: a plan reset no reading reports counts as far away, so an unknown reset can move onto an overflow profile and spend money; 0: it never does (default 0)
    #[arg(long, value_name = "0|1")]
    pub overflow_unknown_reset: Option<String>,
    /// Models whose spent week alone never moves the host onto a pay-per-token profile while a plan login has session and all-models room, comma-separated (default: none, all weeks selected by --models count)
    #[arg(long, value_name = "MODEL[,MODEL]")]
    pub overflow_ignores_model_week: Option<String>,
    /// Leave a login out of the choice of target from this long before its sign-in end time, and move off the live login then; a whole number with s, m, h or d (bare: seconds); 0 turns it off (default 2h)
    #[arg(long, value_name = "DURATION")]
    pub sign_in_end_margin: Option<String>,
    /// Write an ALERT when a login's sign-in end time comes within N days; 0 turns this ALERT off (default 3)
    #[arg(long, value_name = "N")]
    pub sign_in_end_alert_days: Option<String>,
    /// List every model the sessions use (Fable, Opus, Sonnet), comma-separated. Rotation counts the all-models week and only the listed model weeks (default: every week). A session using an omitted model can land on a login with its week spent. A missing listed week triggers a check before a move.
    #[arg(long, value_name = "MODEL[,MODEL]")]
    pub models: Option<String>,
    /// Shared directory where each rotator records its live login; a login live in another rotator ranks after every other login of its kind with room and is taken only when no other of its kind has room (default: off)
    #[arg(long, value_name = "DIR")]
    pub shared_live_dir: Option<String>,
    /// Profile to use on credits when no plan login has room. It ranks normally below --target-week-max and last above it. At the ceiling, skip a move it would immediately reverse. At or above the ceiling, leave it for another plan login with room (default: none)
    #[arg(long, value_name = "PROFILE")]
    pub credit_fallback: Option<String>,
    /// on or 1: the rotator adds Claude Code's account-move approvals for every pair of known accounts, plan or credit and in any organization, to ~/.claude.json and each profile's .claude.json, at each move and after each cycle; off or 0: it adds none; any other value counts as off (default on)
    #[arg(long, value_name = "on|off")]
    pub approve_account_moves: Option<String>,
}

#[derive(Debug, Clone, Default, clap::Args)]
pub struct WatchFlags {
    #[command(flatten)]
    pub tune: TuneFlags,
    /// Longest wait between cycles; a limit record or a recorded reset runs one sooner (default 600)
    #[arg(long, value_name = "SECS")]
    pub interval: Option<String>,
    /// Set by `start`: the pid file is already written
    #[arg(long, hide = true)]
    pub spawned: bool,
    /// `watch` only: record this rotator as the owner launches defer to,
    /// run by the service manager unit UNIT (found from the cgroup when omitted)
    #[arg(long, value_name = "UNIT", num_args = 0..=1, require_equals = true)]
    pub supervised: Option<Option<String>>,
    /// `watch` only, set by a running rotator before it re-executes the
    /// installed binary: parse these arguments, resolve the settings and
    /// exit, with no cycle (issue #2339)
    #[arg(long, hide = true)]
    pub check_args: bool,
}
