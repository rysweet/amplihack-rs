//! A read-only view of the Claude login rotator (`amplihack profile rotate`)
//! and the auto-switch settings, shared by the CLI and the hooks (which
//! cannot depend on the CLI).
//!
//! - [`resolve_root`], [`locate_root`]: where the profile root is (`root.rs`).
//! - [`auto_switch_on`], [`parse_toggle`]: the auto-switch toggle (`gate.rs`).
//! - [`read_cycle`]: the rotate ledger's last cycle (`ledger.rs`).
//! - [`rotator_down`], [`daemon_state`]: whether the rotator runs (`daemon.rs`).
//! - [`rotator_binary`], [`rotator_binary_in`]: whether it runs the installed
//!   binary (issue #2339).
//! - [`swap_record`]: the record the rotator writes after a swap (issue #2085).
//! - [`note_limit`]: the argv and exit statuses of `profile note-limit`
//!   (issue #3392).
//!
//! Nothing here creates, changes or locks a file.

#[cfg(unix)]
mod daemon;
mod gate;
mod ledger;
pub mod note_limit;
mod root;
pub mod swap_record;

#[cfg(unix)]
pub use daemon::{
    DaemonState, RotatorBinary, daemon_state, foreign_rotator, is_rotator, parse_pid, pid_path,
    rotator_binary, rotator_binary_in, rotator_down, rotator_down_at, running_on_host,
};
pub use gate::{
    DEFAULT_THRESHOLD, DEFAULT_TIER, EnvToggle, MAX_TIER, MAX_TOGGLE_BYTES, TOGGLE_ENV,
    TOGGLE_FILE, Toggle, ToggleFile, auto_switch_on, auto_switch_on_from, env_toggle,
    parse_overflow_entry, parse_threshold, parse_toggle, read_toggle, valid_live_name,
};
pub use ledger::{
    CycleStatus, Ledger, MAX_LEDGER_BYTES, ledger_path, parse_cycle, read_cycle, read_ledger,
};
pub use root::{
    PROFILE_ROOT_FILE, ROOT_ENV, RootError, RootSource, check_root_value, config_dir,
    home_from_env, locate_root, read_saved_root, resolve_root, resolve_root_from,
};

use std::time::Duration;

/// The limit-resume hook's lifetime cap: one week, the longest any usage
/// limit lasts. A session stopped while every login is spent waits this
/// long for a swap record (issues #1659, #2085); the deadline never resumes.
pub const MAX_WAIT: Duration = Duration::from_secs(7 * 24 * 60 * 60);

/// For a ledger without `last_cycle.measured_at` (a rotator older than
/// #1659), a cycle counts as fresh only when it was recorded more than this
/// many seconds after the wait started, so its usage probe (30 s by
/// default) began after the limit was hit. Used by the recipe-run wait.
pub const FRESH_MARGIN_SECS: i64 = 60;

/// Time the hook keeps between its own deadline (`MAX_WAIT`) and the
/// timeout Claude Code enforces, for logging and exiting (issue #2085).
pub const LIMIT_RESUME_TIMEOUT_MARGIN: Duration = Duration::from_secs(300);

/// The `timeout` registered for the `StopFailure` hook. It must exceed
/// `MAX_WAIT + LIMIT_RESUME_TIMEOUT_MARGIN`, so the hook always decides
/// before Claude Code stops it. Here rather than in the hooks crate because
/// the CLI installs the hook and does not depend on that crate.
pub const LIMIT_RESUME_TIMEOUT_SECS: u64 = 608_400;

const _: () =
    assert!(MAX_WAIT.as_secs() + LIMIT_RESUME_TIMEOUT_MARGIN.as_secs() < LIMIT_RESUME_TIMEOUT_SECS);
