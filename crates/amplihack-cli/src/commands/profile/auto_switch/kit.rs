//! What `profile rotate` (issue #1592) reuses from auto-switch: the state
//! lock, the toggle, the liveness scan, the file helpers, the login-move
//! primitives, auto-switch recovery, the no-capacity file writer and the
//! usage readings.
//! Re-exports only.

pub use super::candidate::adjusted;
pub use super::capacity::{Rotated, refresh_from_rotation as capacity_from_rotation};
pub use super::config::{Source, effective};
pub use super::fsx::{
    check_root_private, dir_writable_by_others, ensure_private_dir, euid, exists, fsync_dir,
    movable_login, now, read_bounded_nofollow, same_private_bytes, writable_by_others,
    write_atomic_keep_mode, write_private_atomic,
};
pub use super::liveness::{Counter, Liveness, scan_system};
#[cfg(test)]
pub use super::mv::{FakeExchange, HostExchange};
pub use super::mv::{
    LoginExchange, MoveError, REFRESH_LOCK, abort_point, exchange_logins, host_exchange,
    move_login, release_refresh_lock_at, take_refresh_lock_at,
};
pub use super::state::{
    CLAUDE_JSON, CREDS, DIR as STATE_DIR, HOME_USAGE, Ledger, Lock, MAX_CLAUDE_JSON, State, USAGE,
    parked_login, parse_position,
};
pub use super::swap::{
    account, guard_held, read_claude_json, recover as recover_auto_switch, same_version,
};
#[cfg(test)]
pub use super::usage::ModelWeek;
pub use super::usage::ReadingSource;
// Issue #3981: the stored readings the pin gate and the auto-switch readers
// read for a full window (`rotate::step_block::full_reading`).
pub use super::usage::{Reading, Window, plausible};
