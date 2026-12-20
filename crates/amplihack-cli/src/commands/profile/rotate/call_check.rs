//! Issue #3627: the accepted-call check, one short call on a credit login
//! before the cycle moves to it (`credit_entry`), and, issue #3997, on the
//! API-key profile before a move onto it.
//!
//! The cycle's probe of a credit login reads its windows and its spend state
//! only: it cannot tell a login that accepts calls from one that declines
//! every call. So, before a move onto a credit login, the cycle makes one
//! call on it ([`check`], `usage_cmd::call_accepted`): one `claude -p` run
//! with a fixed one-word prompt under that login, through the probe's own
//! spawn and deadline. A declined call is not expected to be billed; an
//! accepted one is billed once, a few tokens. No timer, interval or retry is
//! added: the check runs inside the cycle the rotator already runs, at most
//! once per login and cycle. A read-only cycle (`--dry-run`) makes no call.
//! Tests install a stub (`Ctx::call_check`).

use super::super::cycle::Ctx;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{self, CallAnswer, CallVia};
use std::time::Duration;

/// The accepted-call check: what one call on the login showed (issue
/// #3627: accepted, a spend limit, or declined).
/// `key` says the login is the API-key profile (issue #3997): the call is
/// then made on the key in `~/.claude.json` or `~/.claude/settings.json`
/// that a move would make live (`usage_cmd::CallVia::HomeKey`), not on the
/// profile's own files, where a key never reaches plain `claude`
/// (`key_check`). Otherwise it is made with the profile's own directory. The
/// call runs for `timeout` at most: the probe timeout
/// (`measure::timeout_quiet`), or less when the caller has less time left.
pub(in crate::commands::profile::rotate) type CallCheckFn =
    fn(&Ctx, &ProfileName, bool, Duration) -> CallAnswer;

/// The production check: one short `claude -p` call under `name`'s login,
/// ended at `timeout`.
pub(in crate::commands::profile::rotate) fn check(
    ctx: &Ctx,
    name: &ProfileName,
    key: bool,
    timeout: Duration,
) -> CallAnswer {
    usage_cmd::call_accepted(&ctx.store, name, via(key), None, timeout)
}

/// The files a call of the cycle's checks before a move runs with: the home
/// key for the API-key profile, else the profile's own directory. The move's
/// target is never the login live in `~/.claude`.
pub(in crate::commands::profile::rotate) fn via(key: bool) -> CallVia {
    if key {
        CallVia::HomeKey
    } else {
        CallVia::Profile
    }
}
