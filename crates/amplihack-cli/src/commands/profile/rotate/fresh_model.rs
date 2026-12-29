//! Issue #4026: a swap target is read for the models this host's sessions
//! use (`--models`) before it is taken. The usage endpoint gives no model's
//! week, so a target whose figure for them was not read in this cycle is
//! read once by the `/usage` text, within what is left of the gate's one
//! time limit. The decision is then made again on what the read gave, so
//! another login is taken if it now has more room, and a spent week rejects
//! the target.
//!
//! A read that shows no named model, or that fails, puts the target after
//! the logins with a figure and room for this cycle
//! (`Extra::model_unread`), with a line that says so. It can still be taken
//! when no such login is left: a text form that does not answer must not
//! stop every move, and the call naming the model (`model_entry`) still
//! follows. Issue #4035: not when the live login is left only because its
//! week can have reached `--week-at` and so can the target's: the two would
//! change places in every cycle. Issue #3431: a text answer older than the
//! target's own reading
//! shows no named model. No read is made with no model
//! named, for a login on credits, under the lock, on a stop request, in a
//! dry run, or with the probe method `direct`, which starts no `claude`.

use super::super::cycle::Ctx;
use super::super::decide::target::model_room::named;
use super::super::decide::target_confirm::Why;
use super::super::decide::target_msg::reject;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Probed, Reading};
use super::super::fresh_msg;
use super::super::measure;
use super::super::observe::{Measurement, model_evidence};
use super::live::{Basis, old_text::older};
use super::{Reread, reread};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_parse::UsageWindow;
use std::time::Duration;

/// Reads one candidate's model weeks within the given deadline;
/// [`model_weeks_as_configured`] outside tests. `None` when the settings
/// allow no such read.
pub type ModelReadFn = fn(&Ctx, &ProfileName, Duration) -> Option<Probed>;

/// The production read: the `/usage` text of `name`'s profile directory.
pub fn model_weeks_as_configured(ctx: &Ctx, name: &ProfileName, left: Duration) -> Option<Probed> {
    let mut env = reread::configured_env(left);
    if ctx.read_only || env.mode == ProbeMode::Direct {
        return None;
    }
    env.mode = ProbeMode::Text;
    let p = measure::reader(ctx, env, 1, (ctx.now)()).profile(name, false);
    Some(measure::reading(name.as_str(), &p))
}

/// The weeks of `p` for the host's models read since `m` began measuring.
fn read_now<'a>(ctx: &Ctx, m: &Measurement, p: &'a Probed) -> Vec<&'a UsageWindow> {
    let now = |w: &&UsageWindow| w.observed_at.is_none_or(|at| at >= m.measured_at);
    let weeks = p.windows.week_models.iter();
    weeks
        .filter(|w| named(ctx.settings.models, w))
        .filter(now)
        .collect()
}

/// Reads the confirmed target `to` for the host's models when its probe
/// holds no figure for them from this cycle, at most once in the cycle: a
/// login marked in `extra` as giving none is not read again, also by the
/// gate that follows a refused entry call (`model_entry::again`). True
/// when a read was due, and the decision is to be made again: a figure is in
/// the probe and a spent week has rejected the target in `extra`, or the
/// target is marked there as giving none.
pub(super) fn read(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    (probe, extra, lines): (&mut Probed, &mut Extra, &mut Vec<String>),
    (mode, left): (Reread, Duration),
) -> bool {
    let s = &ctx.settings;
    let Some(reader) = ctx.model_read.filter(|_| mode == Reread::Allowed) else {
        return false;
    };
    let known = !read_now(ctx, m, probe).is_empty();
    if s.models.is_empty() || known || extra.model_unread.contains(to) || ctx.stopping() {
        return false;
    }
    if !left.is_zero() {
        let Some(mut text) = reader(ctx, to, left) else {
            return false;
        };
        if older(probe, &text, (ctx.now)()) {
            text.set_model_weeks(Vec::new());
            text.reading = Reading::Failed;
        }
        model_evidence::reread(ctx, to, probe, &mut text, m, (ctx.now)());
        let weeks = read_now(ctx, m, &text);
        if !weeks.is_empty() {
            lines.push(fresh_msg::model_read(to, &weeks));
            probe.set_model_weeks(text.windows.week_models);
            probe.reading = probe.for_models(s.models).reading;
            probe.windows.model_account = text.windows.model_account;
            if reread::model_rejects(ctx, m, to, probe) {
                lines.push(reject(to, &Why::ModelWeek(s.week_at), s.target_week_max));
                extra.confirmed.remove(to);
                extra.rejected.insert(to.clone());
            }
            return true;
        }
    }
    let week_at = f64::from(s.week_at);
    let near = model_evidence::risen(ctx, m, to, probe).is_some_and(|week| week >= week_at);
    if near && left_for_its_week(ctx) {
        lines.push(fresh_msg::model_near(to, s));
        extra.confirmed.remove(to);
        extra.rejected.insert(to.clone());
    } else {
        lines.push(fresh_msg::model_unread(to, s.models));
    }
    extra.model_unread.insert(to.clone());
    true
}

/// Issue #4035: whether the live login has room as read, and its move is due
/// only on a week that is projected or can have risen to `--week-at`.
fn left_for_its_week(ctx: &Ctx) -> bool {
    let outlook = ctx.live_outlook.as_ref();
    outlook.is_some_and(|o| {
        o.basis == Basis::Projected && o.session < f64::from(ctx.settings.session_at)
    })
}
