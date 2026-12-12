//! Issue #3790: what `profile switch NAME` does with NAME's sign-in end
//! time (`profile::sign_in_end`), as the cache holds it.
//!
//! - An end time that has passed: the switch goes ahead only when the login
//!   answers. A usage-history reading of it taken after the end time
//!   answers. With none, the switch makes one usage probe of it before it
//!   takes the rotate state lock, the probe a cycle makes of a candidate. A
//!   reading (`Reading::Measured`) or a reached limit
//!   (`Reading::Exhausted`) answers. A failed probe ends the switch with an
//!   error and the reason, and nothing is written.
//! - An end time ahead and within `--sign-in-end-margin`: the rotator does
//!   not choose the login (`Skip::SignInEnd`), but a person asked for it.
//!   The switch goes ahead, and once the swap has succeeded it writes a
//!   warning to the rotate log and to stderr ([`warn`]). A switch that ends
//!   with an error after [`judge`] writes no warning.
//! - Any other end time, or none known, changes nothing.

use super::super::cycle::Ctx;
use super::super::decide::last_good::last_good;
use super::super::decide::{Probed, Reading};
use super::super::identify::Skip;
use super::super::log::Sink;
use super::super::measure::{self, Live};
use super::super::observe::Snap;
use super::super::sign_in_end::cached;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::run::resolve_claude_binary;
use crate::commands::profile::sign_in_end::{Place, utc};

/// The usage probe of one parked login; tests set a stand-in.
pub(in crate::commands::profile::rotate) type SwitchProbeFn = fn(&Ctx, &ProfileName) -> Probed;

/// The start of the warning line, for readers of the rotate log.
pub(in crate::commands::profile::rotate) const WARNED: &str = "sign-in end warning:";

/// What the switch learnt, before the lock, of a login past its end time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::commands::profile::rotate) enum Answer {
    /// No end time that has passed is cached, so nothing was asked.
    NotAsked,
    /// The login answered after the end time `end`.
    Answered(i64),
    /// The login's probe failed after the end time `end`.
    Silent(i64),
}

/// The default probe: the one a cycle makes of a candidate. A `claude`
/// that cannot be found is a failed probe.
fn host_probe(ctx: &Ctx, name: &ProfileName) -> Probed {
    let Ok(binary) = resolve_claude_binary() else {
        return Probed::failed();
    };
    let one = std::slice::from_ref(name);
    let (_, mut probed) = measure::measure(&ctx.store, &binary, Live::Done, one, (ctx.now)());
    probed.pop().map_or_else(Probed::failed, |(_, p)| p)
}

/// Asks, with the lock not yet held, whether `name` answers when the cache
/// holds an end time for it that has passed. A usage-history reading
/// taken after the end time answers without a probe.
pub(in crate::commands::profile::rotate) fn ask(ctx: &Ctx, name: &ProfileName) -> Answer {
    let now = (ctx.now)();
    let logins = [(name.clone(), Place::Parked)];
    let Some(&end) = cached(ctx, &logins).get(name.as_str()) else {
        return Answer::NotAsked;
    };
    if end > now {
        return Answer::NotAsked;
    }
    let seen = last_good(ctx.store.root(), std::slice::from_ref(name), now)
        .remove(name)
        .is_some_and(|g| g.observed_at.unwrap_or(g.at) > end);
    if seen {
        return Answer::Answered(end);
    }
    let probe = ctx.switch_probe.unwrap_or(host_probe);
    match probe(ctx, name).reading {
        Reading::Measured { .. } | Reading::Exhausted { .. } => Answer::Answered(end),
        Reading::Failed => Answer::Silent(end),
    }
}

/// Under the lock, what the switch does with `name`'s end time in `snap`:
/// `Err` with the reason for a passed end that did not answer, or one
/// that passed after [`ask`] ran. For an end ahead within the margin it
/// puts `name` back among `snap`'s candidates, as the snapshot had it
/// before `sign_in_end::leave_out`, so the candidate check and the swap's
/// own checks judge it as any other candidate, and returns the warning
/// line. Nothing is written here: the caller passes the line to [`warn`]
/// only after the swap has succeeded.
pub(in crate::commands::profile::rotate) fn judge(
    ctx: &Ctx,
    snap: &mut Snap,
    name: &ProfileName,
    answer: Answer,
) -> Result<Option<String>, String> {
    let now = (ctx.now)();
    let Some(&end) = snap.sign_in_ends.get(name.as_str()) else {
        return Ok(None);
    };
    let when = utc(Some(end));
    if end <= now {
        return match answer {
            Answer::Answered(e) if e == end => {
                // An explicit switch may override the automatic margin only
                // after its existing post-end usage proof succeeds.
                restore(snap, name);
                Ok(None)
            }
            Answer::Silent(e) if e == end => Err(format!(
                "profile {name} is not a rotate candidate (sign-in end): its sign-in ended at \
                 {when} and its login did not answer a usage probe; sign in to it again"
            )),
            _ => Err(format!(
                "profile {name} is not a rotate candidate (sign-in end): its sign-in ended at \
                 {when} while the switch ran; run the switch again"
            )),
        };
    }
    if !restore(snap, name) {
        return Ok(None);
    }
    Ok(Some(format!(
        "{WARNED} profile {name} sign-in ends at {when}, within --sign-in-end-margin; \
         switched as asked; sign in to it again soon"
    )))
}

/// Undo only the margin filter for the named, explicitly requested login.
fn restore(snap: &mut Snap, name: &ProfileName) -> bool {
    let before = snap.skips.len();
    snap.skips
        .retain(|(n, s)| !(n == name && *s == Skip::SignInEnd));
    if snap.skips.len() == before {
        return false;
    }
    snap.candidates.push(name.clone());
    true
}

/// Writes the warning [`judge`] returned to the rotate log and to stderr.
/// Called only once the swap has succeeded, so the line never records a
/// switch that did not happen.
pub(in crate::commands::profile::rotate) fn warn(ctx: &Ctx, out: &mut Sink, line: &str) {
    out.emit((ctx.now)(), line);
    eprintln!("warning: {}", line.trim_start_matches(WARNED).trim_start());
}
