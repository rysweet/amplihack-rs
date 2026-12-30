//! What a cycle writes down once its decision is made and any swap has
//! happened: the shared capacity file, the `no_room` entry, the swap-back
//! journal, the ledger's own `last_cycle` and the swap record the
//! limit-resume hook waits for. `cycle.rs` owns the steps that produce it;
//! see "Rotate cycle" in docs/reference/profile-command.md.

use super::super::capacity;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Probed, Reading};
use super::super::ledger::RotateLedger;
use super::super::ledger::high_water::reset_seen::{self, Read};
use super::super::log::Sink;
use super::super::observe::{Probes, Snap, live_name};
use super::super::overflow::Tag;
use super::super::overflow_record::{self, refresh_capacity};
use super::super::plan_room::{self, no_room};
use super::super::settings::Settings;
use super::super::settings::credit_fallback_hook::credit_room;
use super::super::swap_back;
use super::super::swap_record;
use super::{Ctx, CycleOutcome, save};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::limit_model::LimitModel;
use amplihack_utils::rotator_status::swap_record::OverflowTarget;
use std::collections::BTreeMap;

/// Everything a finished cycle measured, decided and did, in the one place
/// where all of it is in hand.
pub(super) struct Done<'a> {
    /// The cycle's verdict, as it is written to `last_cycle.outcome`.
    pub outcome: CycleOutcome,
    /// The snapshot the cycle decided from, taken under the first lock.
    pub first: &'a Snap,
    /// The live login's reading, and the other logins' by name.
    pub live: &'a Reading,
    pub others: &'a [(ProfileName, Reading)],
    /// Issue #3728, point 11: the readings the decision used, before an
    /// unconfirmed target is recorded unread; the swap record is written
    /// from these.
    pub used: &'a [(ProfileName, Reading)],
    /// The probes the readings came from; `None` from a stubbed measure.
    pub probed: Option<&'a Probes>,
    /// When measuring started, epoch seconds.
    pub measured_at: i64,
    /// When the cycle's decision was taken, epoch seconds.
    pub t: i64,
    /// The cycle's overflow tag, after any refusal cleared it.
    pub tag: Option<Tag>,
    /// `[to, from]` when the cycle swapped, in that order.
    pub swapped: Option<&'a [ProfileName; 2]>,
    /// When the swap finished; `t` when none did (issue #2085).
    pub swapped_at: i64,
    /// Issue #3867: the login live after this cycle is the credit fallback,
    /// taken or kept for want of plan room, so it is on credits.
    pub on_credit: bool,
    /// The limit events read at the start of this cycle, by login.
    pub limited: &'a BTreeMap<ProfileName, &'static str>,
    /// Issue #4031: the decision's other inputs, and the records of a limit on
    /// one model that the cycle's readings ended.
    pub resets: (&'a Extra, &'a [(ProfileName, LimitModel)]),
}

impl Done<'_> {
    /// The login that is live after this cycle has room, as the rotator
    /// itself reads it (issue #2857).
    ///
    /// This is the one point where the login the cycle leaves in place and
    /// every reading it took are both in hand. The bit is the rotator's own
    /// answer to the question a waiting step asks (may a retry use this
    /// login), decided by [`plan_room::has_room_under`]: both windows below
    /// 100% and session use below `--session-at`. Since issue #2910 the
    /// target rule (`target::fit`) may move onto a login at or above
    /// `--session-at`: from a live login with no room, by the failed-probe
    /// swap, or from a live login past a threshold once the hold has passed.
    /// After such a move the bit is `false` and a waiting step is not woken
    /// until a cycle reads the new login below `--session-at`. `None` for a
    /// cycle that measured nothing about that login, which every reader
    /// takes as no room.
    ///
    /// Issue #3754: a marked overflow profile left live by the cycle (tag
    /// `in` or `on`) is billed per token, and its plan figures, often at
    /// 100% or unread, say nothing about room. Its room is whether it met no
    /// limit this cycle ([`Done::overflow_target`], issue #3484).
    fn live_room(&self, session_at: u8) -> Option<bool> {
        if self.swapped.is_none() && self.first.ended_owner.is_some() {
            return Some(false);
        }
        let to = self.swapped.map(|[to, _]| to);
        let live = to.or_else(|| live_name(&self.first.live));
        // Issue #3867: room on the credit fallback is that it met no spend
        // limit or credit limit this cycle.
        if self.on_credit {
            return live.map(|n| credit_room(self.limited, n));
        }
        let marked = live
            .filter(|_| Tag::on_overflow(self.tag))
            .and_then(|n| self.first.overflow.iter().find(|e| &e.name == n));
        if let Some(e) = marked {
            return Some(!self.overflow_target(&e.name, e.tier).spend_block);
        }
        // A limit on the plan login left live settles room even if its read failed.
        if live.is_some_and(|n| self.limited.contains_key(n)) {
            return Some(false);
        }
        let reading = overflow_record::live_reading(to, self.live, self.others)?;
        match reading {
            Reading::Failed => None,
            _ => Some(plan_room::has_room_under(reading, session_at)),
        }
    }

    /// How the swap record names `to` at `tier`: it has no room to spend
    /// when it met a limit this cycle, or, for the credit fallback, a spend
    /// limit or credit limit.
    fn overflow_target(&self, to: &ProfileName, tier: u8) -> OverflowTarget {
        let spend_block = if tier == swap_record::FALLBACK_TIER {
            !credit_room(self.limited, to)
        } else {
            self.limited.contains_key(to)
        };
        OverflowTarget { tier, spend_block }
    }
}

/// A cycle that revalidation skipped (`why`, measured from `measured_at`,
/// decided at `t`): its line, and `skipped` in the ledger unless a newer
/// record stands (moved from `cycle.rs` for the line budget, issue #3867).
pub(super) fn skipped(
    ctx: &mut Ctx,
    out: &mut Sink,
    why: &[super::super::revalidate::Changed],
    measured_at: i64,
    t: i64,
) -> Result<CycleOutcome, ProfileError> {
    out.emit(t, &super::super::log::msg::changed(why));
    let mut l = ctx.rs.load_ledger()?.unwrap_or_default();
    // A record written while this cycle measured unlocked (a `profile
    // switch`, or another cycle) is newer than anything this cycle
    // knows. Overwriting it with `skipped` would lose a switch's
    // record, and the held cycles after it would then write a bare
    // `held`, so the limit-resume hook would never wake sessions
    // stopped before the switch (#1691).
    if !super::outcome::newer_than(l.last_cycle.as_ref(), measured_at) {
        let at = Some(measured_at);
        save(ctx, &mut l, CycleOutcome::Skipped, t, at, None, None)?;
    }
    Ok(CycleOutcome::Skipped)
}

/// Writes the cycle's record, under the lock the caller still holds.
pub(super) fn record(
    ctx: &mut Ctx,
    out: &mut Sink,
    l: &mut RotateLedger,
    d: &Done<'_>,
) -> Result<(), ProfileError> {
    // Issue #2218: nothing measured is recorded under an excluded live
    // login's name; it was never probed.
    let recorded_live = live_name(&d.first.live).filter(|_| !d.first.live_excluded);
    // A usage response from an ended login proves no capacity. Keep the
    // response for display, but never offer it to waiting work as room.
    let dead = Probed::excluded().reading;
    let capacity_live = if d.first.ended_owner.is_some() {
        &dead
    } else {
        d.live
    };
    let unreadable = refresh_capacity(
        ctx,
        recorded_live,
        capacity_live,
        d.others,
        d.t,
        d.tag,
        d.first.shown_platform(),
    );
    // Issue #2885: said once, not left as a silent skip.
    ctx.note_keychain(out, d.t, unreadable);
    no_room::record(
        l,
        ctx,
        d.first,
        (capacity_live, d.others),
        d.probed,
        d.measured_at,
    );
    let left = d
        .swapped
        .filter(|_| !d.first.live_excluded && d.first.ended_owner.is_none())
        .map(|[_, from]| (from, d.live));
    // Issue #4031: before damping and the figures kept below, which read the peaks.
    let read = Read {
        at: d.measured_at,
        extra: d.resets.0,
    };
    let named = (d.first, recorded_live, d.probed);
    for line in reset_seen::settle(ctx, l, named, read, d.resets.1) {
        out.emit(now(), &line);
    }
    let (s, m, t) = (&ctx.settings, d.measured_at, d.t);
    for line in swap_back::update(l, s, recorded_live, d.probed, left, m, t) {
        out.emit(now(), &line);
    }
    // Issue #3181: after damping, which compares with the figures kept before.
    if let Some((live_probe, others)) = d.probed {
        let named = recorded_live.map(|n| (n, live_probe));
        for (n, p) in named.into_iter().chain(others.iter().map(|(n, p)| (n, p))) {
            l.high_water.raise(n.as_str(), p, t);
        }
    }
    l.high_water.prune(t);
    // Issue #4026: for `rotate status`.
    l.models_no_room = models_no_room(ctx.settings, d.first, d.probed);
    let at = capacity::recorded_at(d.outcome, d.probed, d.measured_at);
    let live_room = d.live_room(ctx.settings.session_at);
    // Issue #3774: the switch this cycle read the live login again for is
    // done with; a newer switch keeps its own marker.
    if ctx.switch_read.is_some() && l.switch_reread == ctx.switch_read {
        l.switch_reread = None;
    }
    save(ctx, l, d.outcome, now(), Some(at), d.tag, live_room)?;
    // Issue #2085: the record the limit-resume hook waits for, under the lock.
    // Issue #3484: with the target's tier when the snapshot marks it for
    // overflow, so the record says it is billed per token.
    if let Some([to, from]) = d.swapped {
        let tier = d
            .first
            .overflow
            .iter()
            .find(|e| &e.name == to)
            .map(|e| e.tier);
        let tier = tier.or(d.on_credit.then_some(swap_record::FALLBACK_TIER)); // #3867
        // Issue #3706: the target's probe windows, for the models it has no room for.
        let target = d
            .probed
            .and_then(|(_, others)| others.iter().find(|(n, _)| n == to));
        swap_record::after_swap(
            &ctx.rs,
            out,
            from,
            to,
            d.used,
            d.measured_at,
            d.swapped_at,
            (d.first.source_org(), d.first.org_of(to)),
            tier.map(|tier| d.overflow_target(to, tier)),
            (target.map(|(_, p)| &p.windows), ctx.settings.week_at),
            // Issues #3777 and #3851: the move-resume hook acts only on these.
            // Issue #3867: the credit fallback (tier 0) is not a marked
            // overflow profile, so a move onto it stays between plan logins.
            rotator_move(
                d.first,
                from,
                to,
                tier.is_some_and(|t| t > swap_record::FALLBACK_TIER),
            ),
        );
    }
    Ok(())
}

/// Issue #4026: the models `--models` names that no plan login has room for:
/// at least one login's week for the model is at `--week-at`, and none that
/// was read has room for it or no figure for it.
fn models_no_room(s: Settings, snap: &Snap, probes: Option<&Probes>) -> Vec<String> {
    let Some((live, others)) = probes else {
        return Vec::new();
    };
    let plan = |n: &ProfileName| !snap.overflow.iter().any(|e| &e.name == n);
    let live = snap.measured_live().map(|n| (n, live));
    let read: Vec<&Probed> = live
        .into_iter()
        .chain(others.iter().map(|(n, p)| (n, p)))
        .filter(|(n, p)| plan(n) && p.reading != Reading::Failed)
        .map(|(_, p)| p)
        .collect();
    let spent = |p: &Probed, model: LimitModel| {
        let mut weeks = p.windows.week_models.iter();
        weeks.any(|w| {
            LimitModel::parse(&w.label) == Some(model) && w.used_percentage >= f64::from(s.week_at)
        })
    };
    s.models
        .iter()
        .filter(|m| !read.is_empty() && read.iter().all(|p| spent(p, *m)))
        .map(|m| m.noun().to_string())
        .collect()
}

/// Which rotator move the cycle's swap from `from` to `to`, seen in `snap`,
/// is for the swap record. `onto_marked` is a target recorded with a marked
/// overflow tier, 1 or above; the credit fallback at tier 0 is not one. A
/// plan move onto a marked target cannot happen (`plan_move` says neither
/// side is marked), so `onto_marked` only guards the plan field as the
/// record always has.
fn rotator_move(
    snap: &Snap,
    from: &ProfileName,
    to: &ProfileName,
    onto_marked: bool,
) -> swap_record::RotatorMove {
    use super::super::swap::account_moves::{credit_move, plan_move};
    if plan_move(snap, from, to) && !onto_marked {
        swap_record::RotatorMove::Plan
    } else if credit_move(snap, from, to) {
        swap_record::RotatorMove::Credit
    } else {
        swap_record::RotatorMove::None
    }
}

#[cfg(test)]
#[path = "tests_issue_3754_cycle.rs"]
mod tests_issue_3754_cycle;
