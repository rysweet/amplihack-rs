//! One rotate cycle: prototype check, lock and recover, identify, read end
//! times and measure (unlocked), decide, revalidate, swap and record. See
//! "Rotate cycle" in docs/reference/profile-command.md.

use super::alert::{
    alert, alert_key, alert_once, budget_declined, is_budget_decline, refusal_kind,
};
use super::capacity::Room;
use super::decide::{Decision, target_msg};
use super::fresh::{self, Reread};
use super::identify::excluded_offline::{exclude_paused, unproven_live};
use super::ledger::RotateLedger;
use super::log::{cycle_shown, msg, shown, shown_of};
use super::observe::{Measurement, Snap, live_name, platform_reason};
use super::overflow::Tag;
use super::overflow_record::{
    self, note_home_key, note_live, note_move, note_per_token, refuse_key, stay_note, target_check,
};
use super::pin::{self, Gate as PinGate}; // the switch-hold gate
pub use super::prelude::prototype_guard;
use super::prelude::{Prelude, locked_prelude, shared_live::read_again};
use super::revalidate::{self, Verdict};
use super::settings::credit_fallback_hook::stay_room as credit_stay_room;
use super::swap::{self, Source};
use super::swap_check::credit_link_words as words;
use super::{credit_pointer, dry_run::dry_run, held::held_cycle, identify::LiveId};
use super::{history, spend_blocks::model_check};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::{config::hold_shared_reads, kit::now};
use crate::commands::profile::shared_dirs;
use std::time::Duration;

pub(super) const LOCK_WAIT: Duration = Duration::from_secs(2);
#[path = "cycle_ctx.rs"]
mod ctx;
/// Issue #2909: steps 4 and 5, and what a cycle after an event reads.
#[path = "event_read.rs"]
pub(super) mod event_read;
#[path = "cycle_outcome.rs"]
mod outcome;
#[path = "cycle_record.rs"]
mod record;
pub use ctx::Ctx;
use event_read::measure_and_decide;
pub use outcome::{CycleOutcome, Mode};
/// Steps 4 and 5 of a cycle: measure, then decide.
pub(super) type MeasureFn = fn(&Ctx, &Snap) -> Result<Measurement, ProfileError>;

/// Record the cycle's end, measurement time, overflow tag and room reading.
/// Unmeasured cycles pass `live_room: None`, which readers treat as no room.
pub(super) fn save(
    ctx: &Ctx,
    l: &mut RotateLedger,
    o: CycleOutcome,
    t: i64,
    measured_at: Option<i64>,
    tag: Option<Tag>,
    live_room: Option<bool>,
) -> Result<(), ProfileError> {
    overflow_record::record(&ctx.rs, l, o.as_str(), t, measured_at, tag, live_room)
        .inspect(|()| super::prelude::shared_live::stage(ctx, l.live.as_deref(), t)) // #3157
}

/// One cycle, then any shared live record it left and has not written (#3157).
pub fn run_cycle(ctx: &mut Ctx, mode: Mode) -> Result<CycleOutcome, ProfileError> {
    let out = cycle_steps(ctx, mode);
    super::prelude::shared_live::flush(ctx);
    out
}

fn cycle_steps(ctx: &mut Ctx, mode: Mode) -> Result<CycleOutcome, ProfileError> {
    let _shared = hold_shared_reads(); // #3695: one read of the shared exclude file per cycle
    // Issue #1962: set for each run, so a real cycle never inherits it.
    (ctx.read_only, ctx.watch) = (mode == Mode::DryRun, mode == Mode::Watch);
    if mode == Mode::DryRun {
        return dry_run(ctx);
    }
    // Issue #3962: the projection looks ahead by the time between cycles.
    ctx.live_series.begin_cycle((ctx.now)());
    // Step 3: recover and identify under the lock.
    let (mut out, prelude) = locked_prelude(ctx, mode == Mode::OneShot, true)?;
    let (lock, state, mut first) = match prelude {
        Prelude::Ready { lock, state, first } => (lock, state, *first),
        Prelude::LockBusy => {
            out.emit(now(), msg::LOCK_BUSY);
            return Ok(CycleOutcome::Skipped);
        }
        Prelude::AutoSwitchInconsistent => {
            let line = msg::AUTO_SWITCH_INCONSISTENT;
            alert(ctx, &mut out, "auto-switch", None, line)?;
            return Ok(CycleOutcome::Alerted);
        }
        Prelude::Inconsistent(reason) => {
            let line = msg::inconsistent(&reason);
            alert(ctx, &mut out, "inconsistent", None, &line)?;
            return match mode {
                Mode::Watch => Ok(CycleOutcome::Alerted),
                _ => Err(ProfileError::RotateInconsistent(reason)),
            };
        }
        Prelude::LiveUnusable { kind, live, line } => {
            alert(ctx, &mut out, kind, live.as_ref(), &line)?;
            if kind == "account_mismatch" && mode != Mode::Watch {
                let reason = line.strip_prefix("ALERT: swap refused: ").unwrap_or(&line);
                return Err(ProfileError::RotateRefused(reason.into()));
            }
            return Ok(CycleOutcome::Alerted);
        }
        // Issue #1962: every cycle, and nothing is saved over the ledger.
        Prelude::LedgerUnreadable { line } => {
            out.emit(now(), &format!("ALERT: {line}"));
            return Ok(CycleOutcome::Alerted);
        }
        // Issue #1693: the prelude already wrote the guidance.
        Prelude::Guided => {
            let mut l = ctx.rs.load_ledger()?.unwrap_or_default();
            save(ctx, &mut l, CycleOutcome::Alerted, now(), None, None, None)?;
            return Ok(CycleOutcome::Alerted);
        }
    };
    // Issue #1691: a pin stops the cycle before measuring (an end time, #3750, is
    // still read). It wins over every overflow rule (#1606), not a login that cannot serve (#3981).
    let (pin_live, at) = (live_name(&first.live), (ctx.now)());
    let out_map = pin::unserving(&ctx.rs, &first.pin, pin_live, &ctx.limited, at); // #3981
    let (line, held) = match pin::gate(&first.pin, pin_live, &out_map) {
        PinGate::Open => (None, false),
        PinGate::Ignored(line) => (Some(line), false),
        PinGate::Held(line) => (Some(line), true),
    };
    if let Some(line) = &line
        && ctx.last_gate.as_ref() != Some(line)
    {
        out.emit(now(), line);
    }
    ctx.last_gate = line;
    if held {
        held_cycle(ctx, &mut out, lock, &state, &first)?;
        return Ok(CycleOutcome::Held);
    }
    super::prelude::unlock_and_read_sign_in_ends(ctx, &mut out, &mut first, lock); // #3750
    // Issue #2218: an unreadable exclude list pauses rotation.
    if let Some(alert) = exclude_paused(&ctx.store, |w| out.emit(now(), w)) {
        out.emit(now(), &format!("ALERT: {alert}"));
        return Ok(CycleOutcome::Alerted);
    }
    // Steps 4 and 5: measure without the lock, then decide. `claude` is
    // looked for only when a read falls back to it (issue #1844).
    let measuring = std::time::Instant::now();
    ctx.live_outlook = None;
    let m = match ctx.measure {
        Some(stub) => stub(ctx, &first)?,
        None => measure_and_decide(ctx, &first)?,
    };
    if ctx.stopping() {
        return Ok(outcome::stopped(&mut out, &m)); // #3782: no cycle or decision line
    }
    // Issues #2211, #1870: before `failed_live` moves on, so it is counted once.
    let m = fresh::live::step(ctx, &first, m)?;
    if ctx.stopping() {
        return Ok(outcome::stopped(&mut out, &m)); // #3782: a stop in the live re-read
    }
    // Issue #2889: live figures as decided, candidates' as measured; the re-read lines follow.
    // Issue #3702: computed once; the swap line takes its live part from here.
    let (live_shown, others_shown) = cycle_shown(ctx, &first, &m, (ctx.now)());
    let (name, platform) = (live_name(&first.live), first.shown_platform());
    let line = msg::cycle(name, &live_shown, &others_shown, platform)
        + &super::sign_in_end::cycle_entries(&first); // Issue #3750.
    ctx.probe_whys.emit(&mut out, now(), (&first, &m), &line); // Issue #3778.
    let m = fresh::gate(ctx, &first, read_again(ctx, &first, m)?, Reread::Allowed)?; // #3157
    let m = super::spend_blocks::credit_entry::check(ctx, &first, m, &mut out)?; // #3627
    // Issue #2909: what a later event cycle may take figures from; #3706: as measured.
    let kept = super::observe::model_evidence::measured(ctx, &first, m.probed.as_ref());
    ctx.stored.keep_cycle(&first, kept.as_ref(), m.measured_at);
    ctx.stored.note_tried(&m.seen.extra, m.measured_at); // Issue #4031.
    ctx.identity_budget.exclude_measurement(measuring.elapsed());
    // Issues #3181, #3514: a swap the live login needs is never rejected for the budget.
    if matches!(m.decision, Decision::Swap { reason, .. } if reason.live_needs_it()) {
        ctx.identity_budget.waive();
    }
    if ctx.stopping() {
        return Ok(outcome::stopped(&mut out, &m)); // #3782: a stop in the gate or a call
    }
    m.fresh_lines.iter().for_each(|line| out.emit(now(), line));
    ctx.probe_whys.emit_new(&mut out, now(), (&first, &m)); // Issue #3778: re-reads.
    let failed_before = std::mem::replace(&mut ctx.failed_live, m.failed);
    note_home_key(ctx, &mut out, &first);
    // Step 6: revalidate and swap under the lock, held until the swap.
    let Some(lock) = state.try_lock(LOCK_WAIT)? else {
        out.emit(now(), msg::LOCK_BUSY);
        return Ok(CycleOutcome::Skipped);
    };
    // The external rotator may have started while this one measured.
    prototype_guard(ctx.store.root())?;
    let t = now();
    let checked = revalidate::check(ctx, &state, &mut first, &m, failed_before)?;
    if checked.reread {
        out.emit(t, revalidate::REREAD);
    }
    let m = match checked.verdict {
        Verdict::Proceed => m,
        // Issue #1721: only the target changed, and the probes taken chose
        // another; the cycle is now that one. `ctx.failed_live` stays: the
        // live probe, live name and overflow entries are as they were, so
        // `retry.failed == m.failed`. Widen the retry rule, assign it here.
        Verdict::Reconsidered { m, fresh, line } => {
            out.emit(t, &line);
            first = *fresh;
            *super::spend_blocks::credit_entry::hold(ctx, &first, m)
        }
        Verdict::Skip(why) => return record::skipped(ctx, &mut out, &why, m.measured_at, t),
    };
    let (_, others_shown) = shown(&m, first.live_excluded, (ctx.now)());
    let unread = overflow_record::unmeasured(&first, &m.seen, &m.unknown_plan); // Issue #3728.
    let Measurement {
        live,
        others,
        decision,
        note,
        mut tag,
        key_spent,
        next_plan_reset,
        key_held,
        overflow_held,
        measured_at,
        probed,
        seen: saw,
        ..
    } = m;
    ctx.note_decided(saw.why.as_ref(), &saw.credit_fallback); // For behaviour tests only.
    let (spent, kept_above) = (&saw.extra.spent, &saw.extra.kept_above[..]); // #3717, #3860.
    let (probes, accepted) = (probed.as_ref(), &saw.extra.model_accepted);
    let (mut l, unrecorded) = model_check::locked(ctx, &mut out, &first, probes, accepted, t)?;
    key_spent
        .iter()
        .for_each(|n| out.emit(t, &msg::key_spend_limit(n)));
    let limited = live_name(&first.live).is_some_and(|n| saw.extra.limited.contains_key(n));
    // Issue #3867: the fallback's line and room, for the decision the cycle ends with.
    let fb = saw
        .credit_fallback
        .settle(&ctx.settings, live_name(&first.live), &decision);
    fb.line.iter().for_each(|line| out.emit(t, line));
    let room = if first.ended_owner.is_some() {
        // Usage can still answer for an ended login. It cannot establish
        // capacity or turn the no-target recovery ALERT into an advisory.
        Room::Unread
    } else if fb.on_credit {
        credit_stay_room(&saw.extra.limited, live_name(&first.live)) // #3867: on credits
    } else {
        Room::live(probed.as_ref(), &live, first.platform_live(), tag, limited)
    };
    let at = (next_plan_reset, &saw.extra.near[..], &unread[..]); // #3538, #3689.
    let stay_line = stay_note(tag, live_name(&first.live), saw.leave_due(), at);
    let mut swapped = None;
    // Issue #2085: the swap record's time is when the swap finished, not the cycle's `t`,
    // taken before the swap, or the limit-resume hook judges a session stopped between stale.
    let mut swapped_at = t;
    // Issue #2218 (S4): an excluded live login named only by evidence that
    // may be stale is neither moved into that folder nor recorded live.
    let unproven = unproven_live(ctx, &first);
    let outcome = match decision {
        Decision::Swap { to, reason } => 'swap: {
            // Issue #1804: a refusal moves nothing and writes no journal.
            let check = match target_check(ctx, &first, &to) {
                Ok(check) => check,
                Err(why) => {
                    refuse_key(&mut out, &mut l, &to, &why, t);
                    note_live(&mut l, &first, t);
                    tag = None;
                    break 'swap CycleOutcome::Alerted;
                }
            };
            // Issue #2218 (S4): an excluded login moves into its folder only
            // on proof that it is that profile's; otherwise nothing moves.
            if let Some(n) = unproven {
                let key = alert_key("excluded_unproven", Some(n));
                alert_once(&mut out, &mut l, &key, t, &msg::alert_excluded_unproven(n));
                tag = None;
                break 'swap CycleOutcome::Alerted;
            }
            let source = match &first.live {
                LiveId::Known(n) => Source::Profile(n.clone()),
                _ => Source::Adopt,
            };
            let linked = words::standing(&ctx.rs); // Issue #3988, point 7.
            let from = match swap::swap_with(
                &ctx.store,
                &ctx.rs,
                &ctx.home,
                source,
                &to,
                t,
                ctx.identity_reader(),
                Some(&first),
                swap::Mover::rotator(saw.may_cross, ctx.settings.approve_account_moves),
                ctx.exchange.as_ref(),
            ) {
                Ok(from) => from,
                // A refusal repeats each cycle: one ALERT per reason.
                Err(e @ ProfileError::RotateRefused(_)) => {
                    if is_budget_decline(&e) {
                        budget_declined(ctx, &mut out, &e, live_name(&first.live), reason, &to)?;
                    } else {
                        // A login without OAuth is reported once per target.
                        let (kind, live) = if swap::is_no_oauth(&e) {
                            ("no_oauth".to_string(), Some(&to))
                        } else if swap::is_account_mismatch(&e) {
                            ("account_mismatch".to_string(), live_name(&first.live))
                        } else {
                            (refusal_kind(&e), live_name(&first.live))
                        };
                        alert(ctx, &mut out, &kind, live, &format!("ALERT: {e}"))?;
                    }
                    return match mode {
                        Mode::Watch => Ok(CycleOutcome::Alerted),
                        _ => Err(e),
                    };
                }
                Err(e) => return Err(e),
            };
            swapped_at = (ctx.now)();
            swapped = Some([to.clone(), from.clone()]);
            words::emit_after(&mut out, now(), &ctx.rs, linked, &to);
            if first.live_excluded {
                out.emit(now(), &msg::excluded_moving_off(&from));
            }
            let seen = (next_plan_reset, &unread[..], &saw.extra);
            note_per_token(&mut out, &first, tag, &to, seen, check);
            let shown = shown_of(&others_shown, &to);
            let context = (&first, &ctx.settings);
            let line = target_msg::swap_line(&saw, &from, &to, &live_shown, shown, reason, context);
            ctx.note_swap(&mut out, now(), &line, saw.hold_ended);
            saw.model_counted.iter().for_each(|n| out.emit(now(), n)); // #3885
            if let Some(line) = first.affinity_line(&from, &to) {
                out.emit(now(), &line);
            }
            let (off_key, onto_key) = (first.platform_live(), first.platform() == Some(&to));
            note_move(&mut out, tag, &from, &to, at, off_key, onto_key);
            ctx.failed_live = 0;
            ctx.live_series.after_move(&to, probes, measured_at, now()); // #3977
            l = ctx.rs.load_ledger()?.unwrap_or_default();
            CycleOutcome::Swapped
        }
        Decision::Stay => {
            if let Some(n) = &note {
                out.emit(t, n);
            }
            if let Some(line) = &stay_line {
                out.emit(t, line);
            }
            note_live(&mut l, &first, t);
            room.stay(&mut l) // Issue #1907: capacity only on a fresh reading below 100%.
        }
        Decision::Alert => {
            if unproven.is_none() {
                note_live(&mut l, &first, t);
            }
            let (s, held) = (&ctx.settings, (&key_held[..], &overflow_held[..]));
            let reason = || platform_reason(&first, &saw.extra);
            let line = target_msg::alert_line(&first, tag, &live, held, &saw, s, reason);
            let line = credit_pointer::point(ctx, &first, (&saw, room), line)?;
            let key = alert_key(line.key_kind, live_name(&first.live));
            room.alert(&mut out, &mut l, line.kind, &key, t, &line.text)
        }
    };
    super::sign_in_end::alerts(ctx, &mut out, &mut l, &first)?; // Issue #3750.
    credit_pointer::end(ctx, (&mut out, t), outcome, &saw)?; // #3733, #3987, #3997
    let used = saw.used(&others, probed.as_ref().map(|(_, p)| &p[..])); // #3728: swap record.
    record::record(
        ctx,
        &mut out,
        &mut l,
        &record::Done {
            outcome,
            first: &first,
            live: &live,
            others: &saw.recorded(&others), // #2820: an unconfirmed target reads unread.
            used: &used,
            probed: probed.as_ref(),
            measured_at,
            t,
            tag,
            swapped: swapped.as_ref(),
            swapped_at,
            on_credit: fb.on_credit && outcome != CycleOutcome::Alerted,
            limited: &saw.extra.limited,
            resets: (saw.extra.rechecked.as_ref(), &unrecorded), // Issue #4031.
        },
    )?;
    super::prelude::shared_live::release(ctx, lock); // #3157: the record at once
    // Issue #1797: one usage-history line per measured cycle, after the lock.
    if let Some(p) = &probed {
        let root = ctx.store.root();
        history::record(root, &mut out, &first, p, spent, kept_above, measured_at);
    }
    // Issue #1634: session dirs are linked after the lock: a long merge stalls no launch.
    for p in swapped.iter().flatten() {
        shared_dirs::ensure_for(&ctx.store, p);
    }
    Ok(outcome)
}
