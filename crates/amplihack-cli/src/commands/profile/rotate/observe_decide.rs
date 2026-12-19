//! Step 5 of a cycle: the overflow-aware decision on the cycle's probes (from `observe.rs`), with the
//! cycle's [`Extra`] (#2910), on the one target rule; what it saw goes to [`Measurement::seen`].
//! Passes share one model-usage snapshot; history is read at `Extra::for_cycle` (#3867).

use super::super::cycle::Ctx;
use super::super::damp::hold_end::{self, Facts};
use super::super::damp::{counted, damp, high_use, is_failed_probe_swap};
use super::super::damp::{keep_for_home_key, keep_on_429, must_leave};
use super::super::decide::session_room;
use super::super::decide::target::{self, NoMove};
use super::super::decide::target_seen::{self, Extra, reading_used, stored_full};
use super::super::decide::{Decision, Measured, Probed, Reading, Reason};
use super::super::log::msg;
use super::super::overflow::{OverflowInput, Tag, near};
use super::super::settings::credit_fallback_hook as fallback;
use super::super::spend_blocks::{OverflowBlock, kind_label};
use super::super::{credit_pointer::pointable, key_check, sign_in_end};
use super::{Measurement, Snap, affinity, live_model_week as week};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use amplihack_utils::organisation_affinity::Affinity;

#[path = "observe_lift.rs"]
mod lift_blocks;
#[path = "observe_passes.rs"]
mod passes;

/// The reading of a login with an active recorded block: no room (issue
/// #2890, `overflow_blocked::no_room`).
const NO_ROOM: Reading = Reading::Exhausted {
    session: None,
    week: None,
};

/// [`decide_measured`] with the cycle's `extra`. A candidate whose probe said nothing and that has
/// a last good reading is decided on it; it stays unknown, so it keeps work off the API key, and
/// its probe (in `probed`, `others`, the history and the capacity file) is never changed.
pub(in crate::commands::profile::rotate) fn decide_with(
    ctx: &Ctx,
    snap: &Snap,
    mut probe: Probed,
    mut probes: Vec<(ProfileName, Probed)>,
    measured_at: i64,
    extra: &Extra,
) -> Result<Measurement, ProfileError> {
    let s = &ctx.settings;
    let mut ledger = super::super::spend_blocks::model_check::load(ctx, &extra.model_accepted)?;
    let t = (ctx.now)();
    let live_name = snap.measured_live();
    let mut extra = extra.clone();
    let known = extra.model_evidence.get_or_insert_with(|| {
        let names = live_name
            .into_iter()
            .chain(probes.iter().map(|(name, _)| name));
        super::model_evidence::snapshot(ctx, snap, names, t).into()
    });
    let model_probes = live_name
        .map(|name| (name, &mut probe))
        .into_iter()
        .chain(probes.iter_mut().map(|(name, p)| (&*name, p)));
    super::model_evidence::apply(
        ctx,
        snap,
        known,
        model_probes,
        ledger.as_ref(), // Issue #3706: the high-water marks and the model records.
        measured_at,
        t,
    );
    // Issues #3505, #3277, #3537, #3568: blocks this cycle shows have ended.
    if let Some(l) = ledger.as_mut() {
        let at = (measured_at, t);
        lift_blocks::lift_ended(l, snap, (&probe, &probes), &extra.accepted, at);
    }
    // Issue #3181: a reading below the window's highest is decided at that highest; probes stay.
    let high = ledger.as_ref().map(|l| &l.high_water);
    let floor = |n: &ProfileName, p: Probed| match high {
        Some(h) => h.floor(n.as_str(), &p, t),
        None => p,
    };
    let mut measured: Vec<Measured> = probes
        .iter()
        .map(|(name, p)| {
            let used = Probed {
                reading: reading_used(&extra, name, p),
                ..p.clone()
            };
            Measured::new(name.clone(), &floor(name, used)).elsewhere(&extra.live_elsewhere)
        })
        .collect();
    // The standing recorded block on a login (issue #3105's one test): its own, or the API key's.
    let active_block = |n: &ProfileName| {
        let l = ledger.as_ref()?;
        target::standing_block(&l.overflow_blocked, n, t).or_else(|| {
            l.platform_block
                .as_ref()
                .filter(|b| snap.platform() == Some(n) && t < b.until)
                .map(|b| (b.until, kind_label(&b.reason)))
        })
    };
    let blocked = |n: &ProfileName| active_block(n).is_some();
    let on_overflow =
        super::live_name(&snap.live).is_some_and(|n| snap.overflow.iter().any(|e| &e.name == n));
    // Issues #2218, #3808: excluded and ownership-proven ended logins
    // have no room. Keep the actual probe for reporting.
    let raw = if snap.ended_owner.is_some() {
        Probed::excluded()
    } else {
        live_name.map_or_else(|| probe.clone(), |n| floor(n, probe.clone()))
    };
    let overflow = snap.decision_overflow();
    let is_overflow = |n: &ProfileName| overflow.iter().any(|e| &e.name == n);
    let plan_live = live_name.is_some_and(|n| !is_overflow(n) && !blocked(n));
    let limits = ledger.as_ref().map(|l| &l.model_limits);
    let j = week::judge(s, raw, plan_live, live_name, limits, t); // Issues #3799, #3885.
    let (decided, due_models, removed) = (j.probe, j.due_models, j.removed);
    // Issue #3538: a plan candidate whose probe failed, with no active block, that its newest
    // stored reading shows full until a reset still ahead counts as measured and full.
    let skip = |n: &ProfileName| blocked(n) || is_overflow(n) || Some(n) == live_name;
    let full = stored_full::apply(&mut measured, &extra.full, skip);
    let live_over = live_name.is_some_and(is_overflow);
    // E11: a live plan login under an active block has no room whatever it reads: no margin, may cross.
    let live_blocked = live_name.is_some_and(|n| !is_overflow(n) && blocked(n));
    let live_reading = if live_blocked {
        NO_ROOM
    } else {
        decided.reading
    };
    let room = target::live_room(&decided.reading, live_blocked);
    let uncounted_room = target::live_room(&j.uncounted, live_blocked); // #3885: fallback, #3860.
    let by = (on_overflow, probe.reading == Reading::Failed);
    let may_cross = passes::crosses(s, by, &live_reading, room);
    // Issue #3885: per-token logins and the #3862 pointer cross as the uncounted reading may.
    let uncounted = if live_blocked { NO_ROOM } else { j.uncounted };
    let paid_cross = may_cross && passes::crosses(s, by, &uncounted, uncounted_room);
    // Issue #3627: a spend-limit reading leaves out a plan login or the API
    // key, never a credit login; only a declined call does that.
    let credit = |n: &ProfileName| {
        overflow
            .iter()
            .any(|e| &e.name == n && e.tier != PLATFORM_TIER)
    };
    let source = snap.source_org(); // #3867, #3885: the logins a move crosses to.
    let far = |c: &Measured| Affinity::between(source, snap.org_of(&c.name)) == Affinity::Crossing;
    // #3885: the logins it would leave again for the same model, kept out as `Passes::decide` says.
    let live_m = live_name.map(|n| Measured::new(n.clone(), &decided));
    let own = live_m.is_some_and(|m| near::live_is_room(s, &near::named_apart(s, &m)));
    let tiers = overflow.iter().any(|e| !blocked(&e.name)); // Off a live plan login.
    let plan = |c: &Measured| plan_live && !is_overflow(&c.name) && !blocked(&c.name);
    let back = match own || tiers {
        true => week::way_back(s, &measured, plan, (limits, t)),
        false => Vec::new(),
    };
    let paid_far = |c: &Measured| is_overflow(&c.name) && !paid_cross && far(c);
    let short =
        |c: &Measured| !is_overflow(&c.name) && ctx.live_series.runs_out(live_name, c, s, t); // #3977
    let no_target = |c: &Measured, due: &[String]| {
        let spent = (c.spend_limit && !credit(&c.name)) || week::sideways(s, due, c) || short(c);
        spent || paid_far(c) || blocked(&c.name) || extra.keeps_out(&c.name)
    };
    // An unreadable ledger already failed closed; only a missing ledger has no blocks.
    let swapped_at = ledger.as_ref().and_then(|l| l.swapped_at);
    let platform_block = ledger.as_ref().and_then(|l| l.platform_block.clone());
    let mut blocks = ledger
        .as_ref()
        .map(|l| l.overflow_blocked.clone())
        .unwrap_or_default();
    // #3627, #3768: a credit login in `Extra::kept_out` has no room this cycle (in memory only).
    let none = || OverflowBlock::spend_limit_until(t, t.saturating_add(1));
    for n in extra.kept_out() {
        blocks.entry(n.to_string()).or_insert_with(none);
    }
    // Issue #3885: for the overflow rule, a login with no way back has no room.
    let mut closed = blocks.clone();
    for n in &back {
        closed.entry(n.to_string()).or_insert_with(none);
    }
    let (unmeasured_plan, refused) = (snap.unmeasured_plan(), snap.refused_plan());
    let regains_first = extra.regains_first.clone(); // #3860: `fresh_regain::kept`.
    let input = OverflowInput {
        settings: s,
        live_name,
        live: &decided,
        candidates: &measured,
        unmeasured_plan: &unmeasured_plan,
        refused: &refused,
        overflow: &overflow,
        blocks: &blocks,
        platform_block: platform_block.as_ref(),
        live_projected: ctx.live_outlook.as_ref().and_then(|o| {
            let mine = live_over && live_name == Some(&o.name) && !snap.platform_live();
            (mine && o.basis == super::super::fresh::live::Basis::Projected).then_some(o.session)
        }),
        regains_first: regains_first.as_ref(),
        live_counted: !j.on_aggregate, // #3885: `judge` reads a counted week as measured.
        swapped_at,
        now: t,
    };
    let passes = passes::Passes {
        snap,
        measured: &measured,
        models: (&due_models, &j.prefer),
        out: &no_target,
        may_cross,
        back: &back,
        own,
        credit_unread: (snap.candidates.iter())
            .any(|n| credit(n) && !blocked(n) && !measured.iter().any(|m| &m.name == n)),
    };
    let p = passes.decide(input, &closed);
    let (verdict, eligible, input, credit_wait) = (p.verdict, p.eligible, p.input, p.credit_wait);
    // #2211: this cycle's outlook, for this live plan login only. A projected or substituted figure
    // never makes a confirmed crossing (`affinity::with_outlook`), and `live::with_outlook` takes
    // from it only a threshold swap or the ALERT. The rules for leaving an overflow profile do not
    // read the live session figure, so it changes nothing there.
    let outlook = ctx
        .live_outlook
        .as_ref()
        .filter(|o| !snap.platform_live() && !live_over && live_name == Some(&o.name));
    // #3750, #3879: a failed live read takes the outlook first, keeping its `projected` swap.
    let due = |v| sign_in_end::live_due(snap, &input, v, &live_reading, &measured, &eligible);
    let failed_read = live_reading == Reading::Failed;
    let verdict = if failed_read { verdict } else { due(verdict) };
    let alert_before = verdict.decision == Decision::Alert;
    let verdict = match outlook {
        None => verdict,
        Some(o) => affinity::with_outlook(snap, &input, verdict, o, &measured, &eligible),
    };
    let mut verdict = if failed_read { due(verdict) } else { verdict };
    let lasts = |c: &Measured| !short(c) || s.credit_fallback.is(&c.name); // #3977: on credits.
    let out = |c: &Measured| extra.keeps_out(&c.name) || (!may_cross && far(c)) || !lasts(c);
    let read = |n: &ProfileName| fallback::read_of(&probes, &extra, n); // #3965: failed reads.
    let live_short = live_name.is_some_and(|n| short(&Measured::new(n.clone(), &decided)));
    let unread: Vec<ProfileName> = unmeasured_plan.iter().chain(&refused).cloned().collect();
    let cy = fallback::Cycle {
        live: live_name,
        live_marked: on_overflow || live_over,
        live_room: uncounted_room.unless_short(live_short), // #3977: room that cannot last.
        live_evidence: passes::live_evidence(ctx, live_name, uncounted_room, limits, &probe, t),
        live_spend_limit: probe.spend_limit,
        live_ended: snap.ended_owner.is_some(),
        unread: &unread,
        skips: &snap.skips,
        linked: snap.linked_session.as_ref(),
        measured: &measured,
        overflow: &is_overflow,
        block: &active_block,
        kept_out: &out,
        read: &read,
        now: t,
    };
    let fb = fallback::apply(&mut verdict.decision, s, &cy);
    // #3879 rulings: on the credit fallback, or a login whose sign-in is ending, a 429 counts.
    let ending = sign_in_end::live_ending(snap, s, measured_at);
    let exempt = live_name.is_some_and(|n| s.credit_fallback.is(n)) || ending;
    let (label, live_label) = (extra.live_label.filter(|_| !exempt), extra.live_label);
    // A spend limit on a live overflow profile counts through its block; a 429 neither (#3879).
    let failed = if live_over && probe.spend_limit {
        ctx.failed_live
    } else {
        counted(ctx.failed_live, &probe.reading, label)
    };
    // Issue #2820: the failed-probe rules read the live reading the decision
    // used. A blocked live login's is no room (E11), which is evidence, so a
    // failed live probe neither damps the move off it nor keeps it for the home key.
    let before = &verdict.decision; // #3879: what `damp` was given
    let (decision, note, evidence) = damp(
        verdict.decision.clone(),
        &live_reading,
        failed,
        swapped_at,
        t,
        s,
        |swapped_at| high_use::known_high(&ctx.live_series, high?, live_name?, swapped_at, t, s),
    );
    let (decision, note) = keep_on_429(before, decision, note, &live_reading, label);
    // The key file, read only here by the strict reader, never keeps a login whose sign-in ends.
    let keyed = is_failed_probe_swap(&decision, &live_reading) && !snap.platform_live() && !ending;
    let home_key = keyed
        .then(|| key_check::reachable(&ctx.home))
        .and_then(Result::ok);
    let (decision, note) = keep_for_home_key(decision, note, home_key, &live_reading);
    let stay = |_: &String| verdict.credit_available && decision == Decision::Stay;
    let declined = verdict.model_declined.or(removed.filter(stay)); // #3689, #3799.
    let note = note
        .or_else(|| declined.map(|m| msg::model_declined(live_name, &m)))
        .or_else(|| sign_in_end::no_target(snap, s, t, &decision));
    // D15: a relief move onto a login past a threshold is a plan-room swap.
    let decision =
        affinity::above_ceiling::relief(s, decision, &measured, verdict.above_ceiling.as_ref());
    // A damped move off credits is a stay on them.
    let tag = match (&decision, verdict.tag) {
        (Decision::Stay, Some(Tag::Out)) => Some(Tag::On),
        (_, tag) => tag,
    };
    let mut seen = target_seen::build(snap, extra, &probes, &blocks, s.target_week_max, t);
    seen.extra.full.retain(|n, _| full.contains(n));
    // Issue #3538: plan logins passed over at --session-at, for their lines.
    if Tag::on_overflow(tag) {
        let live = live_name.filter(|_| !live_over && !live_blocked);
        let live = live.map(|n| Measured::new(n.clone(), &decided));
        let plan = measured
            .iter()
            .filter(|c| !is_overflow(&c.name) && !blocked(&c.name));
        seen.extra.near = target::near_names(s, live.iter().chain(plan));
    }
    if matches!(
        decision,
        Decision::Swap {
            reason: Reason::FailedProbe,
            ..
        }
    ) {
        seen.failed_probe_use = evidence;
    }
    // Issue #3489: a swap decided on the outlook that a failed live re-read's high-use evidence
    // gave ends its line with that evidence. The outlook stands for the whole cycle, so the target
    // gate's and the revalidation's decisions keep it.
    if matches!(decision, Decision::Swap { .. })
        && let Some(e) = outlook.and_then(|o| o.evidence.clone())
    {
        seen.failed_probe_use = Some(e);
    }
    // Issue #2820, kept by the #3848 ruling: a live plan login with a
    // standing block cannot run, so when no candidate is confirmed it may be
    // left for one whose read failed, on a recent reading (`fresh_unconfirmed`).
    seen.live_blocked = live_name
        .filter(|_| !on_overflow && live_blocked)
        .and_then(active_block);
    let leave = must_leave((exempt, ending), &probe.reading, live_label, &decision);
    (seen.may_cross, seen.credit_fallback, seen.live_exempt) = (may_cross, fb, leave); // #3867.
    let facts = (&input, &measured[..], &eligible[..]); // Issue #3733.
    let free = live_name.is_none_or(|n| !blocked(n)); // #3885: blocked is never fresh.
    seen.live_fresh = free && week::fresh_apart(&probe, &uncounted, snap.platform_live());
    let named = seen.credit_fallback.pointer.clone(); // Issue #3987.
    let to = pointable(ctx, snap, facts, (paid_cross, named.as_ref()), &decision)?;
    seen.credit_pointable = to.filter(|_| !seen.live_fresh);
    let facts = Facts {
        ledger: ledger.as_ref(),
        live: live_name.filter(|_| !on_overflow && live_blocked),
        probe: &probe.reading,
        failed,
        swapped_at,
        now: t,
        evidence: seen.failed_probe_use.is_some(),
    };
    seen.hold_ended = hold_end::cause(&facts, &decision, s); // #3663, #3728: what ended the hold.
    (seen.passed, seen.session_line) = (verdict.passed, verdict.session_line); // #3558, #3736.
    (seen.live_spent, seen.move_due) = (verdict.live_spent, verdict.move_due);
    (seen.credit_available, seen.model_way) = (verdict.credit_available, verdict.model_way.clone());
    // #3758, #3799; #3885: judged on the aggregate reading when a counted model's week is apart.
    (seen.serve_way, seen.live_judged) = (verdict.serve_way.clone(), plan_live && j.on_aggregate);
    seen.model_counted = j.note.filter(|_| matches!(decision, Decision::Swap { .. })); // #3885
    seen.above_ceiling = verdict.above_ceiling.clone(); // #3860.
    seen.credit_wait = credit_wait; // #3885: the walk reads on.
    if decision == Decision::Alert {
        // Why no move: on the logins the rotator may move to (plan logins it may reach by
        // organisation, a blocked one with no room), and on the live figures the ALERT came from.
        let movable: Vec<Measured> = measured
            .iter()
            .filter(|c| !is_overflow(&c.name))
            .filter(|c| may_cross || !far(c))
            .map(|c| Measured {
                reading: if blocked(&c.name) { NO_ROOM } else { c.reading },
                ..c.clone()
            })
            .collect();
        let why_live = match outlook {
            Some(o) if !alert_before => o.reading(),
            _ => live_reading,
        };
        let fits = seen.logins.values().any(|st| st.fit.is_ok());
        let why = target::no_move(s, &why_live, &movable, swapped_at, t).elsewhere(room, s, fits);
        let live = (&why_live, &decided, on_overflow, live_blocked); // Issue #1906.
        seen.why = Some(match verdict.live_kept {
            true => NoMove::live_above(uncounted_room), // Issue #3860: the live login's own room.
            false => session_room::stay(s, live, &movable, t, why),
        });
    }
    let others = probes.iter().map(|(n, p)| (n.clone(), p.reading)).collect();
    // `probed` is always `Some` here: `Room::of` treats `None` (test stubs only) as clean.
    Ok(Measurement {
        live: probe.reading,
        others,
        probed: Some((probe, probes)),
        decision,
        note,
        failed,
        tag,
        new_blocks: verdict.new_blocks,
        next_plan_reset: verdict.next_plan_reset,
        unknown_plan: verdict.unknown_plan,
        key_held: verdict.key_held,
        overflow_held: verdict.overflow_held,
        measured_at,
        fresh_lines: Vec::new(),
        seen,
    })
}
