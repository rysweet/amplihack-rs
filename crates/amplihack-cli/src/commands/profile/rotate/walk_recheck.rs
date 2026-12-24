//! Issue #4031, points 1 and 3: every watch cycle reads one login that its
//! kept reading, or a recorded limit on one model, would otherwise keep out
//! unread. A login's owner can have its allowance reset in the middle of a
//! window, and neither shows that, so a rule that waits for the stated end
//! would leave the login unused until then.
//!
//! The logins it picks from are plan logins with a kept reading that still
//! stands for them (`Stored::usable`, kept under the login's account). These
//! are read directly:
//!
//! - those the spent rule does not read (`spent_read.rs`);
//! - those whose open kept session is above `--session-at` minus `--margin`,
//!   which a due swap passes over (`walk_due::kept_no_room`);
//! - those with a first direct reading below a peak, which wait for a second
//!   one (`reset_seen.rs`): the peak still counts them as they were.
//!
//! A login that a recorded limit on one model keeps out, with session room
//! and all-models room ([`Limited`]), is read by its `/usage` text instead:
//! a direct reading shows no model's week, so it cannot end the record
//! (`model_limit.rs`). The text gives the login's model weeks only
//! ([`run_text`]). Its other figures, and any swap to it, still rest on a
//! direct reading, and the walk reads it directly as before.
//!
//! No login is read for this rule in a cycle with a limit event on the live
//! login: the swap off that login is due (issue #3997) and would wait for the
//! answer (issue #4045). The turn stays with the login for the next cycle.
//!
//! The login whose last read of its kind is oldest goes first, one never
//! read in its kind before the others, then name order. An attempt counts as
//! a reading for this order only (`Stored::tried`), so a login whose read
//! fails does not hold up the others. With 40 such logins each is read once
//! in 40 cycles.
//!
//! The direct read goes with the first batch of the walk (`walk_read.rs`)
//! and the text run follows it, within the limit of the live login's text
//! (`Ctx::model_weeks`) and half of what is left of the cycle's deadline.
//! Issue #4045: no text run follows a direct read that fails ([`once`]). So
//! the rule adds one request to a cycle at most. No timer, retry, poll or
//! setting is added.

use super::super::decide::Cycle;
use super::super::{Stored, models_belong};
use super::due;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::{Measured, Probed, session_room, target};
use crate::commands::profile::rotate::fresh::{made_read, read_at};
use crate::commands::profile::rotate::ledger::RotateLedger;
use crate::commands::profile::rotate::ledger::high_water::reset_seen::Rechecked;
use crate::commands::profile::rotate::ledger::model_limit::ModelLimits;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::Snap;
use crate::commands::profile::usage_parse::UsageWindow;
use std::sync::PoisonError;
use std::time::Instant;

/// A login and the kept reading that stands for it.
type Kept = (ProfileName, Probed);

/// The login a cycle reads for this rule, and the reading the watch kept.
pub(super) struct Picked {
    who: Rechecked,
    kept: Probed,
}

impl Picked {
    /// The login, when it is read directly.
    pub(super) fn direct(&self) -> Option<&ProfileName> {
        (!self.who.text).then_some(&self.who.name)
    }
}

/// The ledger, and those of its records that count on this host.
struct Limited(RotateLedger, ModelLimits);

impl Limited {
    /// `None` when no text can be read, or with no ledger.
    fn load(ctx: &Ctx) -> Option<Self> {
        ctx.model_read?;
        let l = ctx.rs.load_ledger().ok().flatten()?;
        let counted = l.model_limits.counted(ctx.settings.models);
        Some(Self(l, counted))
    }

    /// Whether a record standing at `at` keeps out the login `n`, which has
    /// session room and all-models room by its kept reading and its peaks. A
    /// measured week of the model does not take part: a text shows both.
    fn holds(&self, ctx: &Ctx, (n, kept): (&ProfileName, &Probed), at: i64) -> bool {
        let s = &ctx.settings;
        let weeks = (kept.windows.week_models.as_slice(), s.week_at);
        let mut records = self.1.of_login(n.as_str());
        if !records.any(|(model, rec)| rec.stands(model, at, weeks)) {
            return false;
        }
        let mut p = kept.clone();
        p.set_model_weeks(Vec::new());
        let m = Measured::new(n.clone(), &self.0.high_water.floor(n.as_str(), &p, at));
        target::room_below_at(&m, s) && session_room::has_room(s, f64::INFINITY, &m)
    }
}

/// The login the cycle at `at` reads for this rule, with the reading the
/// watch kept of it. One to be read directly is taken from `to_read` or
/// `spent`; one to be read by its text stays there. `None` in a cycle with a
/// limit event on the live login.
pub(super) fn pick(
    ctx: &Ctx,
    snap: &Snap,
    to_read: &mut Vec<ProfileName>,
    spent: &mut Vec<Kept>,
    at: i64,
) -> Option<Picked> {
    if (snap.measured_live()).is_some_and(|n| ctx.limited.contains_key(n)) {
        return None;
    }
    let overflow = snap.decision_overflow();
    let limited = Limited::load(ctx);
    // `unread`: whether the login is left unread for its kept reading.
    let picked = |n: &ProfileName, kept: Probed, unread: bool| {
        let text = limited
            .as_ref()
            .is_some_and(|l| l.holds(ctx, (n, &kept), at));
        let who = Rechecked {
            name: n.clone(),
            text,
        };
        (text || unread).then_some(Picked { who, kept })
    };
    let waits = |n: &ProfileName| {
        let account = snap.measured_account(n)?;
        if !ctx.stored.accounts.get(n)?.same(account) || overflow.iter().any(|e| &e.name == n) {
            return None;
        }
        let belongs = |p: &Probed| models_belong(ctx, snap, n, p);
        let kept = ctx.stored.usable(n, at, i64::MAX).filter(belongs)?;
        let unread = (ctx.stored.lows.get(n)).is_some_and(|low| low.waits())
            || due::kept_no_room(ctx, n, at, (f64::INFINITY, 0), belongs).is_some();
        picked(n, kept, unread)
    };
    let last = |p: &Picked| {
        let read = if p.who.text {
            let key = snap.measured_account(&p.who.name).map(|a| a.usage_key());
            let weeks = key.and_then(|key| ctx.stored.models(key));
            weeks
                .into_iter()
                .flatten()
                .filter_map(|w| w.observed_at)
                .max()
        } else {
            p.kept.observed_at
        };
        let tried = ctx.stored.tried.get(&p.who).copied();
        (read.max(tried), p.who.name.clone())
    };
    let spent_ones = spent.iter().filter_map(|(n, p)| picked(n, p.clone(), true));
    let found = spent_ones
        .chain(to_read.iter().filter_map(waits))
        .min_by_key(last)?;
    if let Some(name) = found.direct() {
        to_read.retain(|n| n != name);
        spent.retain(|(n, _)| n != name);
    }
    Some(found)
}

/// Issue #4045: makes the walk's first reads, with that of the login `picked`
/// held to its one request (`RowReader::once`).
pub(super) fn once<T>(ctx: &Ctx, picked: Option<&Picked>, reads: impl FnOnce() -> T) -> T {
    let set = |name| *ctx.read_once.lock().unwrap_or_else(PoisonError::into_inner) = name;
    set(picked.and_then(Picked::direct).cloned());
    let got = reads();
    set(None);
    got
}

/// Ends the direct read of the login [`pick`] gave in the cycle `c`. With a
/// new reading of it in `got`, the marks its kept reading had are dropped and
/// its name comes back. Without one, HTTP 429 included, the kept reading goes
/// to `carried` with its marks and its age, as if the login had not been read.
pub(super) fn settle(
    c: &mut Cycle<'_>,
    picked: Option<Picked>,
    got: &mut Vec<Kept>,
    labels: &mut Vec<(ProfileName, ProbeLabel)>,
    carried: &mut Vec<Kept>,
) -> Option<ProfileName> {
    let Picked { who, kept } = picked?;
    let (name, at) = (who.name.clone(), c.at);
    let text = who.text;
    c.rechecked = Some(who);
    if text {
        return None;
    }
    let new = got.iter().any(|(n, p)| {
        let later = made_read(p, at) || read_at(p, at) > kept.observed_at;
        n == &name && read_at(p, at).is_some() && later
    });
    if !new {
        got.retain(|(n, _)| n != &name);
        labels.retain(|(n, _)| n != &name);
        carried.push((name, kept));
        return None;
    }
    c.spent.remove(&name);
    c.kept_above.retain(|n| n != &name);
    Some(name)
}

/// Runs the `/usage` text of the login [`pick`] gave, when it is read that
/// way, and leaves the answer in `c` with its model weeks dated. Without an
/// answer the login's record stands and only its turn has passed.
pub(super) fn run_text(ctx: &Ctx, c: &mut Cycle<'_>, deadline: Option<Instant>) {
    let Some(who) = c.rechecked.as_ref().filter(|r| r.text) else {
        return;
    };
    let half = deadline.map(|d| d.saturating_duration_since(Instant::now()) / 2);
    let limit = ctx.model_weeks().limit;
    let limit = half.map_or(limit, |h| h.min(limit));
    if limit.is_zero() || ctx.stopping() {
        return;
    }
    let answer = ctx.model_read.and_then(|read| read(ctx, &who.name, limit));
    c.text = answer.map(|mut p| {
        let at = p.observed_at.unwrap_or_else(|| (ctx.now)());
        for w in &mut p.windows.week_models {
            w.observed_at.get_or_insert(at);
        }
        (who.name.clone(), p)
    });
}

impl Stored {
    /// Gives the kept reading of `name` the week in `newer` of each model it
    /// shows, where that week was observed later, so that a week a text has
    /// shown with room does not leave the login unread (`spent_read.rs`).
    pub(in super::super) fn renew_models(&mut self, name: &ProfileName, newer: &[UsageWindow]) {
        let Some((_, kept)) = self.probes.get_mut(name) else {
            return;
        };
        let renewed = |w: &UsageWindow| {
            let later = |n: &&UsageWindow| n.label == w.label && n.observed_at > w.observed_at;
            newer.iter().find(later).unwrap_or(w).clone()
        };
        let weeks: Vec<UsageWindow> = kept.windows.week_models.iter().map(renewed).collect();
        if weeks != kept.windows.week_models {
            kept.set_model_weeks(weeks);
        }
    }
}
