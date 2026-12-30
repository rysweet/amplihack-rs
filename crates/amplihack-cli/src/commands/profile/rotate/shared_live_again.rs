//! The shared folder before confirmation and during locked revalidation.

use super::{AGAIN, read};
use crate::commands::profile::ProfileError;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::{Decision, Measured, Reason};
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_with};

/// Ruling B of round 11: after the cycle's usage reads, the live step
/// included, and before its confirming read, the folder is read again. When
/// the cycle's decision is a swap and the set of logins live elsewhere
/// changed, the cycle decides again on the readings it has, with the new
/// set, so a login another rotator took during those reads ranks as live
/// elsewhere before the swap. Any other decision is returned unchanged, as
/// the locked revalidation does (ruling 2 of round 12): a login live
/// elsewhere is never left out, so a changed set cannot make a stay or an
/// ALERT need a move, and a stay the live step made for a live login kept
/// after a failed re-read is not decided away on the figures it refused.
pub fn read_again(ctx: &Ctx, snap: &Snap, mut m: Measurement) -> Result<Measurement, ProfileError> {
    if ctx.settings.shared_live.dir().is_none() || !matches!(m.decision, Decision::Swap { .. }) {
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

/// Update the locked decision only when the target became live elsewhere.
/// Keep the target in the ranking. For an upgrade, affinity needs the
/// new record even without a confirmed alternative so it can keep the
/// current login. For other moves the original target is the fallback.
pub fn before_swap(ctx: &Ctx, m: &Measurement) -> Option<Extra> {
    let Decision::Swap { to, reason } = &m.decision else {
        return None;
    };
    ctx.settings.shared_live.dir()?;
    let now = read(ctx);
    let extra = &m.seen.extra;
    if extra.live_elsewhere.contains(to) || !now.contains(to) {
        return None;
    }
    let (_, probes) = m.probed.as_ref()?;
    let mut updated = extra.clone();
    updated.live_elsewhere = now;
    let mut alternative = false;
    for (name, p) in probes {
        if name == to {
            continue;
        }
        if extra.confirmed.contains(name)
            && !updated.live_elsewhere.contains(name)
            && Measured::new(name.clone(), &p.for_models(ctx.settings.models))
                .with_room(&ctx.settings)
        {
            alternative = true;
        } else {
            updated.rejected.insert(name.clone());
        }
    }
    (alternative || *reason == Reason::Upgrade).then_some(updated)
}
