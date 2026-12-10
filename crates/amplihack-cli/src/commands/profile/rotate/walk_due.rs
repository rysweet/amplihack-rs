//! Issue #1906: a watch cycle whose swap is due reads every plan login it
//! may read before it chooses (`walk_read.rs`). A swap is due when the
//! decision moves the live login at its threshold or on its projected
//! session, when the live login has a standing block (`fresh::due`), or
//! when the live figures need a swap and the decision found no target. From
//! the first such decision the walk no longer stops at a confirmed
//! candidate: it reads the plan logins left, each once, and decides again
//! when none is left, by the one ranking (`target::ranked`) among those with
//! the room the swap needs. The credit logins keep their order and rules.
//!
//! The cycle then writes a `wake:` line that says how many plan logins it
//! read, how many had the room the swap needs, and why the target won: the
//! step of the ranking that put it ahead of the next login with room, that
//! it was the only one, or that none had room. The room counted is the one
//! the decision rule applies: the room now a relief needs
//! (`target::relief_floor`) and, while the live login can still run, the
//! session room of `session_room::has_room`. The line reads the cycle's
//! probes only; no clock and no I/O.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::{
    Decision, Measured, Probed, Reading, needs_swap, session_room, target,
};
use crate::commands::profile::rotate::fresh::{self, read_at};
use crate::commands::profile::rotate::log::wake_msg::{self, Won};
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::Settings;

/// The plan logins among `names`, in order.
pub(super) fn plan<'a>(
    names: impl Iterator<Item = &'a ProfileName>,
    is_credit: impl Fn(&ProfileName) -> bool,
) -> Vec<ProfileName> {
    names.filter(|n| !is_credit(n)).cloned().collect()
}

/// Whether the decision `m` shows the swap due: a due move (`fresh::due`),
/// or no move on live figures that need a swap.
pub(super) fn is_due(ctx: &Ctx, m: &Measurement) -> bool {
    let no_move = matches!(m.decision, Decision::Alert | Decision::Stay);
    fresh::due(m) || no_move && needs_swap(&ctx.settings, &m.live)
}

/// Adds the due swap's line to the decision `m` when `due`; `plan` is the
/// plan logins the walk could read and `got` the reads it made.
pub(super) fn finish(
    ctx: &Ctx,
    snap: &Snap,
    m: &mut Measurement,
    (due, plan, got): (bool, &[ProfileName], &[(ProfileName, Probed)]),
) {
    if !due {
        return;
    }
    let at = m.measured_at;
    let read_in = |n: &ProfileName| got.iter().any(|(g, p)| g == n && read_at(p, at).is_some());
    let read = plan.iter().filter(|n| read_in(n)).count();
    let live = snap.measured_live();
    let credit_live = snap
        .decision_overflow()
        .iter()
        .any(|e| Some(&e.name) == live);
    let not_run = credit_live || m.seen.live_blocked.is_some();
    let line = line(&ctx.settings, m, plan, read, not_run);
    m.fresh_lines.extend(line);
}

/// The line for the decision `m` of a cycle whose swap was due, with `plan`
/// the plan logins it could decide on and `read` the number it read in the
/// cycle; `not_run` is a live credit login or a standing block on the live
/// login. `None` when the decision kept no probes (a test stub).
fn line(
    s: &Settings,
    m: &Measurement,
    plan: &[ProfileName],
    read: usize,
    not_run: bool,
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
        .map(|(n, p)| Measured::new(n.clone(), p))
        .filter(|c| session_room::has_room(s, bound, c))
        .collect();
    let floor = target::relief_floor(target::live_room(&m.live, not_run), s.margin);
    let ranked = target::ranked(s, &kept, floor);
    let won = match &m.decision {
        Decision::Swap { to, .. } => won(s, &kept, &ranked, to),
        Decision::Stay | Decision::Alert => Won::NoRoom,
    };
    Some(wake_msg::due(read, plan.len(), ranked.len(), won))
}

/// Why `to` won among the `ranked` logins of `kept`: [`Won::Other`] when it
/// is not the first of them.
fn won(s: &Settings, kept: &[Measured], ranked: &[(&ProfileName, u8)], to: &ProfileName) -> Won {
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
        (Some(a), Some(b)) => ahead(s, a, b),
        _ => Won::Other,
    }
}

/// The step of the ranking (`target::order`) that puts `a` ahead of `b`.
fn ahead(s: &Settings, a: (&Measured, u8), b: (&Measured, u8)) -> Won {
    let model_full = |m: &Measured| m.windows.model_week_reached(s.week_at);
    let figures = |m: &Measured| match m.reading {
        Reading::Measured { session, week } => (session >= f64::from(s.session_at), week),
        Reading::Exhausted { .. } | Reading::Failed => (true, f64::INFINITY),
    };
    let ((past_a, week_a), (past_b, week_b)) = (figures(a.0), figures(b.0));
    if model_full(a.0) != model_full(b.0) {
        Won::ModelRoom
    } else if past_a != past_b {
        Won::SessionBelow
    } else if a.1 != b.1 {
        Won::Room
    } else if week_a != week_b {
        Won::Week
    } else {
        Won::Name
    }
}

#[cfg(test)]
#[path = "tests_issue_1906_won.rs"]
mod tests_issue_1906_won;
