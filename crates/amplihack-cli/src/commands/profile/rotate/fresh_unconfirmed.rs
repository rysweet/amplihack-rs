//! Issue #2820, kept for a live login that cannot run by the maintainer's
//! ruling on #3848. While the live login can still run, a swap target is
//! taken only on a read made for the swap. A live login cannot run when it
//! has a limit event this cycle or a window at 100% (`cannot_run` in
//! `target_due.rs`), or when its own read answered 429 and it has to be left
//! (`Seen::live_exempt`): on a #3879 exemption (the credit fallback, or a
//! sign-in ending within the margin), or, by issues #3962 and #3943, on a
//! swap due from its last good reading, its projection to the clock, or a
//! reading older than the age limit that no rate carries on, or that has a
//! flat week near `--week-at` (`Reason::Projected`). After a 429 in the
//! cycle, a live credit login that met a limit cannot run either
//! (round 6, finding 29). Otherwise a move off a live credit login keeps the
//! rules of #3728.
//!
//! Off such a login the gate reads the candidates on, one after another
//! (`fresh::settle`), and a candidate that reads with room is a confirmed
//! move. Only when the gate ends with no move, and one or more candidates
//! were rejected because a read failed, answered 429, gave older fallback
//! text (issue #4167) or ran out of time, is the last resort taken: the move onto the one of them with the most recent
//! good reading ([`note`]; the first, at equal times) goes ahead on the
//! reading the decision used. Issue #3965: the last resort is for a cycle in
//! which no candidate's read answered. When another candidate's read
//! answered in the cycle and the noted candidate's own did not, no move is
//! made onto it ([`drop_blind`]), and the decision stands as made: the credit
//! fallback when its own rules take it (by the maintainer's rulings on #3967,
//! a plan login whose own read failed in the cycle, as the refused
//! candidate's did, does not keep it out, nor does one the gate's time limit
//! left unread), otherwise the stay or ALERT.
//!
//! Review finding 1 on #3962: when the live login is left only for the age
//! of its reading ([`aged`]: with no rate to carry its session, or a week
//! near `--week-at`, by (issue #4036), no carried figure near its line, not
//! at 100%, with no limit event, and with no sign-in ending within the
//! margin), a candidate whose good reading is no newer than the live login's
//! own is not taken ([`newer`]). When the gate then ends with no move, the login stays and the
//! log says why. A login whose sign-in ends within the margin is left
//! whatever the swap reason (issue #3943), so it keeps the last resort.
//!
//! The earlier rule's conditions on that reading stand ([`before`]): it has
//! a time, is at most `LAST_GOOD_MAX_AGE_SECS` old and is later than when
//! the target was last left or damped, so the rotator never moves straight
//! back onto a login on a reading from before it left it; and the target's
//! per-model weeks of its current week are known, with none at `--week-at`
//! (issues #3347, #3706, #3707 and #3724), so a used-up model week the
//! rotator never saw is not moved onto.
//!
//! The move is the decision that chose the candidate, with the cycle's
//! `Extra` as it was then, so the gate under the lock decides the same move
//! again (`Extra::unconfirmed`). When it stands, it comes before the credit
//! fallback of #3873 ([`settle`]); since issue #3965 that is a cycle in which
//! no other candidate's read answered. The reads the gate made after it kept
//! the move stay in the restored measurement, and the candidate's own
//! rejection line is dropped, since the move onto it goes ahead (round 12,
//! minors 4 and 5). The swap line says the
//! move is unconfirmed. The swap record is written from the reading that
//! line shows (`Seen::used`), and the capacity file, the no-room marks and
//! `live_room` record that login as read nothing (`Seen::recorded`). No
//! read, retry or timer is added.
use super::super::cycle::Ctx;
use super::super::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use super::super::decide::target_confirm::Unconfirmed;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::observe::{Measurement, Snap, model_evidence};
use super::super::sign_in_end::live_ending;
use super::made_read;
use super::reread::{cannot_run, taken_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use std::collections::BTreeSet;

/// A candidate the gate may fall back on: the decision that chose it, the
/// cycle's `Extra` before it was handled, and how old the reading the
/// decision used for it was, in seconds.
pub(super) struct Kept {
    m: Measurement,
    extra: Extra,
    to: ProfileName,
    /// When the reading the decision used was taken.
    at: i64,
    age: u64,
    /// The move needs a refused read in the cycle: the live login is a
    /// spent credit login that does not have to be left on its own 429.
    credit: bool,
}

/// The move the gate falls back to, why it is unconfirmed, and where the
/// candidate's rejection line is in the gate's lines, when it has one.
pub(super) struct Fallback {
    kept: Kept,
    why: Unconfirmed,
    line: Option<usize>,
}

/// The decision `m` that chose `to`, whose probe is `p`, and the cycle's
/// `extra` then, kept before `to` is handled. Only while the live login
/// cannot run ([`stuck`], `live_credit` saying whether it is a credit
/// login), and the reading the decision used for `to` may stand for the move
/// (module documentation). [`note`] keeps the candidate with the most recent
/// such reading. `left_or_damped` is when `to` was last left or damped.
pub(super) fn before(
    ctx: &Ctx,
    live_credit: bool,
    (m, extra): (&Measurement, &Extra),
    (to, p): (&ProfileName, &Probed),
    left_or_damped: Option<i64>,
) -> Option<Kept> {
    // A spent credit login's move waits for a refusal at [`settle`]: the
    // candidate's own confirming read may be the cycle's first 429.
    if !stuck(m, live_credit, true) {
        return None;
    }
    let t = (ctx.now)();
    let at = taken_at(p, m.measured_at, extra.substitute(to, p))?;
    let recent = t.saturating_sub(LAST_GOOD_MAX_AGE_SECS) <= at
        && at <= t
        && left_or_damped.is_none_or(|d| at > d);
    let (known, full) = model_weeks(ctx, m, to, p, at, t);
    (recent && known && !full).then(|| Kept {
        m: m.clone(),
        extra: extra.clone(),
        to: to.clone(),
        at,
        age: u64::try_from(t - at).unwrap_or(0),
        credit: live_credit && !m.seen.live_exempt,
    })
}

/// Whether the live login of `m` cannot run, so a stay is a certain stop:
/// a live credit login (`live_credit`) when it is spent (`Seen::live_spent`),
/// since a full window is no limit on it; a plan login as `cannot_run` says.
/// A spent credit login takes the move only in a cycle with a refused read
/// ([`settle`], `refused`): otherwise it keeps the rules of #3728. A live
/// login whose own read answered 429 and that has to be left
/// (`Seen::live_exempt`) counts whatever the other reads did (issue #3962).
pub(super) fn stuck(m: &Measurement, live_credit: bool, refused: bool) -> bool {
    m.seen.live_exempt
        || if live_credit {
            m.seen.live_spent && refused
        } else {
            cannot_run(m)
        }
}

/// Whether the live login cannot run whatever its 429: a spent credit
/// login, or a plan login as `cannot_run` says (a limit event, a window
/// at 100%).
fn blocked_or_full(m: &Measurement, live_credit: bool) -> bool {
    if live_credit {
        m.seen.live_spent
    } else {
        cannot_run(m)
    }
}

/// Issue #3962, review finding 1: when the live login of `m` has to be left
/// on its 429 for the age of its last good reading alone, the time of that
/// reading (`i64::MIN` when it has none). A login that cannot run for
/// another reason ([`blocked_or_full`]) keeps the last resort. So does one
/// whose sign-in ends within the margin at the measurement's time (issue
/// #3965, part 1): it is left whatever the swap reason (#3943), and it is
/// never a target, so its one blind move cannot come back to it.
pub(super) fn aged(ctx: &Ctx, snap: &Snap, m: &Measurement, live_credit: bool) -> Option<i64> {
    let name = snap.measured_live()?;
    let ending = live_ending(snap, &ctx.settings, m.measured_at);
    let left = m.seen.live_exempt && !blocked_or_full(m, live_credit) && !ending;
    if !left {
        return None;
    }
    let failed = (&m.probed.as_ref()?.0, m.seen.extra.live_label);
    super::live::last_due(ctx, name, m.measured_at, None, Some(failed))?.aged
}

/// `kept`, unless its reading is no newer than `aged`, the live login's own
/// ([`aged`]): then no unconfirmed move is kept, and `held` says so. The
/// gate writes the stay line for it only when it ends with no move.
pub(super) fn newer(kept: Option<Kept>, aged: Option<i64>, held: &mut bool) -> Option<Kept> {
    match (kept, aged) {
        (Some(k), Some(a)) if k.at <= a => {
            *held = true;
            None
        }
        (k, _) => k,
    }
}

/// Notes the candidate [`before`] kept as the move to fall back on, with
/// why it is unconfirmed, given the reading's age (`None`: its rejection
/// leaves no last resort, so it is not noted), and the index in the
/// gate's lines its rejection line is pushed at next (`line`), if any.
/// Issue #3962: of the candidates noted, the one with the most recent good
/// reading is kept; at equal times, the first.
pub(super) fn note(
    noted: &mut Option<Fallback>,
    kept: Option<Kept>,
    why: impl FnOnce(u64) -> Option<Unconfirmed>,
    line: Option<usize>,
) {
    let newer = |k: &Kept| noted.as_ref().is_none_or(|n| k.at > n.kept.at);
    if let Some(kept) = kept.filter(newer)
        && let Some(why) = why(kept.age)
    {
        *noted = Some(Fallback { kept, why, line });
    }
}

/// The gate's end: `m` and `extra` as they are, or, when a move was noted
/// and `m` makes no move or only the credit fallback's (#3873), that move
/// marked unconfirmed. A noted move comes before the credit fallback; the
/// gate has already dropped one that another candidate's answered read rules
/// out ([`drop_blind`]), so the credit fallback stands in a cycle in which a
/// read answered. Never on a stop request (`stopping`). A restored move
/// keeps every other login's probe as the gate left it in `probes`, with its
/// rejection and label, so a read made after the move was kept is what the
/// cycle records of that login; the candidate's own rejection line is taken
/// out of `lines`.
pub(super) fn settle(
    (m, extra): (Measurement, Extra),
    noted: Option<Fallback>,
    stopping: bool,
    (probes, lines): (&[(ProfileName, Probed)], &mut Vec<String>),
) -> (Measurement, Extra) {
    let moves = match &m.decision {
        Decision::Swap { reason, .. } => *reason != Reason::CreditFallback,
        Decision::Stay | Decision::Alert => false,
    };
    match noted {
        Some(Fallback { kept, why, line })
            if !stopping && !moves && (!kept.credit || extra.refused()) =>
        {
            let (mut m, mut kept_extra, to) = (kept.m, kept.extra, kept.to);
            let other = |n: &ProfileName| *n != to;
            if let Some((_, restored)) = &mut m.probed {
                for (n, p) in restored.iter_mut().filter(|(n, _)| other(n)) {
                    if let Some((_, now)) = probes.iter().find(|(k, _)| k == n) {
                        p.clone_from(now);
                    }
                }
            }
            // `others` is built from the probes: the capacity file and the
            // no-room record take the same later reads.
            for (n, r) in m.others.iter_mut().filter(|(n, _)| other(n)) {
                if let Some((_, now)) = probes.iter().find(|(k, _)| k == n) {
                    *r = now.reading;
                }
            }
            kept_extra
                .rejected
                .extend(extra.rejected.into_iter().filter(other));
            kept_extra
                .labels
                .extend(extra.labels.into_iter().filter(|(n, _)| other(n)));
            if let Some(i) = line.filter(|i| *i < lines.len()) {
                lines.remove(i);
            }
            kept_extra.unconfirmed.insert(to.clone(), why);
            m.seen.unconfirmed = Some((to, why));
            (m, kept_extra)
        }
        _ => (m, extra),
    }
}

/// Issue #3965, part 3: the candidates of `probes` whose probe is a read
/// made in this cycle (`made_read`, at `measured_at`). The API-key profile
/// `key` is left out: its placeholder probe has the shape of a read made in
/// the cycle, but it is never read. The live login is not in `probes`. A
/// failed, refused, timed-out or declined read, and a passive, carried or
/// kept reading, did not answer.
pub(super) fn answered(
    probes: &[(ProfileName, Probed)],
    key: Option<&ProfileName>,
    measured_at: i64,
) -> BTreeSet<ProfileName> {
    let read = |(n, p): &&(ProfileName, Probed)| key != Some(n) && made_read(p, measured_at);
    probes.iter().filter(read).map(|(n, _)| n.clone()).collect()
}

/// Issue #3965, part 3: `noted`, unless a candidate's read answered in the
/// cycle (`answered`, by name) and the noted candidate's own did not. A
/// move onto a candidate whose read failed is then made on an earlier
/// cycle's reading while the cycle's reads show the endpoint answering, so
/// it is dropped: the credit fallback is taken when its own rules take it,
/// and otherwise the stay or ALERT the cycle gives stands. A candidate whose own read
/// answered in the cycle, and whose confirming read was then refused or ran
/// out of time, is moved onto on that cycle's reading, and is kept.
pub(super) fn drop_blind(
    noted: Option<Fallback>,
    answered: &BTreeSet<ProfileName>,
) -> Option<Fallback> {
    noted.filter(|f| answered.is_empty() || answered.contains(&f.kept.to))
}

/// Whether the target's counted model weeks are known
/// (issue #3347), and whether one reaches `--week-at`. They are known when
/// one is in its probe with a reset still to come, or in its stored reading
/// (`model_evidence::stored_for`, which counts a standing record of a limit
/// on one model, issue #3706). Issue #3707: also when its probe is a reading
/// the rotator made that reported none, so none is spent. Issue #3724: also
/// when its probe read nothing in this cycle and the reading the watch kept
/// of it ([`kept_none`]) is one the rotator made that reported none, taken
/// no earlier than `used_at`, the time of the reading the decision used.
fn model_weeks(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    p: &Probed,
    used_at: i64,
    now: i64,
) -> (bool, bool) {
    let threshold = f64::from(ctx.settings.week_at);
    let current = |w: &UsageWindow| {
        w.resets_at.is_some_and(|r| r > now) && w.observed_at.is_none_or(|at| at <= now)
    };
    let unread = p.reading == Reading::Failed || p.unknown || p.still_running;
    // Issue #3707: a reading the rotator made, not the status line's stored
    // one, which may predate per-model weeks (#3347), and that reported none.
    let none = !unread && !p.passive && no_counted_weeks(ctx, p);
    let stored;
    let models: &[UsageWindow] = if unread {
        stored = model_evidence::stored_for(ctx, m, to);
        &stored
    } else {
        &p.windows.week_models
    };
    let kept_none = unread && kept_none(ctx, to, used_at, now);
    let mut counted = models
        .iter()
        .filter(|w| ctx.settings.models.counts_week(&w.label));
    let known =
        ((none || kept_none) && counted.clone().next().is_none()) || counted.clone().any(current);
    let full = counted.any(|w| {
        (current(w) || (!unread && w.resets_at.is_none())) && w.used_percentage >= threshold
    });
    (known, full)
}

/// A probe that reported only omitted weeks also reported no counted
/// weeks. Preserve the distinction from an account whose weeks were cleared.
fn no_counted_weeks(ctx: &Ctx, p: &Probed) -> bool {
    let w = &p.windows;
    (w.model_account.is_none() || !w.week_models.is_empty())
        && !w
            .week_models
            .iter()
            .any(|m| ctx.settings.models.counts_week(&m.label))
}

/// Issue #3724: the reading the watch kept of `to` is one the rotator made
/// (not the status line's), with figures and no per-model week (the #3707
/// rule), taken no later than `now` and no earlier than `used_at`. The
/// one-shot `rotate` keeps no reading.
fn kept_none(ctx: &Ctx, to: &ProfileName, used_at: i64, now: i64) -> bool {
    let Some((at, p)) = ctx.stored.kept(to) else {
        return false;
    };
    let w = &p.windows;
    let figures = w.session.is_some() || w.week.is_some();
    let none = no_counted_weeks(ctx, p);
    !p.passive && !p.carried && figures && none && used_at <= at && at <= now
}
