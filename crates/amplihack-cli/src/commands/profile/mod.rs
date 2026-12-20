//! `amplihack profile`: manual Claude Code login profiles.
//!
//! A profile is a directory under the profile root that is handed to Claude
//! Code as `CLAUDE_CONFIG_DIR`. amplihack never copies credentials and never
//! changes the parent environment. `profile usage` and the rotator read a
//! profile's OAuth token in memory to ask the usage endpoint, and may
//! refresh it once under Claude's lock (`usage_direct`, issue #1844). With
//! auto-switch on (off by default) amplihack may move a login file between
//! profile directories; see `auto_switch`.

#[cfg(unix)]
mod attempt;
mod auto_switch;
mod capacity_summary;
mod capacity_weight;
mod default_live;
#[cfg(unix)]
mod duplicates;
#[cfg(unix)]
pub(in crate::commands::profile) mod expected;
pub(crate) mod governor_view;
#[cfg(unix)]
pub(crate) mod harness_overflow;
mod keychain;
#[cfg(unix)]
mod kind;
#[cfg(unix)]
mod limit_note;
#[cfg(unix)]
pub(crate) mod limit_wait;
#[cfg(unix)]
mod organisation;
/// Issue #2030: Commander option arity, for the `amplihack claude` passthrough rewrite.
pub(crate) use limit_wait::claude_args::option_end as claude_option_end;
#[cfg(unix)]
mod login_check;
mod name;
mod overflow;
mod pointer;
mod probe_limits;
mod probe_logs;
mod probe_sandbox;
mod probe_tmp;
mod root_cmd;
mod root_config;
mod rotate;
mod rotate_args;
mod run;
#[cfg(unix)]
mod seed_cmd;
mod settings_refresh;
mod shared_dirs;
/// Issue #3750: each login's sign-in end time.
#[cfg(unix)]
mod sign_in_end;
mod store;
mod supervise_gate;
mod usage_cmd;
mod usage_codex;
#[cfg(unix)]
mod usage_direct;
/// Issue #3813: an excluded login's usage, read with its stored token only.
mod usage_excluded;
mod usage_history;
mod usage_parse;
#[cfg(unix)]
mod usage_passive;
mod usage_request;
#[cfg(unix)]
mod usage_retry;
mod usage_source;
mod usage_view;
#[cfg(unix)]
mod verify_cmd;

#[cfg(test)]
mod tests_capacity_summary;
#[cfg(test)]
mod tests_capacity_weight;
#[cfg(test)]
mod tests_commands;
#[cfg(all(test, unix))]
mod tests_default_live;
#[cfg(test)]
mod tests_docs_sync;
#[cfg(test)]
mod tests_docs_sync_platform;
#[cfg(test)]
mod tests_docs_sync_probe;
#[cfg(all(test, unix))]
mod tests_duplicates;
#[cfg(all(test, unix))]
mod tests_expected;
#[cfg(all(test, unix))]
mod tests_fake_http;
#[cfg(all(test, unix))]
mod tests_issue_2279_profile;
#[cfg(all(test, unix))]
mod tests_issue_3717_history;
#[cfg(all(test, unix))]
mod tests_issue_3849_sign_in;
#[cfg(all(test, unix))]
mod tests_issue_3884_login;
#[cfg(all(test, unix))]
mod tests_keychain;
#[cfg(all(test, unix))]
mod tests_kind;
#[cfg(all(test, unix))]
mod tests_kind_keychain;
#[cfg(all(test, unix))]
mod tests_login_check;
#[cfg(test)]
mod tests_name;
#[cfg(test)]
mod tests_pointer;
#[cfg(test)]
mod tests_probe_limits;
#[cfg(all(test, unix))]
mod tests_probe_logs;
#[cfg(all(test, unix))]
mod tests_probe_sandbox;
#[cfg(all(test, unix))]
mod tests_probe_tmp;
#[cfg(test)]
mod tests_root_config;
#[cfg(test)]
mod tests_root_save;
#[cfg(test)]
mod tests_run;
#[cfg(test)]
mod tests_seed;
#[cfg(all(test, unix))]
mod tests_settings_refresh;
#[cfg(all(test, unix))]
mod tests_shared_dirs;
#[cfg(all(test, unix))]
mod tests_sign_in_end;
#[cfg(test)]
mod tests_store;
#[cfg(test)]
mod tests_usage_cmd;
#[cfg(test)]
mod tests_usage_codex;
#[cfg(all(test, unix))]
mod tests_usage_direct;
#[cfg(all(test, unix))]
mod tests_usage_direct_scan;
#[cfg(test)]
mod tests_usage_history;
#[cfg(all(test, unix))]
mod tests_usage_history_bound;
#[cfg(test)]
mod tests_usage_parse;
#[cfg(all(test, unix))]
mod tests_usage_passive;
#[cfg(test)]
mod tests_usage_request;
#[cfg(test)]
mod tests_usage_shape;
#[cfg(all(test, unix))]
mod tests_usage_source;
#[cfg(test)]
mod tests_usage_view;
#[cfg(test)]
mod tests_verify;
#[cfg(all(test, unix))]
mod tests_verify_cmd;
#[cfg(all(test, unix))]
mod tests_wait_for_refreshes;

use anyhow::{Context, Result};
/// For `amplihack sessions` (issue #1746): the live check and profile root.
#[cfg(unix)]
pub(crate) use auto_switch::claude_config_dirs;
/// File helpers shared with the usage-limit wait (#1618).
#[cfg(unix)]
use auto_switch::fsx;
pub(crate) use auto_switch::{
    home_statusline_command, launch_warning as capacity_launch_warning,
    recipe_warning as capacity_recipe_warning, statusline_binary, statusline_binary_at,
    statusline_entry::is_amplihack_statusline,
};
use clap::Subcommand;
pub(crate) use name::ProfileName;
#[cfg(test)]
use root_cmd::{render_list, render_show};
pub(crate) use root_config::store_from_env;
pub(crate) use rotate::autostart_on_launch;
#[cfg(unix)]
pub(crate) use rotate::warn_foreign_rotator;
// `refresh_profile_settings` returns `settings_refresh::ProfileRefresh`,
// which stays unexported: its callers reach its two fields and never name
// the type, and re-exporting a name nothing writes is a warning here.
pub(crate) use settings_refresh::{Refresh, refresh_profile_settings};
use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::PathBuf;
pub(crate) use store::ProfileStore;
pub(crate) use store::ROOT_ENV;
pub use supervise_gate::maybe_supervise;

/// Name of the profile a parent launch resolved. Every launch that applies a
/// profile sets it on its child, so nested `amplihack` launches keep the same
/// profile even if the default pointer changes (issue #1567).
pub const PROFILE_ENV: &str = "AMPLIHACK_CLAUDE_PROFILE";

/// The hint of [`ProfileError::AutoSwitchConfig`] (issue #2218).
pub(crate) const AUTO_SWITCH_CONFIG_HINT: &str = "fix what the message names and retry; do not \
     remove <root>/.auto-switch, which holds the exclude list (see \"Settings file\" in \
     docs/reference/profile-command.md)";

/// The hint of [`ProfileError::AutoSwitchExcludeAtRisk`] (issue #2218).
pub(crate) const EXCLUDE_AT_RISK_HINT: &str = "do not remove <root>/.auto-switch: that drops its \
     exclude list, and the rotator would probe and refresh the logins it excluded; see \
     \"Unreadable exclude list\" in docs/reference/profile-command.md";

#[derive(Debug, thiserror::Error)]
pub enum ProfileError {
    #[error("invalid profile name {0:?}")]
    InvalidName(String),
    #[error("profile {0:?} not found")]
    NotFound(String),
    #[error("profile {0:?} already exists")]
    AlreadyExists(String),
    #[error("removing a profile requires confirmation")]
    ConfirmationRequired,
    #[error("--profile cannot be combined with {0}")]
    UnsupportedMode(String),
    #[error("default profile {0:?} no longer exists")]
    PointerDangling(String),
    #[error("default profile pointer is unreadable: {0}")]
    PointerCorrupt(String),
    #[error("invalid profile root: {0:?}")]
    InvalidRoot(String),
    #[error("saved profile root in {path:?} is invalid: {reason}")]
    InvalidSavedRoot { path: String, reason: String },
    #[error("invalid shared Claude settings: {0}")]
    InvalidSharedSettings(String),
    #[error("shared Claude asset source is not a directory: {0:?}")]
    InvalidSharedSource(String),
    #[error("shared Claude assets exceed the copy limit: {0}")]
    SharedAssetLimit(String),
    #[error("profile root cannot be inside shared Claude assets at {0:?}")]
    SharedSourceContainsRoot(String),
    #[error(
        "profile seeding failed ({seed_error}); cleanup of {path:?} also failed: {cleanup_error}"
    )]
    SeedCleanupFailed {
        path: String,
        seed_error: String,
        cleanup_error: String,
    },
    #[error("refusing symlinked or out-of-root path {0:?}")]
    SymlinkRefused(String),
    #[error("profile directory has unsafe ownership or permissions: {0:?}")]
    UnsafePermissions(String),
    #[error("i/o error: {0}")]
    Io(#[from] std::io::Error),
    #[error("profile {profile:?}: its login is in use by a session in profile {host:?}")]
    Leased { profile: String, host: String },
    #[error(
        "profile {profile:?}: its directory holds the login of profile {live:?} for a running session"
    )]
    HostsForeignAccount { profile: String, live: String },
    #[error("auto-switch settings: {0}")]
    AutoSwitchConfig(String),
    /// Issue #2218: a corrupt `.auto-switch` refused where removing it, the
    /// generic `AutoSwitchConfig` fix, would drop its exclude list. The
    /// message says which command recovers it; the hint never says remove.
    #[error("auto-switch settings: {0}")]
    AutoSwitchExcludeAtRisk(String),
    #[error("auto-switch state is inconsistent: {0}")]
    AutoSwitchInvariant(String),
    #[error("auto-switch install: {0}")]
    AutoSwitchInstall(String),
    #[error("auto-switch is not available on this platform")]
    AutoSwitchUnsupported,
    #[error("{0}")]
    RotateConfig(String),
    #[error("the external login rotator holds <root>/.rotator/lock")]
    RotatePrototypeRunning,
    #[error("swap refused: {0}")]
    RotateRefused(String),
    /// Issue #3691: `profile switch --none` could not remove the rotation
    /// pin; the hold stays, and the command exits non-zero.
    #[error("rotation release failed: {0}; the rotation hold is still in place")]
    RotateReleaseFailed(String),
    /// Issue #3691: `profile switch --none` removed the rotation pin, then
    /// could not remove the default pointer; exits non-zero.
    #[error(
        "rotation released, but the default pointer was not removed: {0}; the pin is gone and .default remains"
    )]
    RotateReleasePartial(String),
    #[error("profile verify: {0}")]
    Verify(String),
    /// `profile seed-record` refused: the whole line, reason included.
    #[error("{0}")]
    SeedRefused(String),
    #[error("rotate state is inconsistent: {0}")]
    RotateInconsistent(String),
    #[error("rotation gate did not settle")]
    GateUnsettled,
    #[error("profile rotate is not available on this platform")]
    RotateUnsupported,
    #[error("rotate: {0}")]
    RotateDaemon(String),
    #[error(
        "profile {0} is a subscription profile with no login of its own; launching it would bill the Claude Platform API key per token. Run 'amplihack profile login {0}', or run 'amplihack profile kind set {0} api-key' if per-token billing is intended."
    )]
    SubscriptionNoLogin(String),
    /// Issue #2885: on macOS the profile has no login file and the Keychain
    /// gave no answer. A refusal of its own, so that a locked Keychain is
    /// never reported as "no login", and never taken for an API key. The
    /// cause is one of five fixed texts; nothing `security` printed is here.
    #[cfg(unix)]
    #[error(
        "profile {name} has no login file and the macOS Keychain could not be read ({cause}); launching it could bill the Claude Platform API key per token. Unlock the login Keychain and run again, or run 'amplihack profile kind set {name} api-key' if per-token billing is intended."
    )]
    KeychainUnreadable {
        name: String,
        cause: keychain::Cause,
    },
    #[error(
        "profile {0} is an API-key profile; the API-key tier is fixed at 10, so --tier cannot be set"
    )]
    PlatformTierFixed(String),
    /// `switch` onto an API-key profile while the API-key block is active.
    #[error(
        "profile {name}: the API key is blocked ({reason}) until {}",
        block_end(*.until)
    )]
    PlatformBlocked {
        name: String,
        reason: String,
        until: i64,
    },
    #[error(
        "inherited AMPLIHACK_CLAUDE_PROFILE {value}: {}",
        .source.inherited_reason()
    )]
    Inherited {
        /// Escaped and shortened by `escape_for_error`.
        value: String,
        source: Box<ProfileError>,
    },
}

impl ProfileError {
    pub fn hint(&self) -> &'static str {
        match self {
            Self::InvalidName(_) => {
                "names match [A-Za-z0-9][A-Za-z0-9._-]{0,63}, without '..' or a trailing '.'"
            }
            Self::NotFound(_) | Self::AlreadyExists(_) => "run `amplihack profile list`",
            Self::ConfirmationRequired => "re-run with --yes",
            Self::UnsupportedMode(_) => "launch without --docker/--auto, or without --profile",
            Self::PointerDangling(_) => "run `amplihack profile switch <name>` or add the profile",
            Self::PointerCorrupt(_) => "re-run `amplihack profile switch <name>`",
            Self::InvalidRoot(_) => {
                "use an absolute path: set AMPLIHACK_CLAUDE_PROFILE_ROOT to one, or run: amplihack profile root <absolute dir>"
            }
            Self::InvalidSavedRoot { .. } => {
                "fix or remove ~/.amplihack/profile-root, or run: amplihack profile root <absolute dir>"
            }
            Self::InvalidSharedSettings(_) => "repair ~/.claude/settings.json and retry",
            Self::InvalidSharedSource(_) => "ensure ~/.claude is a directory and retry",
            Self::SharedAssetLimit(_) => {
                "under ~/.claude, shrink what the message reports: the entries of a named folder, an oversized file, or the nesting depth"
            }
            Self::SharedSourceContainsRoot(_) => "choose a profile root outside ~/.claude",
            Self::SeedCleanupFailed { .. } => {
                "remove the reported partial directory before retrying"
            }
            Self::SymlinkRefused(_) => "remove the symlink and re-add the profile",
            Self::UnsafePermissions(_) => {
                "ensure the profile is owned by your user and run `chmod go-rwx <profile-directory>`"
            }
            Self::Io(_) => "check permissions on the profile root",
            Self::Leased { .. } | Self::HostsForeignAccount { .. } => {
                "wait for that session to end, or run `amplihack profile auto-switch status`"
            }
            // Issue #2218: never "remove the file". Every case that reaches
            // it (a busy lock, a change over 4096 bytes, an unsafe root, a
            // failed write) leaves a file whose exclude list is in force.
            Self::AutoSwitchConfig(_) => AUTO_SWITCH_CONFIG_HINT,
            Self::AutoSwitchExcludeAtRisk(_) => EXCLUDE_AT_RISK_HINT,
            Self::AutoSwitchInvariant(_) => {
                "see the Recovery section of docs/howto/claude-profiles.md"
            }
            Self::AutoSwitchInstall(_) => {
                "fix or remove the reported file, then run `amplihack profile auto-switch repair`"
            }
            Self::AutoSwitchUnsupported => "auto-switch needs Linux or another Unix; leave it off",
            Self::RotateConfig(_) => {
                "run `amplihack profile rotate --help` for the accepted values"
            }
            Self::RotatePrototypeRunning => {
                "stop the external rotator (tmux session claude-rotator) first"
            }
            Self::RotateRefused(_) => {
                "nothing was moved; see \"Swap refused\" in docs/howto/claude-profile-rotation.md"
            }
            Self::RotateReleaseFailed(_) => {
                "fix the reported cause, then run `amplihack profile switch --none` again"
            }
            Self::RotateReleasePartial(_) => {
                "the rotator is released; fix the reported cause, then run `amplihack profile switch --none` again to remove .default"
            }
            Self::Verify(_) => {
                "nothing was moved; see \"profile verify\" in docs/reference/profile-command.md"
            }
            Self::SeedRefused(_) => {
                "nothing was moved; see \"profile seed-record\" in docs/reference/profile-command.md"
            }
            Self::RotateInconsistent(_) => {
                "see the Recovery section of docs/howto/claude-profile-rotation.md"
            }
            Self::RotateUnsupported => "rotate needs Linux or another Unix",
            Self::GateUnsettled => "nothing was moved; the next cycle decides again",
            Self::RotateDaemon(_) => "run `amplihack profile rotate status`",
            Self::SubscriptionNoLogin(_) => {
                "amplihack profile login <name>, or: amplihack profile kind set <name> api-key"
            }
            #[cfg(unix)]
            Self::KeychainUnreadable { .. } => {
                "unlock the login Keychain and run again, or: amplihack profile kind set <name> api-key"
            }
            Self::PlatformTierFixed(_) => {
                "run `amplihack profile overflow add <name>` without --tier"
            }
            Self::PlatformBlocked { .. } => "amplihack profile overflow clear --platform",
            Self::Inherited { source, .. } if matches!(**source, Self::UnsupportedMode(_)) => {
                "unset AMPLIHACK_CLAUDE_PROFILE and CLAUDE_CONFIG_DIR to run with --docker/--auto"
            }
            Self::Inherited { source, .. }
                if matches!(**source, Self::InvalidName(_) | Self::NotFound(_)) =>
            {
                "unset AMPLIHACK_CLAUDE_PROFILE, or create the profile with `amplihack profile add <name>`"
            }
            // The profile exists but cannot be used: the cause's own hint applies.
            Self::Inherited { source, .. } => source.hint(),
        }
    }

    /// Fixed reason shown in an `Inherited` error. The value is printed once,
    /// escaped, so nothing that embeds the raw value is repeated here. An I/O
    /// error shows only its `ErrorKind`, which never contains the value.
    fn inherited_reason(&self) -> Cow<'static, str> {
        match self {
            Self::InvalidName(_) => "invalid name".into(),
            Self::NotFound(_) => "not found".into(),
            Self::SymlinkRefused(_) => "refused path".into(),
            Self::UnsafePermissions(_) => "unsafe permissions".into(),
            Self::Io(e) => format!("i/o error on profile root ({})", e.kind()).into(),
            Self::UnsupportedMode(_) => "not applied with --docker, --auto or Docker".into(),
            // Profile names here are validated, so the message is safe to repeat.
            Self::Leased { .. } | Self::HostsForeignAccount { .. } => self.to_string().into(),
            _ => "not usable".into(),
        }
    }
}

/// When an API-key block ends, in the rotate log's time format.
fn block_end(until: i64) -> String {
    #[cfg(unix)]
    {
        rotate::timestamp(until)
    }
    #[cfg(not(unix))]
    {
        // No rotator records a block here; the epoch seconds are exact.
        until.to_string()
    }
}

/// Escapes a value for an error message (no raw control bytes) and
/// cuts the escaped form to 64 characters, marking a cut with '…'.
pub(crate) fn escape_for_error(raw: &str) -> String {
    const MAX: usize = 64;
    // Escaping never shortens a character, so MAX + 1 raw chars are enough to
    // tell whether the escaped form needs cutting.
    let head: String = raw.chars().take(MAX + 1).collect();
    let escaped = format!("{head:?}");
    if escaped.chars().count() <= MAX {
        return escaped;
    }
    let mut out: String = escaped.chars().take(MAX).collect();
    out.push('…');
    out
}

fn inherited_error(raw: &str, source: ProfileError) -> ProfileError {
    ProfileError::Inherited {
        value: escape_for_error(raw),
        source: Box::new(source),
    }
}

pub(crate) fn with_hint(e: ProfileError) -> anyhow::Error {
    anyhow::anyhow!("{e}\nhint: {}", e.hint())
}

#[derive(Debug, Subcommand)]
pub enum ProfileCommands {
    /// Create a profile and copy allowlisted shared Claude assets (does not run Claude)
    Add { name: String },
    /// List profiles after a `root:` line; the default is marked with '*'
    List,
    /// Show the default profile name and directory
    Show,
    /// Move a profile's login into ~/.claude, make it the default and hold
    /// rotation on it; --none releases rotation and clears the default.
    /// Switching moves that profile's login file away from sessions started
    /// with `--profile <name>`.
    Switch {
        #[arg(required_unless_present = "none")]
        name: Option<String>,
        /// Clear the default and release rotation: `launch` and `claude` then
        /// use no profile, and the rotator picks the login again
        #[arg(long, conflicts_with = "name")]
        none: bool,
    },
    /// Delete a profile directory
    Remove {
        name: String,
        /// Confirm deletion
        #[arg(long)]
        yes: bool,
    },
    /// Run `claude` interactively under a profile so you can log in
    Login { name: String },
    /// Launch Claude under a profile; arguments after `--` go to Claude
    Run {
        name: String,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        args: Vec<String>,
    },
    /// Show each profile's weekly and session usage as a bar view, in the
    /// order the rotator ranks headroom, then each Codex account's live
    /// rate limits
    ///
    /// Rate: the capacity summary's rate covers the last 6 h. It starts at
    /// the oldest history entry in that window written by `profile usage`
    /// (which tried every login; one it could not read is left out of the
    /// rate), or written by the rotator and holding every login read now.
    /// That start entry must itself be at least 4.5 h old, or the rate and
    /// runway are unknown. Only logins read at both ends count. Each login
    /// counts its net rise within each week. A week resets when its reset
    /// time passes or moves later by more than an hour, never on a fall
    /// alone. A fall that a later reading reverses adds nothing, and a fall
    /// that stays adds no use, so the rate is never negative. Each login's
    /// use is weighted by its capacity weight. The runway adds back the
    /// weekly resets due in the next 24 h.
    ///
    /// Passive: a stored reading younger than 300 s
    /// (AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS, at most 3600) is used
    /// without starting claude; the ~/.claude row and
    /// AMPLIHACK_PROFILE_USAGE_PROBE=auto or text always probe.
    Usage {
        /// Profiles to probe (default: all, and the Codex accounts)
        names: Vec<String>,
        /// Print the profile rows as one JSON array (Claude only; the Codex rows are in --summary-json)
        #[arg(long)]
        json: bool,
        /// Print the previous 7-column table instead of the bar view
        #[arg(long, conflicts_with_all = ["json", "summary_json"])]
        table: bool,
        /// Show reset times in UTC instead of local time (bar view only)
        #[arg(long, conflicts_with_all = ["json", "table", "summary_json"])]
        utc: bool,
        /// Print one JSON object: the --json Claude rows, the capacity summary
        /// and the Codex rows.
        /// Its rate covers the last 6 h, starts at the oldest entry in that
        /// window from `profile usage` or from a rotator cycle holding every
        /// login read now, needs that entry to be at least 4.5 h old, and is
        /// weighted
        #[arg(long, conflicts_with_all = ["json", "raw"])]
        summary_json: bool,
        /// Also print what `claude` wrote to stdout and stderr
        #[arg(long)]
        raw: bool,
        /// Session % below which a login counts as usable now (1-100; default 95, or AMPLIHACK_PROFILE_USAGE_USABLE_SESSION_PCT)
        #[arg(long, value_parser = clap::value_parser!(u8).range(1..=100))]
        usable_session_pct: Option<u8>,
        /// Also run one /usage probe per usage-credits-on account to fill SPEND (starts claude)
        #[arg(long)]
        spend: bool,
        /// Also run `claude auth status` for each login whose sign-in end time the cache has not read since its login file changed, or whose last read failed (starts claude)
        #[arg(long)]
        sign_in_ends: bool,
        /// Seconds each probe may run (default 120, max 600; or AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS)
        #[arg(long, hide = true, value_parser = clap::value_parser!(u64).range(1..=probe_limits::MAX_TIMEOUT_SECS))]
        timeout_secs: Option<u64>,
    },
    /// Switch accounts automatically when one nears its usage limit
    AutoSwitch {
        #[command(subcommand)]
        command: auto_switch::AutoSwitchCommand,
    },
    /// Print the profile root and its source, or save <dir> as the root
    Root { dir: Option<String> },
    /// Keep the login in ~/.claude on the profile with the most capacity left
    Rotate(Box<rotate::RotateArgs>),
    /// Mark profiles as credit-backed overflow for the rotator (costs real money)
    Overflow {
        #[command(subcommand)]
        command: overflow::OverflowCommand,
    },
    /// Print the account the server reports for ~/.claude and each profile's
    /// login, against the account recorded for it; --fix moves crossed logins
    #[cfg(unix)]
    Verify {
        /// Move each profile login that is another profile's recorded account
        /// into that profile's empty folder (moves only; lists the moves first)
        #[arg(long)]
        fix: bool,
    },
    /// Show the account a profile with no record would be recorded with, from one
    /// fresh reading; --write records it. Moves no login
    #[cfg(unix)]
    SeedRecord {
        name: String,
        /// Write the record, under the rotate lock; never replaces a record
        #[arg(long)]
        write: bool,
    },
    /// Show or override each profile's kind: subscription or api-key (billed per token)
    #[cfg(unix)]
    Kind {
        #[command(subcommand)]
        command: kind::KindCommand,
    },
    /// Delete the session logs old usage probes left in ~/.claude/projects
    /// (never run automatically; try --dry-run first)
    PruneProbeLogs {
        /// Folder to clean (default: $HOME/.claude/projects/<encoded $HOME>)
        #[arg(long)]
        dir: Option<String>,
        /// List the matching files and delete nothing
        #[arg(long)]
        dry_run: bool,
    },
    /// Records a usage-limit stop on LOGIN for the rotator, from the stop
    /// text on stdin (run by the `limit-resume` hook, issue #3392)
    #[cfg(unix)]
    #[command(name = "note-limit", hide = true)]
    NoteLimit { login: String },
    /// Status-line wrapper run by Claude Code (installed by `auto-switch install`)
    #[command(hide = true)]
    Statusline {
        #[arg(long)]
        root: Option<String>,
        #[arg(long)]
        owner: Option<String>,
    },
}

pub fn run_profile(cmd: ProfileCommands) -> Result<()> {
    handle(cmd).map_err(|e| match e.downcast::<ProfileError>() {
        Ok(pe) => with_hint(pe),
        Err(other) => other,
    })
}

fn handle(cmd: ProfileCommands) -> Result<()> {
    // The wrapper's output belongs to Claude's status line: no error lines on
    // stdout, and its exit code is the original status line's.
    if let ProfileCommands::Statusline { root, owner } = &cmd {
        std::process::exit(auto_switch::statusline(root.as_deref(), owner.as_deref()));
    }
    // Needs no profile store: it reads only the shared projects folder.
    if let ProfileCommands::PruneProbeLogs { dir, dry_run } = &cmd {
        let code = probe_logs::run(
            dir.as_deref().map(std::path::Path::new),
            *dry_run,
            std::env::var_os("HOME").as_deref(),
            &mut std::io::stdout().lock(),
            &mut std::io::stderr().lock(),
        );
        if code != 0 {
            std::process::exit(code);
        }
        return Ok(());
    }
    // Before the root is resolved, so it can repair a damaged saved root.
    if let ProfileCommands::Root { dir } = cmd {
        return Ok(root_cmd::run(dir)?);
    }
    let (store, source) = root_config::store_from_env()?;
    match cmd {
        ProfileCommands::Add { name } => {
            let dir = store.add(&ProfileName::parse(&name)?)?;
            println!("created profile {name} at {}", dir.display());
            println!("next: amplihack profile login {name}");
            root_cmd::record_after_add(&store);
            // Issue #3916: approve the account moves in every config folder.
            rotate::swap_finish::account_moves::after_command(
                &store,
                usage_cmd::home_dir().as_deref(),
            );
        }
        ProfileCommands::List => {
            println!("{}", root_cmd::root_line(store.root(), source));
            let mut warnings = Vec::new();
            let out = root_cmd::render_list_with(
                &store,
                usage_cmd::home_dir().as_deref(),
                &mut warnings,
            )?;
            if out.is_empty() {
                println!("no profiles; create one with `amplihack profile add <name>`");
            } else {
                print!("{out}");
            }
            for w in warnings {
                eprintln!("{w}");
            }
        }
        ProfileCommands::Show => {
            let mut warnings = Vec::new();
            print!(
                "{}",
                root_cmd::render_show_with(
                    &store,
                    usage_cmd::home_dir().as_deref(),
                    &mut warnings
                )?
            );
            for w in warnings {
                eprintln!("{w}");
            }
        }
        ProfileCommands::Switch { none: true, .. } => println!("{}", clear_default(&store)?),
        ProfileCommands::Switch { name, .. } => {
            let name = ProfileName::parse(name.as_deref().unwrap_or_default())?;
            store.resolve(&name)?;
            // Issue #1700: the rotator's live login counts as held here, since
            // `launch` and `claude` redirect that profile to `~/.claude`.
            #[cfg(unix)]
            kind_guard(&store, &name, usage_cmd::home_dir().as_deref(), true)?;
            // Nothing before this call writes `.default`. The switch writes
            // it only after it has succeeded, under the rotate lock, so a
            // refused switch leaves the default as it was (issue #3732).
            rotate::switch_live(&store, &name)?;
        }
        ProfileCommands::Remove { name, yes } => {
            let name = ProfileName::parse(&name)?;
            if yes {
                auto_switch::guard(&store, &name, auto_switch::Action::Remove)?;
            }
            store.remove(&name, yes)?;
            println!("removed profile {name}");
            // Issue #3916: each backup is a whole `.claude.json`.
            rotate::swap_finish::account_moves::claude_json_backup::remove_for(&store, &name)
                .with_context(|| format!("the .claude.json backups of {name} were not removed"))?;
        }
        ProfileCommands::Login { name } => {
            let name = ProfileName::parse(&name)?;
            store.resolve(&name)?;
            auto_switch::guard(&store, &name, auto_switch::Action::Login)?;
            #[cfg(unix)]
            if kind::Ctx::load(&store, usage_cmd::home_dir().as_deref()).kind(&store, &name)
                == kind::Kind::Platform
            {
                println!("{}", kind::LOGIN_NOTE);
            }
            // Login spawns claude itself, not through the pre-spawn check.
            shared_dirs::ensure_for(&store, &name);
            #[cfg(unix)]
            login_check::login_checked(&store, &name, usage_cmd::home_dir().as_deref(), || {
                run::login(&store, &name)
            })?;
            #[cfg(not(unix))]
            run::login(&store, &name)?;
            auto_switch::signed_in(&store, &name);
        }
        ProfileCommands::Run { name, args } => {
            let name = ProfileName::parse(&name)?;
            store.resolve(&name)?;
            // `run` is never redirected to `~/.claude`, so the rotator's
            // live login does not count as held.
            #[cfg(unix)]
            kind_guard(&store, &name, usage_cmd::home_dir().as_deref(), false)?;
            auto_switch::guard(&store, &name, auto_switch::Action::Launch { join: false })?;
            run::run(&store, &name, args)?
        }
        ProfileCommands::Usage {
            names,
            json,
            table,
            utc,
            summary_json,
            raw,
            timeout_secs,
            usable_session_pct,
            spend,
            sign_in_ends,
        } => {
            let output = if summary_json {
                usage_cmd::Output::SummaryJson
            } else if json {
                usage_cmd::Output::Json
            } else if table {
                usage_cmd::Output::Table
            } else {
                usage_cmd::Output::Bars
            };
            let time = if utc {
                usage_view::TimeView::Utc
            } else {
                usage_view::TimeView::Local
            };
            let opts = usage_cmd::UsageOpts {
                output,
                time,
                raw,
                timeout_secs,
                usable_session_pct,
                spend,
                sign_in_ends,
            };
            usage_cmd::run(&store, &names, opts)?
        }
        ProfileCommands::AutoSwitch { command } => auto_switch::handle(&store, command)?,
        ProfileCommands::Rotate(args) => rotate::run(&store, source, *args)?,
        ProfileCommands::Overflow { command } => overflow::run(&store, command)?,
        #[cfg(unix)]
        ProfileCommands::SeedRecord { name, write } => seed_cmd::run(&store, &name, write)?,
        #[cfg(unix)]
        ProfileCommands::Verify { fix } => {
            let s = verify_cmd::run(&store, fix)?;
            if s.mismatches > s.moved {
                anyhow::bail!(
                    "{} folder(s) do not hold the account recorded for them",
                    s.mismatches - s.moved
                );
            }
        }
        #[cfg(unix)]
        ProfileCommands::NoteLimit { login } => {
            let code = limit_note::run(store.root(), &login, std::io::stdin().lock())?;
            if code != 0 {
                return Err(crate::command_error::exit_error(code));
            }
        }
        #[cfg(unix)]
        ProfileCommands::Kind { command } => {
            kind::run(&store, command, usage_cmd::home_dir().as_deref())?
        }
        ProfileCommands::Statusline { .. }
        | ProfileCommands::Root { .. }
        | ProfileCommands::PruneProbeLogs { .. } => {
            unreachable!("handled above")
        }
    }
    Ok(())
}

/// The launch guard (issue #1700): refuses a subscription profile with no
/// login of its own, before anything is set or spawned, unless its login is
/// held for it: leased or hosted by auto-switch, its folder holding the
/// rotator's recorded credit link (issue #3988), or, with `rotator_live`,
/// the rotator's identified live login.
#[cfg(unix)]
fn kind_guard(
    store: &ProfileStore,
    name: &ProfileName,
    home: Option<&std::path::Path>,
    rotator_live: bool,
) -> Result<(), ProfileError> {
    kind::launch_guard(store, name, home, || {
        auto_switch::login_held_elsewhere(store, name)
            || rotate::identify::credit_linked(store, name)
            || (rotator_live && rotate::is_live(store, home, name))
    })
}

/// Printed by `profile switch --none`.
const CLEARED: &str = "Default profile cleared.";
const NOT_SET: &str = "No default profile was set.";

const RELEASED: &str = "Rotation released; the rotator picks the best login on its next cycle.";

/// Releases the rotation pin and removes the default pointer, valid or not,
/// as one locked operation; the message to print. When the pin cannot be
/// released, nothing changes.
fn clear_default(store: &ProfileStore) -> Result<String, ProfileError> {
    store.check_root_not_symlink()?;
    let released = rotate::release(store)?;
    let mut out = String::from(if released.default { CLEARED } else { NOT_SET });
    if released.pin {
        out.push('\n');
        out.push_str(RELEASED);
    }
    Ok(out)
}

/// The one line printed when a launch of the rotator's live profile runs
/// against `~/.claude`.
fn live_launch_note(name: &str) -> String {
    format!(
        "note: profile '{name}' is the rotator's live login, which is in ~/.claude; \
         launching against ~/.claude."
    )
}

/// Resolution order: `--profile` flag, then a non-empty inherited
/// `AMPLIHACK_CLAUDE_PROFILE`, then the default pointer, then none. A flag
/// never reads the inherited value or the pointer; an inherited value never
/// reads the pointer and fails closed if it cannot be used. Docker and
/// `--auto` are handled by the caller (`launch_profile_dir_with`), which
/// refuses an inherited value in those modes before this is reached.
fn resolve_launch_profile(
    store: &ProfileStore,
    flag: Option<&str>,
    inherited: Option<&str>,
) -> Result<Option<(ProfileName, PathBuf)>, ProfileError> {
    if let Some(raw) = flag {
        let name = ProfileName::parse(raw)?;
        let dir = store.resolve(&name)?;
        return Ok(Some((name, dir)));
    }
    if let Some(raw) = inherited.filter(|v| !v.is_empty()) {
        return ProfileName::parse(raw)
            .and_then(|name| store.resolve(&name).map(|dir| (name, dir)))
            .map(Some)
            .map_err(|e| inherited_error(raw, e));
    }
    let Some(name) = pointer::read(store.root())? else {
        return Ok(None);
    };
    let dir = store.resolve(&name)?;
    Ok(Some((name, dir)))
}

fn validate_launch_flags(
    profile: Option<&str>,
    docker: bool,
    docker_env: bool,
    auto: bool,
) -> Result<(), ProfileError> {
    match profile {
        Some(_) => unsupported_mode(docker, docker_env, auto).map_or(Ok(()), Err),
        None => Ok(()),
    }
}

/// The launch mode a profile cannot be applied in, if any.
fn unsupported_mode(docker: bool, docker_env: bool, auto: bool) -> Option<ProfileError> {
    let mode = if docker {
        "--docker"
    } else if docker_env {
        "docker (env-activated)"
    } else if auto {
        "--auto"
    } else {
        return None;
    };
    Some(ProfileError::UnsupportedMode(mode.into()))
}

fn docker_env_active() -> bool {
    // Refuse the requested mode even when a missing/stopped daemon would
    // prevent activation; profile validation must precede any disk access.
    crate::docker::DockerDetector.requested_outside_container(false)
}

/// Profiles are not applied in Docker; fail closed rather than drop the profile.
pub(super) fn reject_docker_env() -> Result<()> {
    reject_docker_mode(docker_env_active())
}

fn reject_docker_mode(active: bool) -> Result<()> {
    match unsupported_mode(false, active, false) {
        Some(e) => Err(with_hint(e)),
        None => Ok(()),
    }
}

/// Re-validates a profile directory immediately before the child is spawned.
/// This narrows, but does not close, the window before `exec`.
///
/// Holds the auto-switch lock until the returned value is dropped, which the
/// caller does right after the spawn returns.
pub(crate) fn verify_launch_profile_dir(dir: &std::path::Path) -> Result<auto_switch::LaunchHold> {
    let name = dir
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| ProfileError::SymlinkRefused(dir.display().to_string()))
        .and_then(ProfileName::parse)
        .map_err(with_hint)?;
    let store = ProfileStore::from_env().map_err(with_hint)?;
    let verified = store.verify_profile_dir(&name).map_err(with_hint)?;
    if verified != dir {
        return Err(with_hint(ProfileError::SymlinkRefused(
            dir.display().to_string(),
        )));
    }
    // Issue #1700: checked again right before the spawn.
    #[cfg(unix)]
    kind_guard(&store, &name, usage_cmd::home_dir().as_deref(), false).map_err(with_hint)?;
    let join = LAUNCH_MAY_JOIN.load(std::sync::atomic::Ordering::Relaxed)
        && auto_switch::inside_session(dir);
    let hold = auto_switch::guard_launch(&store, &name, join).map_err(with_hint)?;
    // Issue #1634: the shared session links, under the hold. Never fails.
    shared_dirs::ensure_for(&store, &name);
    Ok(hold)
}

/// Set when this process's launch profile was inherited (tier 2), the only
/// case in which a launch may join a session whose directory hosts another
/// account. Read again by the pre-spawn check.
static LAUNCH_MAY_JOIN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Returns logins borrowed by the session that just ended in `dir`.
pub(crate) fn return_after_session(dir: &std::path::Path) {
    auto_switch::return_after_session(dir);
}

/// Variable that marks a launch already running under the rerun supervisor.
pub(crate) const AUTO_SWITCH_SUPERVISED_ENV: &str = auto_switch::SUPERVISED_ENV;

/// `multitask` seam: the profile a workstream inheriting `inherited` should
/// export, when auto-switch picks another one.
pub(crate) fn substitute_inherited_profile(inherited: &str) -> Option<String> {
    auto_switch::substitute_name(inherited)
}

/// `agent supervise` seam (issue #1760): the config directory a launch with
/// `flag` and no inherited `AMPLIHACK_CLAUDE_PROFILE` resolves to, as a
/// resumed pane runs it. That is the flag's profile, else the default
/// pointer's; `None` means `~/.claude` (neither is set, or the profile is the
/// rotator's live login). Prints nothing, takes no lock and refuses nothing
/// that only the launch itself checks. An error is a whole sentence.
pub(crate) fn resume_profile_dir(
    flag: Option<&str>,
    home: Option<&std::path::Path>,
) -> std::result::Result<Option<PathBuf>, String> {
    let store = ProfileStore::from_env().map_err(|e| e.to_string())?;
    let Some((name, dir)) =
        resolve_launch_profile(&store, flag, None).map_err(|e| e.to_string())?
    else {
        return Ok(None);
    };
    if default_live::could_be_live(&store, &name)
        && default_live::live_name(&store, home).is_some_and(|l| l == name)
    {
        return Ok(None);
    }
    Ok(Some(dir))
}

/// Recipe launches without a profile choice use Claude's ambient config, so
/// they follow the host's live login when there is no config override.
fn uses_default_launch_profile() -> bool {
    !std::env::var_os("AMPLIHACK_RECIPE_RUN_ID").is_some_and(|id| !id.is_empty())
}

/// Issue #3733: what a launch with no `--profile` and no inherited profile
/// does about the default pointer while the rotator wrote it.
#[derive(Debug, PartialEq, Eq)]
enum CreditPointer {
    /// The rotator wrote no pointer, or it could not be read: the launch
    /// resolves as it did before the credit pointer existed.
    Absent,
    /// The rotator's pointer is in place and this launch does not take it:
    /// it keeps a `CLAUDE_CONFIG_DIR` of its own, or a check on the
    /// pointer's login refused. The launch resolves no profile.
    NotTaken,
    /// The launch takes the pointer's login.
    Taken(ProfileName),
}

/// Issue #3733: the default pointer's profile while the rotator wrote it,
/// naming a credit login a running session keeps from a swap. A recipe launch
/// takes it, though it skips a pointer a person set. The run's usage-limit
/// wait keeps watching `~/.claude` (`supervise_gate::default_profile`), so the
/// rotator's next move ends it and the retry resolves the launch again.
///
/// The pointer is read once, here: the launch resolves this name and never
/// reads the pointer a second time, so a pointer a person writes in between
/// is not taken for the rotator's.
///
/// A launch that inherits a `CLAUDE_CONFIG_DIR` a person or a pinned launch
/// set keeps that folder, inside a recipe run or not: the pointer is taken
/// only with no such folder, with one naming `$HOME/.claude`
/// ([`is_home_config_dir`], the rule the usage-limit wait follows), or with
/// one a launch on the pointer set ([`CREDIT_POINTER_DIR_ENV`]). A profile
/// store that cannot be opened is said in one line on stderr.
#[cfg(unix)]
fn rotator_credit_pointer(home: Option<&std::path::Path>) -> CreditPointer {
    let own_dir = own_config_dir(home);
    // Inside a recipe run a launch with a folder of its own never reads the pointer.
    if own_dir && !uses_default_launch_profile() {
        return CreditPointer::Absent;
    }
    let store = match ProfileStore::from_env() {
        Ok(s) => s,
        Err(e) => {
            eprintln!(
                "warning: the profile store could not be opened to read the credit pointer ({e})"
            );
            return CreditPointer::Absent;
        }
    };
    match rotate::credit_pointer::rotator_pointed(store.root()) {
        None => CreditPointer::Absent,
        Some(_) if own_dir => CreditPointer::NotTaken,
        Some(name) => CreditPointer::Taken(name),
    }
}

#[cfg(not(unix))]
fn rotator_credit_pointer(_home: Option<&std::path::Path>) -> CreditPointer {
    CreditPointer::Absent
}

/// Issue #3733: whether `config_dir` names the home configuration folder,
/// `$HOME/.claude`. The launch and the usage-limit wait both read such a
/// `CLAUDE_CONFIG_DIR` as no folder of the launch's own, so both put the
/// step on the rotator's credit pointer and book its limit on that login.
pub(crate) fn is_home_config_dir(
    config_dir: &std::path::Path,
    home: Option<&std::path::Path>,
) -> bool {
    home.is_some_and(|h| config_dir == h.join(".claude"))
}

/// Whether this launch inherits a `CLAUDE_CONFIG_DIR` of its own: set, not
/// `$HOME/.claude` and not marked as the rotator's credit pointer.
fn own_config_dir(home: Option<&std::path::Path>) -> bool {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .is_some_and(|d| !is_home_config_dir(std::path::Path::new(&d), home))
        && !inherited_config_dir_from_credit_pointer()
}

/// Issue #3733: the checks a launch on the rotator's credit pointer passes
/// before it starts: the folder resolves, the profile-kind check and the
/// auto-switch lease check. The usage-limit wait asks the same question
/// (`Watch::credit_pointer`), so a step these refuse runs with no profile
/// and its limit is booked as the launch ran it.
pub(crate) fn credit_pointer_checks(
    store: &ProfileStore,
    name: &ProfileName,
    home: Option<&std::path::Path>,
) -> Result<PathBuf, ProfileError> {
    let dir = store.resolve(name)?;
    #[cfg(unix)]
    kind_guard(store, name, home, false)?;
    #[cfg(not(unix))]
    let _ = home;
    auto_switch::guard(store, name, auto_switch::Action::Launch { join: false })?;
    Ok(dir)
}

/// Issue #3733: takes the rotator's credit pointer folder back off a
/// command built with it, leaving the child the `CLAUDE_CONFIG_DIR` it would
/// have inherited with no profile: an unmarked one stays, a marked one goes.
pub(crate) fn drop_credit_pointer_dir(cmd: &mut std::process::Command) {
    cmd.env_remove(CREDIT_POINTER_DIR_ENV);
    match std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty()) {
        Some(dir) if !inherited_config_dir_from_credit_pointer() => {
            cmd.env("CLAUDE_CONFIG_DIR", dir);
        }
        _ => {
            cmd.env_remove("CLAUDE_CONFIG_DIR");
        }
    }
}

/// The one line said when a check refuses the rotator's credit pointer.
pub(crate) fn credit_pointer_refused_note(name: &str, e: &dyn std::fmt::Display) -> String {
    format!(
        "warning: the rotator's credit pointer names profile '{name}', which a check refused ({e}); \
         launching without a profile"
    )
}

/// Issue #3733: set on a launch whose `CLAUDE_CONFIG_DIR` is the folder of
/// the rotator's credit pointer, to that folder. Such a launch is not pinned
/// for its descendants (`AMPLIHACK_CLAUDE_PROFILE` is not set), since the
/// pointer is temporary (#3406). A descendant launch that inherits a
/// `CLAUDE_CONFIG_DIR` equal to this value resolves its profile again and
/// drops the inherited folder when it resolves none, so once the rotator
/// clears the pointer, nested launches go back to `~/.claude`.
pub const CREDIT_POINTER_DIR_ENV: &str = "AMPLIHACK_CREDIT_POINTER_DIR";

/// The login folder a launch applies, from [`launch_profile_dir`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchDir {
    /// Exported to the child as `CLAUDE_CONFIG_DIR`.
    pub dir: PathBuf,
    /// The folder came from the rotator's credit pointer (issue #3733). The
    /// command builder then does not pin it for descendants, and marks it
    /// with [`CREDIT_POINTER_DIR_ENV`] instead.
    pub from_credit_pointer: bool,
}

impl LaunchDir {
    /// A folder the launch chose itself (`--profile`, an inherited profile,
    /// a pointer a person set, or `profile run`): pinned for descendants.
    pub fn pinned(dir: PathBuf) -> Self {
        Self {
            dir,
            from_credit_pointer: false,
        }
    }
}

/// Whether the inherited `CLAUDE_CONFIG_DIR` was set by a launch on the
/// rotator's credit pointer ([`CREDIT_POINTER_DIR_ENV`]), not by a person or
/// a pinned profile.
pub(crate) fn inherited_config_dir_from_credit_pointer() -> bool {
    let dir = std::env::var_os("CLAUDE_CONFIG_DIR").filter(|v| !v.is_empty());
    dir.is_some() && dir == std::env::var_os(CREDIT_POINTER_DIR_ENV)
}

/// Profile directory for `launch`/`claude`: `--profile`, then an inherited
/// `AMPLIHACK_CLAUDE_PROFILE`, then the default pointer outside recipe runs
/// (inside one, only the rotator's credit pointer, issue #3733).
/// Docker and auto launches refuse a non-empty inherited value and skip the
/// pointer.
pub fn launch_profile_dir(
    flag: Option<&str>,
    docker: bool,
    auto: bool,
) -> Result<Option<LaunchDir>> {
    let inherited = std::env::var_os(PROFILE_ENV).filter(|v| !v.is_empty());
    let home = usage_cmd::home_dir();
    let credit = match (flag.is_none() && inherited.is_none())
        .then(|| rotator_credit_pointer(home.as_deref()))
    {
        Some(CreditPointer::NotTaken) => return Ok(None),
        Some(CreditPointer::Taken(name)) => Some(name),
        Some(CreditPointer::Absent) | None => None,
    };
    if flag.is_none() && inherited.is_none() && credit.is_none() && !uses_default_launch_profile() {
        return Ok(None);
    }
    let from_credit = credit.as_ref().map(|n| n.as_str().to_string());
    let docker_env = !docker && docker_env_active();
    let dir = launch_profile_dir_from(
        flag,
        inherited.as_deref(),
        (docker, docker_env, auto),
        home.as_deref(),
        ProfileStore::from_env,
        credit,
    );
    let dir = match (dir, from_credit.as_deref()) {
        // A check refused the rotator's pointer: the launch runs as if
        // there were none.
        (Err(e), Some(name)) => {
            eprintln!("{}", credit_pointer_refused_note(name, &e));
            return Ok(None);
        }
        (dir, _) => dir.map_err(with_hint)?,
    };
    Ok(dir.map(|dir| LaunchDir {
        dir,
        from_credit_pointer: from_credit.is_some(),
    }))
}

/// `launch_profile_dir` with the environment passed in, so tests do not depend
/// on the caller's environment. `open_store` is only called when a profile may
/// be applied. `home` is `$HOME`, for finding the rotator's live profile.
#[cfg(test)]
fn launch_profile_dir_with(
    flag: Option<&str>,
    inherited: Option<&OsStr>,
    docker: bool,
    docker_env: bool,
    auto: bool,
    home: Option<&std::path::Path>,
    open_store: impl FnOnce() -> Result<ProfileStore, ProfileError>,
) -> Result<Option<PathBuf>, ProfileError> {
    launch_profile_dir_from(
        flag,
        inherited,
        (docker, docker_env, auto),
        home,
        open_store,
        None,
    )
}

/// [`launch_profile_dir_with`], given the rotator's credit pointer when the
/// caller already read it ([`rotator_credit_pointer`]). With `credit` set,
/// that name is the pointer and the pointer is not read again.
fn launch_profile_dir_from(
    flag: Option<&str>,
    inherited: Option<&OsStr>,
    (docker, docker_env, auto): (bool, bool, bool),
    home: Option<&std::path::Path>,
    open_store: impl FnOnce() -> Result<ProfileStore, ProfileError>,
    credit: Option<ProfileName>,
) -> Result<Option<PathBuf>, ProfileError> {
    validate_launch_flags(flag, docker, docker_env, auto)?;
    // An explicit flag never reads the inherited value.
    let inherited = inherited.filter(|v| flag.is_none() && !v.is_empty());
    // An inherited profile cannot be applied in Docker or with --auto. Refuse
    // rather than run on the default account, before the value is parsed or
    // the store is opened.
    if let Some(raw) = inherited
        && let Some(mode) = unsupported_mode(docker, docker_env, auto)
    {
        return Err(inherited_error(&raw.to_string_lossy(), mode));
    }
    if docker || auto {
        return Ok(None);
    }
    let inherited = inherited
        .map(|v| {
            v.to_str().ok_or_else(|| {
                let lossy = v.to_string_lossy();
                inherited_error(&lossy, ProfileError::InvalidName(lossy.to_string()))
            })
        })
        .transpose()?;
    let store = open_store()?;
    let credit = credit.filter(|_| flag.is_none() && inherited.is_none());
    let from_credit = credit.is_some();
    let resolved = match credit {
        Some(name) => {
            let dir = store.resolve(&name)?;
            Some((name, dir))
        }
        None => resolve_launch_profile(&store, flag, inherited)?,
    };
    if docker_env && let Some((name, _)) = &resolved {
        eprintln!("warning: default profile '{name}' is not applied in Docker (env-activated)");
        return Ok(None);
    }
    let Some((name, dir)) = resolved else {
        return Ok(None);
    };
    // The rotator's live profile has its login in `~/.claude`, not in its
    // directory: launch with no profile, as Claude then uses `~/.claude`.
    // Only a directory without its own login can be live, so one lstat
    // skips reading the ledgers and every profile's `.claude.json` on the
    // usual launch.
    if default_live::could_be_live(&store, &name) {
        let (live, warning) = default_live::detect(&store, home);
        if let Some(w) = warning {
            eprintln!("{w}");
        }
        if live.is_some_and(|l| l.name == name) {
            eprintln!("{}", live_launch_note(name.as_str()));
            return Ok(None);
        }
    }
    if from_credit {
        LAUNCH_MAY_JOIN.store(false, std::sync::atomic::Ordering::Relaxed);
        return credit_pointer_checks(&store, &name, home).map(Some);
    }
    // Auto-switch (#1569): only an inherited profile is ever redirected or
    // allowed to join a hosted session; a flag or the pointer never is.
    let is_inherited = flag.is_none() && inherited.is_some();
    if is_inherited && let Some(c) = auto_switch::substitute_nested(&store, &name) {
        let dir = store.resolve(&c)?;
        auto_switch::guard(&store, &c, auto_switch::Action::Launch { join: false })?;
        return Ok(Some(dir));
    }
    // Issue #1700: a subscription profile with no login of its own would
    // run on the Claude Platform API key.
    #[cfg(unix)]
    kind_guard(&store, &name, home, false)?;
    let join = is_inherited && auto_switch::inside_session(&dir);
    LAUNCH_MAY_JOIN.store(is_inherited, std::sync::atomic::Ordering::Relaxed);
    auto_switch::guard(&store, &name, auto_switch::Action::Launch { join })?;
    Ok(Some(dir))
}
