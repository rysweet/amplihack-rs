//! The passes of one decision on the cycle's readings, and when the live
//! login may cross organisations (split from `observe_decide.rs` for the
//! line budget). No file, clock or process.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::target::{self, LiveRoom};
use crate::commands::profile::rotate::decide::{Decision, Measured, Reading, needs_swap};
use crate::commands::profile::rotate::fresh::live::last_reading;
use crate::commands::profile::rotate::observe::{Snap, affinity, live_model_week as week};
use crate::commands::profile::rotate::overflow::near::above_room;
use crate::commands::profile::rotate::overflow::{OverflowInput, Verdict};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::settings::live_no_room::{Evidence, judge};
use amplihack_utils::organisation_affinity::{Affinity, Need};
use std::collections::BTreeSet;

/// The reading of a live plan login with a limit event this cycle: no room
/// (issues #2890 and #3997, `overflow_no_room::no_room`).
pub(super) const NO_ROOM: Reading = Reading::Exhausted {
    session: None,
    week: None,
};

/// Whether a move off the live login, read as `r` with `room`, may make a
/// confirmed crossing. Relief crosses only with no room, week use at
/// `--week-at` (#3368), or a failed probe (`failed`) after damping. Session
/// pressure alone and upgrades never cross. The outlook cannot hasten a
/// failed-probe crossing.
pub(super) fn crosses(
    s: &Settings,
    (on_overflow, failed): (bool, bool),
    r: &Reading,
    room: LiveRoom,
) -> bool {
    match Need::of(on_overflow, !on_overflow && needs_swap(s, r)) {
        Need::LeaveOverflow => true,
        Need::Relief => room == LiveRoom::NoRoom || failed || target::week_reached(s, r),
        Need::Upgrade => false,
    }
}

/// What every pass of one decision reads.
pub(super) struct Passes<'a> {
    pub snap: &'a Snap,
    /// The models whose weeks make the move due and those that only rank
    /// (`Judged::due_models`, `Judged::prefer`).
    pub models: (&'a [String], &'a [String]),
    /// Whether a login is no target of its own account, for the due models given.
    pub out: &'a dyn Fn(&Measured, &[String]) -> bool,
    pub may_cross: bool,
    /// A measured move is due off a live login with no room, or one that
    /// cannot last, and a fallback is named: try plan room before it
    /// (`above_ceiling::before_fallback`).
    pub before_fallback: bool,
    /// Issue #3885: the logins with no way back (`live_model_week::way_back`),
    /// and whether the live login is itself room, which alone keeps them out.
    pub back: &'a [ProfileName],
    pub own: bool,
    /// Issue #3885: a credit login that may be a target has no reading yet.
    pub credit_unread: bool,
}

/// What [`Passes::decide`] gives.
pub(super) struct Passed<'i> {
    pub verdict: Verdict,
    /// The eligibility the verdict was made on.
    pub eligible: Vec<bool>,
    /// The input of the overflow rule it was made on.
    pub input: OverflowInput<'i>,
    /// Issue #3885: a login above the ceiling might be taken in place of a
    /// login with no way back once a credit login is read (`Seen::credit_wait`).
    pub credit_wait: bool,
}

impl Passes<'_> {
    /// The verdict of the passes, and what it was made on.
    ///
    /// Issue #3885: the logins of `back` are no target, and read as having
    /// no room (`closed`: the cycle's no-room set with theirs added), while the live login
    /// is itself room. Otherwise they are kept out only when the decision
    /// without them takes a login above the ceiling this cycle
    /// (`above_ceiling::last_resort`). When it does not, they stay targets.
    /// That move needs a per-token move to hold, so a watch cycle that has
    /// read no credit login yet cannot tell (`Passed::credit_wait`).
    pub fn decide<'i>(
        &self,
        input: OverflowInput<'i>,
        closed: &'i BTreeSet<ProfileName>,
    ) -> Passed<'i> {
        let mut credit_wait = false;
        if !self.back.is_empty() {
            let without = OverflowInput {
                no_room: closed,
                ..input
            };
            let (v, eligible) = self.ranked(&without, self.back);
            if self.own || v.above_ceiling.is_some() {
                return Passed {
                    verdict: v,
                    eligible,
                    input: without,
                    credit_wait,
                };
            }
            let mut targets = input.candidates.iter().zip(&eligible);
            let above = targets.any(|(c, ok)| *ok && above_room(input.settings, c));
            credit_wait = self.credit_unread && above && v.decision == Decision::Alert;
        }
        let (verdict, eligible) = self.ranked(&input, &[]);
        Passed {
            verdict,
            eligible,
            input,
            credit_wait,
        }
    }

    /// The decision on `input` with the logins of `back` left out, the
    /// counted models ranked first (`live_model_week::ranked`).
    fn ranked(&self, input: &OverflowInput<'_>, back: &[ProfileName]) -> (Verdict, Vec<bool>) {
        let eligible = |due: &[String]| -> Vec<bool> {
            let out = |c: &Measured| (self.out)(c, due) || back.contains(&c.name);
            input.candidates.iter().map(|c| !out(c)).collect()
        };
        let (snap, may_cross) = (self.snap, self.may_cross);
        let decide = |e: &[bool]| affinity::decide(snap, input, e, may_cross, self.before_fallback);
        let is_overflow = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
        let plan_move =
            |v: &Verdict| matches!(&v.decision, Decision::Swap { to, .. } if !is_overflow(to));
        let group = |n: &ProfileName| Affinity::between(snap.source_org(), snap.org_of(n));
        let pool = |a: &Verdict, b: &Verdict| week::same_pool(&a.decision, &b.decision, group);
        week::ranked(self.models, eligible, decide, (plan_move, pool))
    }
}

/// Issue #3987: why the live login `live` has no room although its read
/// failed (`room` is [`LiveRoom::Failed`]), from its last good reading and
/// its standing step limit records (`live_no_room::judge`); `None` when its
/// room is not unknown or nothing shows it full.
pub(super) fn live_evidence(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
    live: Option<&ProfileName>,
    room: LiveRoom,
    limits: Option<&crate::commands::profile::rotate::ledger::model_limit::ModelLimits>,
    probe: &crate::commands::profile::rotate::decide::Probed,
    t: i64,
) -> Option<Evidence> {
    let live = live.filter(|_| room == LiveRoom::Failed)?;
    let last = last_reading(ctx, live, t);
    let weeks = &probe.windows.week_models;
    judge(&ctx.settings, last.as_ref(), limits, live, weeks, t)
}

/// Issue #3994: the evidence of no room ([`live_evidence`]) that moves the
/// live login after its read failed, as a limit event does (E11). `on` is
/// whether it may apply: a live plan login not kept out this cycle, not the
/// credit fallback, with no ended owner. Its `room` is the decision's.
pub(super) fn failed_read_evidence(
    ctx: &crate::commands::profile::rotate::cycle::Ctx,
    (on, live, room): (bool, Option<&ProfileName>, LiveRoom),
    limits: Option<&crate::commands::profile::rotate::ledger::model_limit::ModelLimits>,
    probe: &crate::commands::profile::rotate::decide::Probed,
    t: i64,
) -> Option<Evidence> {
    let failed = on && probe.reading == Reading::Failed;
    failed.then(|| live_evidence(ctx, live, room, limits, probe, t))?
}

/// Issue #3994: the due models with the model of `ev` added, so the move
/// goes to a plan login with room for it (`live_model_week::sideways`). A
/// session or all-models week adds none.
pub(super) fn with_due_model(mut due: Vec<String>, ev: Option<Evidence>) -> Vec<String> {
    let model = match ev {
        Some(Evidence::ModelWeek(m) | Evidence::Limit(m, _)) => m.noun(),
        _ => return due,
    };
    if !due.iter().any(|d| d.eq_ignore_ascii_case(model)) {
        due.push(model.to_string());
    }
    due
}
