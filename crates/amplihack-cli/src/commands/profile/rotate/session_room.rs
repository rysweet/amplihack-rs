//! Issue #1906: a swap the live login's figures make due goes only to a plan
//! login with session room by the margin, and less session use than the
//! live login.
//!
//! While the live plan login can still run ([`live_session`]), a threshold
//! or projected swap (`needs_swap` on the figures the decision uses) may take
//! a plan target only when its session is below `--session-at`, at or below
//! `--session-at` minus `--margin`, and below the live login's measured
//! session, whatever either login's week ([`has_room`]). This holds for a
//! threshold swap the week alone makes due as well: a live login whose
//! session is near 0 then has no target, and the cycle stays on it (the
//! maintainer's rule on #1906 of 10 December 21:35Z, "never ... whatever its
//! week figure"). The overflow rules, which take over once a window is full,
//! are not held by it. The relief rule
//! (`target::relief_floor`) compares a target only with the live login's
//! room, so without this guard a live login at 91% projected past the line
//! could move to a login at 93%, and a login at 97% back to one at 94%.
//!
//! The guard sits on the plan target list `overflow::decide_restricted`
//! gives the decision rule ([`decide`]), after the plan-room guard of #3736,
//! so every decision and re-decision of a cycle uses it. A move off a live
//! plan login that cannot run (an exhausted reading, a standing block) is held to the room under `--session-at` by `--margin`
//! only, not to the live login's session. It leaves alone a failed-probe
//! move, moves off a credit or API-key login and the overflow rules: a plan login it holds back still counts as plan room
//! (`overflow_near::rooms`), so the credit and API-key tiers are held exactly
//! as before (#3731, #3737). When it leaves no target for a swap that was
//! due, the cycle stays ([`stay`]) and writes the stay line once per stay.
//!
//! The rule reads the readings and the settings only; no clock and no I/O.

use super::super::settings::Settings;
use super::target::{self, NoMove};
use super::{Decision, Measured, Probed, Reading, Windows, needs_swap};

/// The live login's measured session, the bound a target's session must
/// stay below, when the guard applies to a decision on `live`; `None` when
/// it does not. The bound is the same whether the session or only the week
/// makes the swap due. `live` holds the figures the decision
/// uses (an outlook's projected figure included) with the live login's real
/// windows; `not_run` is a live overflow login or a standing block on the
/// live login. The guard applies when those figures need a swap, the live
/// login was read, and its real session window and all-models week are below
/// 100%. An outlook's figure is clamped at 100, so it is not used for that
/// test. A window the reading did not carry is judged on the reading's own
/// figure.
pub(in crate::commands::profile::rotate) fn live_session(
    s: &Settings,
    live: &Probed,
    not_run: bool,
) -> Option<f64> {
    let Reading::Measured { session, week } = live.reading else {
        return None;
    };
    let session = live.windows.session.map_or(session, |w| w.used);
    let week = live.windows.week.map_or(week, |w| w.used);
    let runs = !not_run && session < 100.0 && week < 100.0;
    (runs && needs_swap(s, &live.reading)).then_some(session)
}

/// Whether the plan target `c` has session room for a move off a live login
/// at `live` session use: its session below `--session-at`, at or below
/// `--session-at` minus `--margin`, and below `live` (the bound
/// [`live_session`] gives), whatever its week. A login with no
/// measured reading is kept: `target::fit` rules it out anyway.
pub(in crate::commands::profile::rotate) fn has_room(
    s: &Settings,
    live: f64,
    c: &Measured,
) -> bool {
    let Reading::Measured { session, .. } = c.reading else {
        return true;
    };
    let at = f64::from(s.session_at);
    session < at && session <= f64::from(s.session_at.saturating_sub(s.margin)) && session < live
}

/// The plan targets a decision on `live` may move to: those that
/// [`has_room`]. When [`live_session`] gives no bound, as for a move off a
/// login that cannot run or an upgrade, the live login's session does not
/// bound them, but the room under `--session-at` by `--margin` still does,
/// except after a failed live probe, which says nothing of the live login:
/// a `plan-room` move off a used-up login never takes a login at 99% of its
/// session (the maintainer's case on #1906 of 11 December 00:29Z). With no
/// such target the decision is the ALERT, and the overflow rules apply.
fn guard(s: &Settings, live: &Probed, not_run: bool, targets: &[Measured]) -> Vec<Measured> {
    if live.reading == Reading::Failed {
        return targets.to_vec(); // The failed-probe rules and `damp` decide.
    }
    let at = live_session(s, live, not_run).unwrap_or(f64::INFINITY);
    targets
        .iter()
        .filter(|c| has_room(s, at, c))
        .cloned()
        .collect()
}

/// The decision rule (`super::decide`) on `live`'s figures, with the plan
/// targets the guard leaves.
pub(in crate::commands::profile::rotate) fn decide(
    s: &Settings,
    live: &Probed,
    not_run: bool,
    targets: &[Measured],
    swapped_at: Option<i64>,
    now: i64,
) -> Decision {
    let targets = guard(s, live, not_run, targets);
    super::decide(s, &live.reading, &targets, swapped_at, now)
}

/// Why a cycle that decided the ALERT made no move, at `now`: `why` as the
/// rule gave it, or [`NoMove::NoSessionRoom`] when the guard applied and held
/// back every login of `movable` with the room a move needs. `live` is the
/// figures the ALERT came from, the live login's probe with its real windows,
/// whether it is an overflow login, and whether it is blocked. Off a plan
/// login that cannot run, the guard holds back only the logins without room
/// under `--session-at` by `--margin`, as in [`guard`]. The reset is the earliest
/// one after `now` across the live login and `movable`.
pub(in crate::commands::profile::rotate) fn stay(
    s: &Settings,
    (figures, probe, on_overflow, blocked): (&Reading, &Probed, bool, bool),
    movable: &[Measured],
    now: i64,
    why: NoMove,
) -> NoMove {
    if on_overflow || *figures == Reading::Failed {
        return why;
    }
    let live = Probed {
        reading: *figures,
        ..probe.clone()
    };
    let at = live_session(s, &live, blocked).unwrap_or(f64::INFINITY);
    let kept: Vec<Measured> = movable
        .iter()
        .filter(|c| has_room(s, at, c))
        .cloned()
        .collect();
    let floor = target::relief_floor(target::live_room(figures, false), s.margin);
    let had_room = !target::ranked(s, movable, floor).is_empty();
    if !had_room || !target::ranked(s, &kept, floor).is_empty() {
        return why;
    }
    let windows = std::iter::once(&probe.windows).chain(movable.iter().map(|c| &c.windows));
    NoMove::NoSessionRoom {
        next_reset: next_reset(now, windows),
    }
}

/// The earliest session reset after `now` in `windows`, `None` when none is
/// known.
fn next_reset<'a>(now: i64, windows: impl Iterator<Item = &'a Windows>) -> Option<i64> {
    windows
        .filter_map(|w| w.session.and_then(|s| s.resets_at))
        .filter(|&at| at > now)
        .min()
}
