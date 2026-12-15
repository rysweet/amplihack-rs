//! Issues #3884 and #3916: whether amplihack adds Claude Code's account-move
//! approvals to the `.claude.json` of `$HOME` and of each profile's config
//! folder (`swap_finish::account_moves`), set by
//! `--approve-account-moves` or `AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES`.
//!
//! The flag, then its variable, then on. `0` and `off` turn the write off,
//! and `1` and `on` turn it on. An empty variable counts as unset. Any other
//! value counts as off, with one warning naming the flag or variable: a key
//! once written is never removed, so a value meant to stop the write never
//! leaves it on.
//!
//! The process that reads the environment (`rotate start`, autostart, the
//! one-shot `rotate` and `watch`) resolves the setting into `Settings`, and
//! `Settings::to_args` passes it to the background `watch` as the flag:
//! `daemon::spawn` gives that process no `AMPLIHACK_ROTATE*` variable, so
//! the process that performs the swap reads the setting, not its own
//! environment. An accepted `profile login`, `profile add` and a `profile
//! switch` that moves a login are no rotator and read the variable
//! themselves ([`from_env`]).

use super::shown;
use std::ffi::OsString;

/// `--approve-account-moves` and its variable.
pub const FLAG: (&str, &str) = (
    "--approve-account-moves",
    "AMPLIHACK_ROTATE_APPROVE_ACCOUNT_MOVES",
);

/// The flag, then its variable (an empty one counts as unset), then on.
pub(super) fn resolve(flag: Option<&str>, env: &dyn Fn(&str) -> Option<OsString>) -> bool {
    let var = env(FLAG.1).filter(|v| !v.is_empty());
    match (flag, &var) {
        (Some(raw), _) => parse(FLAG.0, raw),
        (None, Some(v)) => parse(FLAG.1, &v.to_string_lossy()),
        (None, None) => true,
    }
}

/// The variable alone, for an accepted `profile login`.
pub fn from_env(env: &dyn Fn(&str) -> Option<OsString>) -> bool {
    resolve(None, env)
}

/// `1` and `on` are on, `0` and `off` are off; any other value is off, with
/// one warning naming `name`.
fn parse(name: &str, raw: &str) -> bool {
    match raw {
        "1" | "on" => true,
        "0" | "off" => false,
        _ => {
            eprintln!(
                "warning: invalid rotate setting {name} {}: expected 0, off, 1 or on; \
                 no account-move approval is added",
                shown(raw)
            );
            false
        }
    }
}
