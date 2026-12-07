//! Issue #3691: the confirming read of a target whose measurement read is
//! still running. A read still running when the measurement stopped waiting
//! is not a failed read: the gate joins it. When `ctx.in_flight` holds that
//! login's read, the gate blocks until that read ends
//! (`InFlight::wait_key`, an event on the reads' channel, with no timer of
//! its own) and confirms on its result in the same cycle. The read's own
//! deadline bounds the wait. Results of other reads that end meanwhile are
//! kept for the next cycle's `collect`. When nothing is in flight for it
//! (the read was dropped, or ended and was taken), the gate reads the
//! target again as for any other confirmation. Either way it is the
//! target's one confirmation.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::measure::{self, Key, ProbeLabel};
use crate::commands::profile::usage_cmd::Probe;
use std::sync::PoisonError;
use std::time::Duration;

/// The confirming read of `to`, whose probe in this cycle was `old`, within
/// `left`: the result of its read still in flight when `old` is still
/// running and one is, else `ctx.reread`.
pub(in crate::commands::profile::rotate) fn read(
    ctx: &Ctx,
    to: &ProfileName,
    old: &Probed,
    left: Duration,
) -> (Probed, Option<ProbeLabel>) {
    if old.still_running
        && let Some(p) = joined(ctx, to)
    {
        return (measure::reading(to.as_str(), &p), measure::label_of(&p));
    }
    match ctx.reread {
        Some(reread) => reread(ctx, to, left),
        None => (Probed::failed(), None),
    }
}

/// The result of `to`'s candidate read in flight, once it ends; `None` when
/// none is in flight or it ended without a result.
fn joined(ctx: &Ctx, to: &ProfileName) -> Option<Probe> {
    let mut fl = ctx
        .in_flight
        .as_ref()?
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let key = fl.running_key(|k| matches!(k, Key::Candidate(n, _) if *n == *to))?;
    fl.wait_key(&key)
}
