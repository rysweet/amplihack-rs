//! Issue #3812: the target's sign-in end, read by `profile switch` before
//! it takes the rotate state lock, and the log line for an end not read.

use super::super::cycle::Ctx;
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::sign_in_end::{self as end_read, Cause, Claude, Place, Reader};

/// Issue #3812: `name`'s sign-in end, read before the lock through the
/// rotator's reader and cache. A cache hit runs nothing. Nothing is read
/// in a cache-only or read-only context, nor for an API-key profile, nor
/// when the ledger names `name` as the live login: a switch to the live
/// login moves nothing and refuses only an ended login the prelude found,
/// so its end would decide nothing. The ledger is read without the lock,
/// so it only skips a read and decides nothing. Otherwise the login in the
/// profile folder is read. The
/// lines are for the switch's log: a read that gave no end (with its
/// cause, so "not checked" is told apart from "checked, not passed") and
/// the cache's save failure.
pub(super) fn read_end(ctx: &Ctx, name: &ProfileName) -> (Option<i64>, Vec<String>) {
    if ctx.sign_in_claude == Claude::CacheOnly || ctx.read_only {
        return (None, Vec::new());
    }
    // An API-key profile has no sign-in end; the rotator never reads one
    // (issue #3750), so neither does the switch, and it logs nothing. This
    // comes before the login-file check: an API-key profile often has no
    // login file at all (an `api-key` override or an API-key setting), and
    // "end not checked" would be a false warning for it.
    if kind::kind_of(&ctx.store, name, &ctx.home) == Kind::Platform {
        return (None, Vec::new());
    }
    if is_live(ctx, name) {
        return (None, Vec::new());
    }
    let place = Place::Parked;
    // With no login file `claude` never runs, so the line says that and
    // not that `claude` answered without an end.
    if !end_read::login_file(&ctx.store, &ctx.home, name, place).is_file() {
        return (None, vec![unread_line(name, Some(NO_LOGIN_FILE))]);
    }
    let claude = ctx.sign_in_claude.clone();
    let mut reader = Reader::new(&ctx.store, &ctx.home, claude, end_read::timeout());
    let read = reader.end(name, place);
    let mut lines = Vec::new();
    if read.end.is_none() {
        lines.push(unread_line(name, read.cause.map(Cause::text)));
    }
    lines.extend(reader.save().err());
    (read.end, lines)
}

/// Whether the ledger names `name` as the live login. An unreadable
/// ledger names none, so the parked login is read.
fn is_live(ctx: &Ctx, name: &ProfileName) -> bool {
    let live = ctx.rs.load_ledger().ok().flatten().and_then(|l| l.live);
    live.as_deref() == Some(name.as_str())
}

/// The cause shown when the target has no login file to read.
pub(in crate::commands::profile::rotate) const NO_LOGIN_FILE: &str = "no login file";

/// The line for a sign-in end the switch could not read: the switch goes
/// on without the end check, and says so. With no cause (a kept result
/// that recorded none, or a login file removed while it was read) the line
/// claims no answer from `claude`.
pub(in crate::commands::profile::rotate) fn unread_line(
    name: &ProfileName,
    cause: Option<&str>,
) -> String {
    format!(
        "switch {name}: sign-in end not read: {}; the end was not checked",
        cause.unwrap_or("no end and no cause known")
    )
}
