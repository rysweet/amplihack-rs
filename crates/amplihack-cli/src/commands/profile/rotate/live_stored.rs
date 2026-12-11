//! Issue #3702: the live re-read takes the rotator's own stored direct
//! reading (issue #3486) in place of a request, when that reading is newer
//! than the one the cycle measured. Every other reader of the live login
//! takes a stored reading first; the re-read ran with stored readings off,
//! so it was the one extra request on the live login in each cycle, and a
//! request on a login near its limit is what draws a 429.
//!
//! A held 429 needs nothing here: the direct read declines locally under a
//! saved retry deadline and sends nothing (issue #3728), and the re-read
//! reports that 429 as its label. Read-only: nothing here takes a lock,
//! makes a request or writes.

use super::super::super::cycle::Ctx;
use super::super::super::decide::Probed;
use super::super::super::observe::Measurement;
use super::read_at;
use super::series::stale_at;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_passive;

/// The stored direct reading of the live login `name`, as a reading of this
/// cycle, when it was taken after the live reading `m` measured, and is not
/// stale at `t` by one `interval`. `None` otherwise, and the
/// re-read then reads as before.
pub(super) fn newer_direct(
    ctx: &Ctx,
    name: &ProfileName,
    m: &Measurement,
    t: i64,
    interval: i64,
) -> Option<Probed> {
    let max_age = u64::try_from(interval).ok()?;
    let report = usage_passive::fresh_direct(ctx.store.root(), name, max_age, t)?;
    let at = report.observed_at?;
    let measured = m
        .probed
        .as_ref()
        .and_then(|(p, _)| read_at(p, m.measured_at));
    if stale_at(at, t, interval) || measured.is_some_and(|m| at <= m) {
        return None;
    }
    let mut p = Probed::from_report(&report);
    // A direct read: never judged as a stale cached one (issue #1970).
    p.passive = false;
    p.carried = false;
    p.observed_at = Some(at);
    Some(p)
}
