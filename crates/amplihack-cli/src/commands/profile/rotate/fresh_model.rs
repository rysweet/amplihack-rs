//! Issue #4026: a swap target is read for the models this host's sessions
//! use (`--models`) before it is taken. The usage endpoint gives no model's
//! week, so a target whose figure for them was not read in this cycle is
//! read once by the `/usage` text, within what is left of the gate's one
//! time limit. A spent week rejects it and the next candidate is tried.
//!
//! A read that shows no named model, or that fails, leaves the target
//! judged on its other figures, with a line that says so: the ranking has
//! already put it after the logins with a figure, a text form that does not
//! answer must not stop every move, and the call naming the model
//! (`model_entry`) still follows. No read is made with no model
//! named, for a login on credits, under the lock, on a stop request, in a
//! dry run, or with the probe method `direct`, which starts no `claude`.

use super::super::cycle::Ctx;
use super::super::decide::Probed;
use super::super::decide::target::model_room::named;
use super::super::decide::target_confirm::Why;
use super::super::decide::target_msg::reject;
use super::super::decide::target_seen::Extra;
use super::super::fresh_msg;
use super::super::measure;
use super::super::observe::{Measurement, model_evidence};
use super::{Reread, reread};
use crate::commands::profile::auto_switch::kit::now;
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
    let p = measure::reader(ctx, env, 1, now()).profile(name, false);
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
/// holds no figure for them from this cycle, at most once (`asked`). True
/// when the read gave one: it is in the probe, a spent week has rejected
/// the target in `extra`, and the decision is to be made again.
pub(super) fn read(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    (probe, extra, lines): (&mut Probed, &mut Extra, &mut Vec<String>),
    (mode, left): (Reread, Duration),
    asked: &mut Vec<ProfileName>,
) -> bool {
    let s = &ctx.settings;
    let Some(reader) = ctx.model_read.filter(|_| mode == Reread::Allowed) else {
        return false;
    };
    let known = !read_now(ctx, m, probe).is_empty();
    if s.models.is_empty() || known || asked.contains(to) || ctx.stopping() {
        return false;
    }
    asked.push(to.clone());
    if !left.is_zero() {
        let Some(mut text) = reader(ctx, to, left) else {
            return false;
        };
        model_evidence::reread(ctx, to, probe, &mut text, m, (ctx.now)());
        let weeks = read_now(ctx, m, &text);
        if !weeks.is_empty() {
            lines.push(fresh_msg::model_read(to, &weeks));
            probe.set_model_weeks(text.windows.week_models);
            probe.windows.model_account = text.windows.model_account;
            if reread::model_rejects(ctx, m, to, probe) {
                lines.push(reject(to, &Why::ModelWeek(s.week_at), s.target_week_max));
                extra.confirmed.remove(to);
                extra.rejected.insert(to.clone());
            }
            return true;
        }
    }
    lines.push(fresh_msg::model_unread(to, s.models));
    false
}
