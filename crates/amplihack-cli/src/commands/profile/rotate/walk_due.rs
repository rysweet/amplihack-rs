//! A due swap normally ranks all the plan logins the watch may read.
//! When the live login cannot run ([`blocked`]), waiting for the rest
//! would stall every session. Stop at the first confirmed plan candidate
//! the due decision can take, in the usual order on held readings. The
//! session bound and relief floor still apply. Credit logins keep their
//! order and rules.
//!
//! The `wake:` line counts the plan logins read and those with room.
//! It explains an early stop, the final ranking or why no target won.
//! The count uses the decision's session bound (`session_room::has_room`)
//! and relief floor (`target::relief_floor`), including [`aged_floor`] for
//! a move caused solely by the age of the live reading. After an
//! HTTP 429 on the live login, `last_due` can read the usage history or the
//! stored reading of that login, when the watch holds none of its own.
//!
//! A due swap does not read a plan login again when the reading the watch
//! kept of it already shows that it has no session room ([`kept_no_room`]).
//! A session figure rises until its window resets, unless the login's owner
//! has it reset, which `walk_recheck.rs` finds (issue #4031). Rule 1 of
//! `session_room` (`--session-at` minus `--margin`) holds every due swap,
//! and rule 2's bound, the live login's session, is read in the cycle; with
//! no rule-2 bound (a swap the week alone makes due, a failed probe, a live
//! login that cannot run) rule 1 alone applies ([`bound`]). So a kept
//! reading taken in the session window that is still open, whose session
//! is at or above the rule-2 bound or above `--session-at` minus
//! `--margin`, shows no room that a read now could change. Without this, each cycle of a stay
//! with no session room (`target::NoMove::NoSessionRoom`) read every plan
//! login again for as long as the stay lasted: 40 reads a cycle with 40
//! logins. The same holds for one with less room than [`aged_floor`] asks.
//! Such a login is read again once its session resets, once the
//! live login's session rises past its kept figure, or when the watch kept
//! no reading of it that can stand. The line counts these logins apart from
//! those read.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::damp::is_429;
use crate::commands::profile::rotate::decide::target::model_room;
use crate::commands::profile::rotate::decide::{
    Decision, Measured, Probed, Reading, needs_swap, session_room, target,
};
use crate::commands::profile::rotate::fresh::{self, read_at};
use crate::commands::profile::rotate::log::wake_msg::{self, Won};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_with};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::sign_in_end;
use crate::commands::profile::rotate::target_lifetime;

/// The session bound of the guard on the due decision `m`: the live
/// login's measured session when rule 2 applies
/// (`session_room::live_session`), else infinity, so rule 1 alone bounds a
/// due swap the week alone makes due, a failed probe, or a move off a login
/// that cannot run. With it, the least room of [`aged_floor`]. `None` only
/// when the decision kept no probes (a test stub).
pub(super) fn bound(ctx: &Ctx, snap: &Snap, m: &Measurement) -> Option<(f64, u16)> {
    let (live, _) = m.probed.as_ref()?;
    let live = Probed {
        reading: m.live,
        ..live.clone()
    };
    let rule_2 = session_room::live_session(&ctx.settings, &live, not_run(snap, m));
    Some((rule_2.unwrap_or(f64::INFINITY), aged_floor(ctx, snap, m)))
}

/// Issue #4036: the least room now a target needs when the live login of `m`
/// is left on its HTTP 429 for the age of its last reading alone
/// (`fresh::live::Due::floor`); 0 for any other due swap.
fn aged_floor(ctx: &Ctx, snap: &Snap, m: &Measurement) -> u16 {
    let (at, label) = (m.measured_at, m.seen.extra.live_label);
    let read = m.probed.as_ref().filter(|_| !not_run(snap, m));
    read.and_then(|(p, _)| {
        let name = refused(ctx, snap, p, label, at)?;
        fresh::live::last_due(ctx, name, at, None, Some((p, label)))
    })
    .map_or(0, |due| due.floor)
}

/// Whether the live login of `m` is a credit login, has a limit event this
/// cycle, or has no room after a failed read (#3994): the guard does not
/// apply to a move off it.
fn not_run(snap: &Snap, m: &Measurement) -> bool {
    let live = snap.measured_live();
    let credit_live = snap
        .decision_overflow()
        .iter()
        .any(|e| Some(&e.name) == live);
    credit_live || blocked(m)
}

/// A working credit login also relaxes the live session bound, but only
/// these two findings let a due walk stop at a confirmed plan target.
pub(super) fn blocked(m: &Measurement) -> bool {
    m.seen.live_limited.is_some() || m.seen.live_no_room.is_some()
}

/// Keep the normal decision's eligibility and room checks. If a stored
/// reading outranks the fresh answer, try the same decision with confirmed
/// logins first. Carry that preference through the gate and revalidation
/// only if it actually selects the confirmed candidate.
pub(super) fn take_first(
    ctx: &Ctx,
    snap: &Snap,
    m: &mut Measurement,
    name: &ProfileName,
) -> Result<bool, ProfileError> {
    let Decision::Swap { to, .. } = &m.decision else {
        return Ok(false);
    };
    if to == name {
        return Ok(true);
    }
    if m.seen.extra.confirmed.contains(to) || snap.decision_overflow().iter().any(|e| &e.name == to)
    {
        return Ok(false);
    }
    let Some((live, probes)) = &m.probed else {
        return Ok(false);
    };
    let mut extra = m.seen.extra.clone();
    extra.confirmed_first = true;
    let mut first = decide_with(
        ctx,
        snap,
        live.clone(),
        probes.clone(),
        m.measured_at,
        &extra,
    )?;
    if !matches!(&first.decision, Decision::Swap { to, .. } if to == name) {
        return Ok(false);
    }
    first.fresh_lines = std::mem::take(&mut m.fresh_lines);
    *m = first;
    Ok(true)
}

/// The reading the watch kept of the plan login `name`, at `at`, when it
/// shows no session room against `bound` that a read now could change
/// (module documentation): a measured reading whose session window is
/// still open (`Stored::usable` holds a window to its stated reset) and
/// that fails `session_room::has_room`, or, issue #4036, has less room now
/// than `floor`. `None` when it must be read.
pub(super) fn kept_no_room(
    ctx: &Ctx,
    name: &ProfileName,
    at: i64,
    (bound, floor): (f64, u16),
    belongs: impl Fn(&Probed) -> bool,
) -> Option<Probed> {
    let p = ctx.stored.usable(name, at, i64::MAX)?;
    let s = &ctx.settings;
    let selected = p.for_models(s.models);
    let open = p.windows.session.is_some_and(|w| w.resets_at.is_some());
    let measured = matches!(selected.reading, Reading::Measured { .. });
    let m = Measured::new(name.clone(), &selected);
    let short = target::fit(&m, s.target_week_max).is_ok_and(|r| u16::from(r) < floor);
    let no_room = short || !session_room::has_room(s, bound, &m);
    (open && measured && belongs(&p) && no_room).then_some(p)
}

/// The plan logins among `names`, in order.
pub(super) fn plan<'a>(
    names: impl Iterator<Item = &'a ProfileName>,
    is_credit: impl Fn(&ProfileName) -> bool,
) -> Vec<ProfileName> {
    names.filter(|n| !is_credit(n)).cloned().collect()
}

/// Whether the decision `m` shows the swap due: a due move (`fresh::due`),
/// or no move on live figures that need a swap. Issue #3799: a live login
/// whose every spent per-model week is a model `--overflow-ignores-model-week`
/// names is judged on its session and all-models week
/// (`Windows::judged_live`) only when the decision judged it so
/// (`Seen::live_judged`): a live plan login that a profile owns, that is not
/// excluded and that has no limit event this cycle. The decision sets that flag from
/// the same test it applies, so the walk does not keep a copy of the rule.
///
/// Issue #3962: a stay on a live 429 ([`stays_on_429`]) is not due.
pub(super) fn is_due(ctx: &Ctx, snap: &Snap, m: &Measurement) -> bool {
    let s = &ctx.settings;
    let no_move = matches!(m.decision, Decision::Alert | Decision::Stay);
    let live = match &m.probed {
        Some((p, _)) if m.seen.live_judged => p.for_models(s.models).windows.judged_live(
            m.live,
            s.week_at,
            s.overflow_ignores_model_week,
        ),
        _ => m.live,
    };
    let stays = || {
        let read = m.probed.as_ref().map(|(p, _)| p);
        read.is_some_and(|p| stays_on_429(ctx, snap, p, m.seen.extra.live_label, m.measured_at))
    };
    fresh::due(m) || no_move && needs_swap(s, &live) && !stays()
}

/// Issue #3962: whether the live login, whose read in the cycle gave `live`
/// with `label`, answered HTTP 429 and may stay on what is known of it at
/// `at` (`fresh::live::last_due`). Only its own figures can end that stay,
/// so the walk reads no further candidate for it. Never for a live credit
/// login or the API key, which have no swap point, nor for one the #3879
/// exemptions make leave on a 429 (the credit fallback, a sign-in ending
/// within the margin). A limit event is the decision's to count: the swap
/// is then due (`fresh::due`), and the walk reads on.
pub(super) fn stays_on_429(
    ctx: &Ctx,
    snap: &Snap,
    live: &Probed,
    label: Option<ProbeLabel>,
    at: i64,
) -> bool {
    refused(ctx, snap, live, label, at).is_some_and(|name| {
        fresh::live::last_due(ctx, name, at, None, Some((live, label))).is_none()
    })
}

/// The live login of [`stays_on_429`], when its read answered HTTP 429 and
/// what is known of it decides whether it stays.
fn refused<'a>(
    ctx: &Ctx,
    snap: &'a Snap,
    live: &Probed,
    label: Option<ProbeLabel>,
    at: i64,
) -> Option<&'a ProfileName> {
    let s = &ctx.settings;
    let name = snap.measured_live().filter(|_| !snap.platform_live())?;
    let credit = snap.decision_overflow().iter().any(|e| &e.name == name);
    let leaves = credit || s.credit_fallback.is(name) || sign_in_end::live_ending(snap, s, at);
    (live.reading == Reading::Failed && is_429(label) && !leaves).then_some(name)
}

/// Keep the walk counts until the live step and target confirmation have
/// settled the rate and the choice that the line explains.
pub(super) fn finish(
    m: &mut Measurement,
    (due, plan, got, kept): (bool, &[ProfileName], &[(ProfileName, Probed)], usize),
    early: bool,
) {
    if !due {
        return;
    }
    let at = m.measured_at;
    // An early stop reports how far the walk got, including failed reads.
    let read_in = |n: &ProfileName| {
        got.iter()
            .any(|(g, p)| g == n && (early || read_at(p, at).is_some()))
    };
    let read = plan.iter().filter(|n| read_in(n)).count();
    m.seen.extra.due_walk = Some((plan.into(), read, kept, early));
}

impl Ctx {
    pub(in crate::commands::profile::rotate) fn due_line(
        &self,
        m: &Measurement,
        snap: &Snap,
    ) -> Option<String> {
        let (plan, read, kept, early) = m.seen.extra.due_walk.as_ref()?;
        let end =
            |n: &ProfileName| target_lifetime::ranked_end(snap, &self.settings, n, m.measured_at);
        let bounds = (not_run(snap, m), aged_floor(self, snap, m));
        line(&self.settings, m, plan, (*read, *kept, *early), bounds, end)
    }
}

/// The line for the decision `m` of a cycle whose swap was due, with `plan`
/// the plan logins it could decide on, `read` the number it read in the
/// cycle and `kept` the number skipped on a kept reading with no room.
/// `early` marks a stop at the first confirmed target. `not_run` relaxes
/// the live bound and `aged` gives the least room of [`aged_floor`]. `end` is the
/// sign-in end the lifetime preference ranks a login by. `None` when the
/// decision kept no probes (a test stub).
fn line(
    s: &Settings,
    m: &Measurement,
    plan: &[ProfileName],
    (read, kept_no_room, early): (usize, usize, bool),
    (not_run, aged): (bool, u16),
    end: impl Fn(&ProfileName) -> Option<i64>,
) -> Option<String> {
    let (live, probes) = m.probed.as_ref()?;
    let live = Probed {
        reading: m.live,
        ..live.clone()
    };
    let bound = session_room::live_session(s, &live, not_run).unwrap_or(f64::INFINITY);
    let kept: Vec<Measured> = probes
        .iter()
        .filter(|(n, _)| plan.contains(n))
        .map(|(n, p)| Measured::new(n.clone(), &p.for_models(s.models)).marked(&m.seen.extra, s))
        .filter(|c| session_room::has_room(s, bound, c))
        .collect();
    let floor = target::relief_floor(target::live_room(&m.live, not_run), s.margin).max(aged);
    let now = m.seen.decided_at;
    let ranked = target::ranked(s, &kept, floor, now);
    let won = match &m.decision {
        _ if early => Won::LiveBlocked,
        Decision::Swap { to, .. } => match won(s, &kept, &ranked, to, now) {
            Won::Other if by_lifetime(&ranked, to, end) => Won::Lifetime,
            w => w,
        },
        Decision::Stay | Decision::Alert if m.seen.why == Some(target::NoMove::Unconfirmed) => {
            Won::Unconfirmed
        }
        Decision::Stay | Decision::Alert => Won::NoRoom,
    };
    let counts = wake_msg::DueCounts {
        read,
        of: plan.len(),
        kept: kept_no_room,
        with_room: ranked.len(),
    };
    Some(wake_msg::due(counts, won))
}

/// Why `to` won among the `ranked` logins of `kept`: [`Won::Other`] when it
/// is not the first of them.
fn won(
    s: &Settings,
    kept: &[Measured],
    ranked: &[(&ProfileName, u8)],
    to: &ProfileName,
    now: i64,
) -> Won {
    let Some((first, rest)) = ranked.split_first() else {
        return Won::Other;
    };
    if first.0 != to {
        return Won::Other;
    }
    let Some(next) = rest.first() else {
        return Won::Only;
    };
    let find = |(n, r): (&ProfileName, u8)| kept.iter().find(|c| &c.name == n).map(|c| (c, r));
    match (find(*first), find(*next)) {
        (Some(a), Some(b)) => ahead(s, a, b, now),
        _ => Won::Other,
    }
}

/// Issue #3977: whether the sign-in lifetime preference (#3808) explains a
/// move to `to` over the first of the `ranked` logins: `to`'s ranked end
/// is later (a known end ranks above an unknown one).
fn by_lifetime(
    ranked: &[(&ProfileName, u8)],
    to: &ProfileName,
    end: impl Fn(&ProfileName) -> Option<i64>,
) -> bool {
    ranked
        .first()
        .is_some_and(|(first, _)| *first != to && end(to) > end(first))
        && ranked.iter().any(|(n, _)| *n == to)
}

/// The step of the ranking (`target::order`) that puts `a` ahead of `b`.
fn ahead(s: &Settings, a: (&Measured, u8), b: (&Measured, u8), now: i64) -> Won {
    let class = |m: &Measured| model_room::class(s, m);
    let figures = |m: &Measured| match m.reading {
        Reading::Measured { session, week } => (session >= f64::from(s.session_at), week),
        Reading::Exhausted { .. } | Reading::Failed => (true, f64::INFINITY),
    };
    let ((past_a, week_a), (past_b, week_b)) = (figures(a.0), figures(b.0));
    let room = |(m, points): (&Measured, u8)| model_room::room(s, m).unwrap_or(points);
    // Issue #3157: of two logins with room (`Measured::with_room`), one live
    // elsewhere ranks second.
    let elsewhere = a.0.live_elsewhere != b.0.live_elsewhere;
    if elsewhere && a.0.with_room(s) && b.0.with_room(s) {
        Won::NotLiveElsewhere
    } else if class(a.0) != class(b.0) {
        Won::ModelRoom
    } else if past_a != past_b {
        Won::SessionBelow
    } else if a.0.short_session != b.0.short_session {
        Won::SessionLasts
    } else if target::renewal_hour(s, a.0, now) != target::renewal_hour(s, b.0, now) {
        Won::Renewal
    } else if room(a) != room(b) {
        Won::Room
    } else if week_a != week_b {
        Won::Week
    } else if elsewhere {
        Won::NotLiveElsewhere
    } else {
        Won::Name
    }
}

#[cfg(test)]
#[path = "tests_issue_1906_won.rs"]
mod tests_issue_1906_won;
