//! Issue #3157, ruling B of round 11: the shared folder read again after a
//! cycle's usage reads, before its live step and its confirming read. Wired
//! from `shared_live.rs`, for its line budget.

use super::{AGAIN, read};
use crate::commands::profile::ProfileError;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_with};

/// Ruling B of round 11: after the cycle's usage reads, the folder is read
/// again. When the set of logins live elsewhere changed, the cycle decides
/// again on the readings it has, with the new set, so a login another
/// rotator took during those reads ranks as live elsewhere before the swap.
/// Unchanged when off or unchanged. It runs before the live step
/// (`fresh::live::step`), so a stay that step makes, for a live login kept
/// after a failed live read, is never decided away here.
pub fn read_again(ctx: &Ctx, snap: &Snap, mut m: Measurement) -> Result<Measurement, ProfileError> {
    if ctx.settings.shared_live.dir().is_none() {
        return Ok(m);
    }
    let now = read(ctx);
    if now == m.seen.extra.live_elsewhere {
        return Ok(m);
    }
    // A stub that built the measurement by hand kept no probes.
    let Some((live, probes)) = m.probed.clone() else {
        return Ok(m);
    };
    let mut extra = m.seen.extra.clone();
    extra.live_elsewhere = now;
    let mut again = decide_with(ctx, snap, live, probes, m.measured_at, &extra)?;
    debug_assert_eq!(again.failed, m.failed, "the live probe is counted once");
    again.fresh_lines = std::mem::take(&mut m.fresh_lines);
    again.fresh_lines.push(AGAIN.to_string());
    Ok(again)
}
