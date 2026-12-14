//! Issue #3812: the target's sign-in end, read by `profile switch` before
//! it takes the rotate state lock, and the log line for an end not read.

use super::super::cycle::Ctx;
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::sign_in_end::{
    self as end_read, Cause, Claude, Marker, Place, Reader,
};
use crate::commands::profile::usage_cmd;
use std::path::PathBuf;

/// What the read before the lock gave: the end with the marker of the login
/// file taken before the read, the lines for an end not read, and the
/// cache's save failure. The save failure is kept apart: the read ran and
/// the cache was not written whatever the locked snapshot finds, so it is
/// logged even when the unread-end lines are dropped for a live target.
#[derive(Default)]
pub(super) struct EndRead {
    end: Option<(i64, Marker, PathBuf)>,
    pub(super) lines: Vec<String>,
    pub(super) save_failure: Option<String>,
}

impl EndRead {
    fn lines(lines: Vec<String>) -> Self {
        Self {
            lines,
            ..Self::default()
        }
    }

    /// The end read, when the login file is still the one that was read.
    /// Call it under the lock. `Err` carries the line for an end dropped
    /// because the file was replaced after the read began.
    pub(super) fn current(&self, name: &ProfileName) -> Result<Option<i64>, String> {
        let Some((end, marker, path)) = &self.end else {
            return Ok(None);
        };
        if Marker::of(path).as_ref() == Some(marker) {
            Ok(Some(*end))
        } else {
            Err(unread_line(name, Some(REPLACED)))
        }
    }
}

/// Issue #3812: `name`'s sign-in end, read before the lock through the
/// rotator's reader and cache. A cache hit runs nothing, and that includes
/// a kept failed read: `claude` runs only when the cache holds neither an
/// end nor a kept failure for the login file as it is now. Nothing is read
/// in a cache-only or read-only context, for a login in the auto-switch
/// exclude list or when that list cannot be read (as `profile rotate
/// status` and `profile usage` do), for an API-key profile, or when the
/// ledger names `name` as the live login: a switch to the live login moves
/// nothing and refuses only an ended login the prelude found, so its end
/// would decide nothing. The ledger is read without the lock, so it only
/// skips a read and decides nothing. Otherwise the login in the profile
/// folder is read. The lines are for the switch's log: a read that gave no
/// end (with its cause, so "not checked" is told apart from "checked, not
/// passed") and the cache's save failure.
pub(super) fn read_end(ctx: &Ctx, name: &ProfileName) -> EndRead {
    if ctx.sign_in_claude == Claude::CacheOnly || ctx.read_only {
        return EndRead::default();
    }
    // A renewal from this machine can sign out another machine that shares
    // an excluded login, so no command starts `claude` for one. An
    // unreadable list excludes every profile. The switch to an excluded
    // login is refused later, so nothing is logged here.
    match usage_cmd::exclude_list(ctx.store.root(), |_| {}) {
        Ok(list) if !list.contains(name) => {}
        _ => return EndRead::default(),
    }
    // An API-key profile has no sign-in end; the rotator never reads one
    // (issue #3750), so neither does the switch, and it logs nothing. This
    // comes before the login-file check: an API-key profile often has no
    // login file at all (an `api-key` override or an API-key setting), and
    // "end not checked" would be a false warning for it.
    if kind::kind_of(&ctx.store, name, &ctx.home) == Kind::Platform {
        return EndRead::default();
    }
    if is_live(ctx, name) {
        return EndRead::default();
    }
    let place = Place::Parked;
    let path = end_read::login_file(&ctx.store, &ctx.home, name, place);
    // With no login file `claude` never runs, so the line says that and
    // not that `claude` answered without an end.
    let Some(marker) = Marker::of(&path) else {
        return EndRead::lines(vec![unread_line(name, Some(NO_LOGIN_FILE))]);
    };
    let claude = ctx.sign_in_claude.clone();
    let mut reader = Reader::new(&ctx.store, &ctx.home, claude, end_read::timeout());
    let read = reader.end(name, place);
    let mut lines = Vec::new();
    if read.end.is_none() {
        // The result is kept, so a later switch does not read it again.
        lines.push(kept_line(name, read.cause.map(Cause::text)));
    }
    EndRead {
        end: read.end.map(|end| (end, marker, path)),
        lines,
        save_failure: reader.save().err(),
    }
}

/// Whether the ledger names `name` as the live login. An unreadable
/// ledger names none, so the parked login is read.
fn is_live(ctx: &Ctx, name: &ProfileName) -> bool {
    let live = ctx.rs.load_ledger().ok().flatten().and_then(|l| l.live);
    live.as_deref() == Some(name.as_str())
}

/// The cause shown when the target has no login file to read.
pub(in crate::commands::profile::rotate) const NO_LOGIN_FILE: &str = "no login file";

/// The cause shown when the login file changed after the read began.
pub(in crate::commands::profile::rotate) const REPLACED: &str =
    "the login file changed after it was read";

/// The words every line for an end not read carries.
pub(in crate::commands::profile::rotate) const NOT_READ: &str = "sign-in end not read";

/// The line for a sign-in end the switch could not read: the switch goes
/// on without the end check, and says so. With no cause (a kept result
/// that recorded none, or a login file removed while it was read) the line
/// claims no answer from `claude`.
pub(in crate::commands::profile::rotate) fn unread_line(
    name: &ProfileName,
    cause: Option<&str>,
) -> String {
    format!(
        "switch {name}: {NOT_READ}: {}; the end was not checked",
        cause.unwrap_or("no end and no cause known")
    )
}

/// [`unread_line`] for a read the cache keeps: a later switch does not read
/// it again until the login file changes, so the line names the command
/// that does.
pub(in crate::commands::profile::rotate) fn kept_line(
    name: &ProfileName,
    cause: Option<&str>,
) -> String {
    format!(
        "{}; `amplihack profile usage --sign-in-ends` reads it again",
        unread_line(name, cause)
    )
}
