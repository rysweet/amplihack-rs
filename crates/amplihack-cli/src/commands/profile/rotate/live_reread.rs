//! The one direct re-read of the live login the freshness step may make
//! each cycle ([`reread_live`]), moved here from `live_fresh.rs` unchanged
//! to keep that file within the line budget.

use super::super::super::cycle::Ctx;
use super::super::super::decide::{Probed, Reading};
use super::super::super::fresh_msg;
use super::super::super::measure;
use super::super::super::observe::{Measurement, Snap};
use super::{old_text, stored};
use crate::commands::profile::name::ProfileName;

/// The outcome of [`reread_live`].
pub(super) enum Reread {
    /// No read may be made: no hook, or `rotate stop`.
    Skipped,
    /// A read was made and failed, or is older than the cycle may use, by
    /// its time or, for a text answer, by its figures (issue #3431).
    Failed,
    /// Issue #4155: the fallback after a 429 had only old or repeated figures.
    Refused(Probed),
    /// A fresh direct reading.
    Fresh(Probed),
}

/// One direct re-read of the live login `name` in `~/.claude`, by
/// `ctx.reread_live` (never the profile directory's copy, and never a token
/// refresh), after the [`fresh_msg::STALE_LIVE`] line, timed at `t`; or,
/// issue #3702, its stored direct reading when newer than the measured one
/// (`stored::newer_direct`). [`Reread::Skipped`] when no read may be made,
/// or, after a [`fresh_msg::failed`] line, [`Reread::Failed`] when the read
/// failed or is too old. Issue #3458: the read is dated when it completes,
/// after `t`, so the future bound is the clock after the read.
pub(super) fn reread_live(
    ctx: &Ctx,
    snap: &Snap,
    name: &ProfileName,
    t: i64,
    interval: i64,
    m: &mut Measurement,
) -> Reread {
    let Some(reread) = ctx.reread_live else {
        return Reread::Skipped;
    };
    if ctx.stopping() {
        return Reread::Skipped;
    }
    m.fresh_lines.push(fresh_msg::STALE_LIVE.to_string());
    let (mut p, mut label, source) = match stored::newer_direct(ctx, name, m, t, interval) {
        Some(p) => (p, None, fresh_msg::Source::Stored),
        None => {
            let (p, label) = reread(ctx, name, measure::timeout_quiet());
            (p, label, fresh_msg::Source::Direct)
        }
    };
    m.fresh_lines.push(fresh_msg::answered(
        name,
        source,
        &p.for_models(ctx.settings.models),
    ));
    let after = (ctx.now)().max(t);
    let refused = old_text::resolve(ctx, snap, after, &mut p, &mut label);
    m.seen.extra.live_label = label;
    if refused {
        m.fresh_lines.push(fresh_msg::failed(name));
        return Reread::Refused(p);
    }
    let failed = p.reading == Reading::Failed || p.unknown || p.still_running || p.carried;
    // The re-read has just run, so a missing observation time means now.
    let at = p.observed_at.unwrap_or(after);
    let older = ctx
        .live_series
        .last_for(name)
        .is_some_and(|last| at < last.at || old_text::below_last(&last, &p, after));
    if failed || at < t.saturating_sub(interval) || at > after || older {
        m.fresh_lines.push(fresh_msg::failed(name));
        return Reread::Failed;
    }
    // A re-read is a direct read made in this cycle.
    p.observed_at = Some(at);
    p.carried = false;
    p.passive = false;
    if let Some((old, _)) = &m.probed {
        super::super::super::observe::model_evidence::reread(ctx, name, old, &mut p, m, after);
    }
    Reread::Fresh(p)
}
