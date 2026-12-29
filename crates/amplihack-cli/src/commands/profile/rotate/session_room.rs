//! Issue #1906: a move onto a plan login goes only to one with session room,
//! and a swap the live login's session makes due only to one with less
//! session use than the live login. The two rules are the maintainer's
//! ruling on #1906 of 11 December 01:37Z.
//!
//! Rule 1, absolute room. Every move onto a plan login, whatever its reason
//! (`threshold`, `projected`, `plan-room`, `upgrade`, `failed-probe` off a
//! live plan or credit login, the model-week way of #3689, `sign-in-end` of
//! #3750, and `overflow-out` off a working login), takes a target only when
//! its session is below `--session-at` and at or below `--session-at` minus
//! `--margin` ([`has_room`]). With `--session-at 95 --margin 3` a target at
//! exactly 92% is taken and one at 93% or more is never taken. A failed live
//! probe says nothing of the live login's session, and nothing in favour of a
//! target at 98% either, so it is held to this rule too; `damp` then applies
//! as before. Issue #3758 sets the rule aside off a login that cannot serve
//! (below).
//!
//! Rule 2, less session than the live login. While the live plan login can
//! still run, a `threshold` or `projected` swap that the live login's session
//! makes due (the decision's session figure, an outlook's projection
//! included, at or above `--session-at`) also needs the target's session
//! below the live login's measured session, whatever either login's week
//! ([`live_session`]). A swap the week alone makes due is exempt: it moves to
//! any target that meets rule 1 and the existing week rules (`--week-at`,
//! `--target-week-max`). So a live login at 2% of its session and 99% of its
//! week moves to a login at 5% and 10%, and one at 40% and 99% to a login at
//! 85% and 10%, but neither to a login at 93% of its session. The relief rule
//! (`target::relief_floor`) compares a target only with the live login's
//! room, so without rule 2 a live login at 91% projected past the line could
//! move to a login at 93%, and a login at 97% back to one at 94%.
//!
//! The guard ([`targets`]) sits on the plan target list
//! `overflow::decide_restricted` gives the decision rule ([`decide`]) and
//! the model-week way (`overflow_near::model_way`), after the plan-room
//! guard of #3736, so every decision and re-decision of a cycle uses it, a
//! failed probe on a live credit login included.
//!
//! Rule 1 alone ([`with_room`]) also holds the overflow rules' own ways onto
//! a plan login. The two cases differ.
//!
//! - Off a working login, the rule holds: `overflow-out` off a credit login
//!   that can spend, or off the API key with no limit event, takes only a plan
//!   login with session room. Under `--session-at 95 --margin 3` the rotator
//!   stays on such a login until a plan login is at 92% or less. The cost is
//!   a few points of session billed to credit.
//! - Off a login that cannot serve (issue #3758), the rule is set aside: a
//!   credit login that cannot spend, or the API key with a limit event,
//!   already declines every call, so staying serves nothing. After the
//!   credit and API-key tiers, the order is a plan login with session room;
//!   else the best plan login below 100% of both windows, by the one
//!   ranking; else the plan login that regains first; else the ALERT
//!   (`overflow_near::serve_way`). The swap line names the live login's
//!   state and the fallback taken.
//!
//! Issue #3765: the overflow tiers count a plan login as room by rule 1
//! alone ([`has_session_room`], through `overflow_near::plan_room`), so a
//! login short of `--session-at` minus `--margin` holds no credit tier: no
//! swap could take it. A login rule 2 alone holds back still counts as plan
//! room (`overflow_near::rooms`, #3731, #3737). An eligible login without
//! session room still holds the API-key tier. When it leaves no
//! target for a swap that was due, the cycle stays ([`stay`]) and writes the
//! stay line once per stay, or the overflow rules move it.
//!
//! The rule reads the readings and the settings only; no clock and no I/O.

use super::super::settings::Settings;
use super::target::{self, NoMove, Unfit};
use super::{Decision, Measured, Probed, Reading, Windows};

/// The live login's measured session, the bound a target's session must
/// stay below under rule 2, when that rule applies to a decision on `live`;
/// `None` when it does not. `live` holds the figures the decision uses (an
/// outlook's projected figure included) with the live login's real windows;
/// `not_run` is a live overflow login or a limit event on the live login.
/// Rule 2 applies when the live login was read, its real session window and
/// all-models week are below 100%, and the session figure the decision uses
/// is at or above `--session-at`, so the session makes the swap due. A swap
/// the week alone makes due gives `None`. An outlook's figure is clamped at
/// 100, so it is not used for the can-run test. A window the reading did not
/// carry is judged on the reading's own figure.
pub(in crate::commands::profile::rotate) fn live_session(
    s: &Settings,
    live: &Probed,
    not_run: bool,
) -> Option<f64> {
    let Reading::Measured {
        session: figure,
        week,
    } = live.reading
    else {
        return None;
    };
    let session = live.windows.session.map_or(figure, |w| w.used);
    let week = live.windows.week.map_or(week, |w| w.used);
    let runs = !not_run && session < 100.0 && week < 100.0;
    (runs && figure >= f64::from(s.session_at)).then_some(session)
}

/// Whether the plan target `c` has session room for a move off a live login
/// at `live` session use: its session below `--session-at` and at or below
/// `--session-at` minus `--margin` (rule 1, so a target at exactly that
/// figure has room), and below `live` (rule 2, the bound [`live_session`]
/// gives, else infinity), whatever its week. The session is the measured
/// reading's, else its session window's: a login whose reading is not
/// measured only because a named model's week is spent is a target of the
/// model-week way (`overflow_near::model_way`) on that window. A login with
/// neither is kept: `target::fit` rules it out anyway.
pub(in crate::commands::profile::rotate) fn has_room(
    s: &Settings,
    live: f64,
    c: &Measured,
) -> bool {
    let session = match c.reading {
        Reading::Measured { session, .. } => Some(session),
        _ => c.windows.session.map(|w| w.used),
    };
    let Some(session) = session else {
        return true;
    };
    session_fits(s, session) && session < live
}

/// Rule 1 on a session figure alone: whether a plan login using `session`%
/// of its session has the room a swap target needs, below `--session-at`
/// and at or below `--session-at` minus `--margin`. Issue #3765: the gate's
/// time a login regains room (`capacity::regains`) is measured by the same
/// rule, so a login in the margin band regains it at its session reset.
pub(in crate::commands::profile::rotate) fn session_fits(s: &Settings, session: f64) -> bool {
    let at = f64::from(s.session_at);
    let bound = f64::from(s.session_at.saturating_sub(s.margin));
    session < at && session <= bound
}

/// The plan targets a move off `live` may take: those that [`has_room`].
/// When [`live_session`] gives no bound, as for a move off a login that
/// cannot run, an upgrade, a failed live probe or a swap the week alone makes
/// due, the live login's session does not bound them, but rule 1 still does:
/// a `plan-room` move off a used-up login never takes a login at 99% of its
/// session (the maintainer's case on #1906 of 11 December 00:29Z), nor at
/// 98% (01:29Z). With no such target the decision is the ALERT, and the
/// overflow rules apply.
pub(in crate::commands::profile::rotate) fn targets(
    s: &Settings,
    live: &Probed,
    not_run: bool,
    targets: &[Measured],
) -> Vec<Measured> {
    let at = live_session(s, live, not_run).unwrap_or(f64::INFINITY);
    targets
        .iter()
        .filter(|c| has_room(s, at, c))
        .cloned()
        .collect()
}

/// Rule 1 alone, with no live bound: whether the plan login `c` has the
/// session room a swap target needs ([`has_room`] with no rule 2 bound).
/// Issue #3765: the overflow rules count a plan login as a usable target,
/// and so as a reason to stay off overflow, by this rule and no other
/// (`overflow_near::plan_room`). With `--session-at 95 --margin 3` a login at
/// 92% has room and one at 93% or 94% has none.
pub(in crate::commands::profile::rotate) fn has_session_room(s: &Settings, c: &Measured) -> bool {
    has_room(s, f64::INFINITY, c)
}

/// Rule 1 alone: the plan targets with session room whatever the live
/// login, for the overflow rules' own ways onto a plan login (`overflow-out`,
/// and the first way off the API key or a credit login that cannot spend),
/// and for the `sign-in-end` swap of #3750 (`sign_in_end::live_due`), which
/// the live login's session does not make due. With `--session-at 95
/// --margin 3` a login at 93% or 94% is not a way off a working overflow
/// login. Issue #3758: off a login that cannot serve, a login without
/// session room is the fallback when this list is empty
/// (`overflow_near::serve_way`).
pub(in crate::commands::profile::rotate) fn with_room(
    s: &Settings,
    targets: &[Measured],
) -> Vec<Measured> {
    targets
        .iter()
        .filter(|c| has_session_room(s, c))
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
    let targets = self::targets(s, live, not_run, targets);
    super::decide(s, &live.reading, &targets, swapped_at, now)
}

/// Why a cycle that decided the ALERT made no move, at `now`: `why` as the
/// rule gave it, or [`NoMove::NoSessionRoom`] when the guard applied and held
/// back every login of `movable` with the room a move needs. `live` is the
/// figures the ALERT came from, the live login's probe with its real windows,
/// whether it is an overflow login, and whether it met a limit. Where
/// [`live_session`] gives no bound, the guard holds back only the logins
/// rule 1 rules out, as in [`targets`]. The reset is the earliest one after `now` across the live
/// login and `movable`.
///
/// Issue #3734: a login of `movable` whose room is not known this cycle (no
/// reading: unread after a 429, a last good reading dropped as taken before
/// its session reset or past its age bound, or none at all) might have the
/// room, so the cycle never says no target has session room while one is in
/// `movable`: the note counts such logins (`unknown`) and says only that no
/// known target has session room. The stay itself is unchanged, since an
/// unread login is never taken (`target_confirm`).
pub(in crate::commands::profile::rotate) fn stay(
    s: &Settings,
    (figures, probe, on_overflow, blocked): (&Reading, &Probed, bool, bool),
    movable: &[Measured],
    now: i64,
    why: NoMove,
) -> NoMove {
    if on_overflow {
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
    let had_room = !target::ranked(s, movable, floor, now).is_empty();
    if !had_room || !target::ranked(s, &kept, floor, now).is_empty() {
        return why;
    }
    let windows = std::iter::once(&probe.windows).chain(movable.iter().map(|c| &c.windows));
    let unknown =
        |c: &&Measured| matches!(target::fit(c, s.target_week_max), Err(Unfit::NoReading));
    NoMove::NoSessionRoom {
        next_reset: next_reset(now, windows),
        unknown: movable.iter().filter(unknown).count(),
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
