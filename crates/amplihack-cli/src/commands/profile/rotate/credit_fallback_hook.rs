//! Issue #3867: what the cycle does with the credit fallback
//! (`--credit-fallback`), after its own decision and before damping.
//!
//! The order is: plan logins under `--target-week-max`, then plan logins
//! above it that still have session room (issue #3864), then credits. So
//! [`apply`] moves the host onto the fallback, even with its reading full,
//! only when the cycle ends in an ALERT, the live login has no room now (or,
//! issue #3977, cannot last to the next move, `LiveRoom::unless_short`; or,
//! issue #3987, its read failed and its last good reading or a standing limit
//! record shows no room, `live_no_room`), and no other plan login has room. A plan login has room when the cycle's own
//! target rules would take it, apart from the week ceiling: its session is
//! below `--session-at` and at or below `--session-at` minus `--margin`
//! (rule 1 of #1906, `session_room::session_fits`), no window is at 100%, it
//! has no standing block and no rule keeps it out this cycle. A login above
//! the ceiling has room only when the move above the ceiling would take it
//! (`overflow_near::above_room`): it also has no per-model week at or above
//! `--week-at` (issue #3860, review round 8). A login whose
//! room is not known keeps the fallback out: credits are not spent on a
//! guess. Its room is known to be none only from a reading taken in this
//! cycle, or from a stored window whose own reset is still ahead; a last
//! good reading put in place of a failed probe is neither. A reading taken
//! in this cycle with no figures (signed out, not parsed, no week figure) is
//! no room, as the overflow rules treat it. A plan login the cycle did not
//! read at all (skipped for the cycle) is named in the line.
//!
//! Issue #3965, by the maintainer's rulings on #3967: while the live login
//! has no room now, a plan login whose own usage read in this cycle failed
//! ([`Read::Failed`]: refused, failed in transport, on a busy retry lock or
//! with a probe error, whether on the server or on this host, or out of
//! time) does not count as unknown room. A read that failed is no evidence of
//! room. Nor does a candidate the gate's time limit left unread (ruling
//! 7835121944): the cycle rules it out of the last-resort move once another
//! read answered, and nothing in this cycle shows it has room. So the host
//! moves onto the fallback off a login that cannot run, and a stay on a live
//! fallback with no plan room of its own is on credits, as the move was. A
//! plan login with a reading taken in this cycle, or a stored window whose
//! reset is still ahead, is judged on that as before. A plan login measured
//! but not read in this cycle (a stored or carried reading, a walk that
//! ended first, a held retry deadline, a read still running), and one whose
//! read failed for a reason about its account (no label), still count as
//! unknown, as does every such login while the live login has room or its
//! own room is unknown.
//!
//! Only an active spend-limit or credit-limit block, or a spend-limit report
//! from its probe this cycle, keeps the fallback out; a session or week block
//! does not, since a full window is the usual way it fills and credits are
//! what carry it on. The rules that keep any login out this cycle (a
//! declined call, a model it cannot serve, the organisation rule) still
//! apply. A fallback that is also marked overflow is left to the overflow
//! rules. It needs no rule to leave: once a plan login has room, the
//! ordinary relief move takes the host there.
//!
//! While the host is on the fallback for want of plan room, it is on
//! credits, as on a marked credit login (#3484, #3754): the move and each
//! later cycle that stays there record its room as whether such a block is
//! active, not its plan figures ([`Outcome::on_credit`]), and the stay is
//! not a no-capacity ALERT. Every decision gives one line for the log
//! ([`Outcome::line`]): taken, not taken and why, or live and why. Damping,
//! the live re-read, the entry calls and revalidation may still change the
//! decision, so the cycle takes the line and `on_credit` from the decision
//! it ends with ([`Outcome::settle`]): a move that ends as a stay logs and
//! records a stay. A live fallback whose sign-in has ended is left to the
//! cycle's own decision.

use super::super::capacity::Room;
use super::super::decide::session_room::session_fits;
use super::super::decide::target::{Block, LiveRoom, Unfit, fit, standing_block};
use super::super::decide::{Decision, Measured, Reading, Reason, Win};
use super::super::ledger::{RotateLedger, SPEND_LIMIT};
use super::super::overflow::near::above_room;
use super::super::spend_blocks::{CREDIT_LIMIT, kind_label};
use super::Settings;
use super::live_no_room::{Evidence, counts};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::candidates::Skip;
use amplihack_utils::limit_model::LimitModel;
#[path = "credit_fallback_read.rs"]
mod read;
pub use read::{Read, read_of};

/// What the cycle knows, for [`apply`].
pub struct Cycle<'a> {
    /// The live login, if known.
    pub live: Option<&'a ProfileName>,
    /// The live login is a marked overflow profile.
    pub live_marked: bool,
    /// The live login's room now (no room with a standing block, E11).
    pub live_room: LiveRoom,
    /// Issue #3987: why the live login has no room though its read failed.
    pub live_evidence: Option<Evidence>,
    /// The live login's probe reported the spend limit this cycle.
    pub live_spend_limit: bool,
    /// The live login's sign-in has ended (`Snap::ended_owner`).
    pub live_ended: bool,
    /// The plan logins the cycle did not read: skipped for the cycle, or
    /// whose directory could not be used.
    pub unread: &'a [ProfileName],
    /// Why each login that is not a candidate this cycle was skipped.
    pub skips: &'a [(ProfileName, Skip)],
    /// Issue #3988: the fallback a session runs on that is a candidate only
    /// for the credit link route (`Snap::linked_session`).
    pub linked: Option<&'a ProfileName>,
    /// This cycle's candidates, as decided on.
    pub measured: &'a [Measured],
    /// Whether a login is marked overflow.
    pub overflow: &'a dyn Fn(&ProfileName) -> bool,
    /// A login's standing block, if any (`target::standing_block`).
    pub block: &'a dyn Fn(&ProfileName) -> Option<Block>,
    /// Whether another rule keeps a login out this cycle.
    pub kept_out: &'a dyn Fn(&Measured) -> bool,
    /// How the cycle read a login ([`read_of`]).
    pub read: &'a dyn Fn(&ProfileName) -> Read,
    /// The decision time, epoch seconds.
    pub now: i64,
}

/// What [`apply`] gives the cycle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// The fallback's line, written to the log whatever the decision.
    /// `None` only when no fallback is set.
    pub line: Option<String>,
    /// The host is on the fallback for want of plan room once the cycle's
    /// move is made, or it stays there: its room is [`credit_room`].
    pub on_credit: bool,
    /// The decision as [`apply`] left it, which the line and `on_credit`
    /// describe; `None` when no fallback is set.
    pub decided: Option<Decision>,
    /// Issue #3987: the fallback, when the move onto it is kept out only by
    /// a session running in its folder. `credit_pointer::pointable` may then
    /// point new launches at it, with no login file moved.
    pub pointer: Option<ProfileName>,
}

impl Outcome {
    /// The outcome for the decision `now` the cycle ends with, after
    /// damping, the live re-read, the entry calls and revalidation. Unchanged
    /// when `now` is the decision [`apply`] left; otherwise the line says
    /// what the cycle does instead, and the host is not on credits: a move
    /// onto the fallback that ends as a stay is a stay on the live login.
    pub fn settle(&self, s: &Settings, live: Option<&ProfileName>, now: &Decision) -> Outcome {
        let (Some(name), Some(decided)) = (s.credit_fallback.name(), &self.decided) else {
            return self.clone();
        };
        if decided == now {
            return self.clone();
        }
        let why = match now {
            Decision::Swap { to, .. } => format!("the cycle moves to {to}"),
            Decision::Stay => "the cycle stays on the live login".to_string(),
            Decision::Alert => "the cycle ends in an ALERT".to_string(),
        };
        let line = if live.is_some_and(|n| s.credit_fallback.is(n)) {
            format!("on credit fallback {name}, not on credits: {why}")
        } else {
            format!("credit fallback {name} not taken: {why}")
        };
        Outcome {
            line: Some(line),
            on_credit: false,
            decided: Some(now.clone()),
            pointer: None,
        }
    }
}

/// Whether the fallback `name` has room on credits at `now`: no active
/// spend-limit or credit-limit block stands on it in `l`.
pub fn credit_room(l: &RotateLedger, name: &ProfileName, now: i64) -> bool {
    credit_block(standing_block(&l.overflow_blocked, name, now)).is_none()
}

/// The label of `block` when it keeps credits from carrying a login on.
fn credit_block(block: Option<Block>) -> Option<&'static str> {
    let (_, kind) = block?;
    let stops = [SPEND_LIMIT, CREDIT_LIMIT].map(kind_label);
    stops.contains(&kind).then_some(kind)
}

/// Why plan room may exist: a plan login has room, or its room is unknown.
enum Held<'a> {
    Room(&'a ProfileName),
    Unknown(&'a ProfileName),
}

impl Held<'_> {
    fn text(&self) -> String {
        match self {
            Self::Room(n) => format!("plan login {n} has room"),
            Self::Unknown(n) => format!("the room of plan login {n} is unknown"),
        }
    }
}

/// Whether the plan login `c` has room: `Some(true)` when it has, `Some(false)`
/// when it is known to have none or, while the live login has no room now,
/// when its own read failed in this cycle (issue #3965), `None` when that is
/// not known.
fn plan_room(s: &Settings, cy: &Cycle<'_>, c: &Measured) -> Option<bool> {
    if (cy.block)(&c.name).is_some() || (cy.kept_out)(c) {
        return Some(false);
    }
    match (cy.read)(&c.name) {
        Read::Now => {}
        Read::Failed if live_none(cy) => return Some(false),
        Read::Failed | Read::Not => return stored_none(s, c, cy.now).then_some(false),
    }
    // Read in this cycle: a reading with no figures is no room, as the
    // overflow rules treat it; the cycle can never move onto it. Issue
    // #3860, review round 8: a login above the ceiling is room only by the
    // test the move above the ceiling uses (`above_room`), per-model weeks
    // included, so a login the cycle will not take never keeps the fallback
    // out.
    if fit(c, s.target_week_max) == Err(Unfit::AboveCeiling) {
        return Some(above_room(s, c));
    }
    match (fit(c, 100), c.reading) {
        (Ok(_), Reading::Measured { session, .. }) => Some(session_fits(s, session)),
        _ => Some(false),
    }
}

/// The live login has no room now: measured, or on #3987's evidence.
fn live_none(cy: &Cycle<'_>) -> bool {
    match cy.live_room {
        LiveRoom::NoRoom => true,
        LiveRoom::Failed => cy.live_evidence.is_some(),
        LiveRoom::Room(_) => false,
    }
}

/// A stored window of `c` whose own reset is after `now` shows no room: the
/// session outside rule 1, either window at 100%, or (issue #3987) the week
/// of a model the host counts at 100% (`live_no_room::counts`).
fn stored_none(s: &Settings, c: &Measured, now: i64) -> bool {
    let ahead = |r: Option<i64>| r.is_some_and(|r| r > now);
    let open = |w: &Option<Win>| w.filter(|w| ahead(w.resets_at));
    let session = open(&c.windows.session).is_some_and(|w| !session_fits(s, w.used));
    let model = c.windows.week_models.iter().any(|w| {
        let counted = LimitModel::parse(&w.label).is_some_and(|m| counts(s, m));
        counted && w.used_percentage >= 100.0 && ahead(w.resets_at)
    });
    session || model || open(&c.windows.week).is_some_and(|w| w.used >= 100.0)
}

/// The first plan login other than the live one and the fallback that has
/// room or whose room is unknown; `None` when no plan login has room.
fn other_room<'a>(s: &Settings, cy: &Cycle<'a>) -> Option<Held<'a>> {
    let fallback = s.credit_fallback;
    let mut unknown = None;
    let others = cy
        .measured
        .iter()
        .filter(|c| !fallback.is(&c.name) && Some(&c.name) != cy.live && !(cy.overflow)(&c.name));
    for c in others {
        match plan_room(s, cy, c) {
            Some(true) => return Some(Held::Room(&c.name)),
            None => unknown = unknown.or(Some(Held::Unknown(&c.name))),
            Some(false) => {}
        }
    }
    unknown
}

/// The plan logins other than the fallback that the cycle did not read, as
/// a suffix for the line; empty when it read them all.
fn unread_note(s: &Settings, cy: &Cycle<'_>) -> String {
    let names: Vec<&str> = (cy.unread.iter())
        .filter(|n| !s.credit_fallback.is(n) && !(cy.overflow)(n))
        .map(ProfileName::as_str)
        .collect();
    match names.is_empty() {
        true => String::new(),
        false => format!(" (not read this cycle: {})", names.join(", ")),
    }
}

/// Why credits cannot carry the fallback `c` on, if they cannot.
fn refused(cy: &Cycle<'_>, name: &ProfileName, spend_limit: bool) -> Option<String> {
    if let Some(kind) = credit_block((cy.block)(name)) {
        return Some(format!("it has an active {kind} block"));
    }
    spend_limit.then(|| "its probe reported the spend limit".to_string())
}

/// The order hook. `decision` is the cycle's verdict before damping. On an
/// ALERT with the live login out of room, no other plan login with room and
/// the fallback measured and not refused, the decision becomes a move onto
/// it; on the fallback, a stay for want of plan room is a stay on credits.
pub fn apply(decision: &mut Decision, s: &Settings, cy: &Cycle<'_>) -> Outcome {
    let Some(name) = s.credit_fallback.name() else {
        return Outcome::default();
    };
    let unread = unread_note(s, cy);
    let said = |line: String, on_credit, decision: &Decision| Outcome {
        line: Some(line + &unread),
        on_credit,
        decided: Some(decision.clone()),
        pointer: None,
    };
    if let Some(live) = cy.live.filter(|n| s.credit_fallback.is(n)) {
        let why = match (&*decision, cy.live_room, other_room(s, cy)) {
            (Decision::Swap { to, .. }, ..) => format!("the cycle moves to {to}"),
            _ if cy.live_marked => "it is marked overflow".to_string(),
            _ if cy.live_ended => "its sign-in has ended".to_string(),
            (_, LiveRoom::Room(_), _) => "it has plan room of its own".to_string(),
            (_, _, Some(held)) => held.text(),
            _ => match refused(cy, live, cy.live_spend_limit) {
                Some(why) => format!("credits cannot carry it on: {why}"),
                None => {
                    *decision = Decision::Stay;
                    let line = format!("on credit fallback {name}: no other plan login has room");
                    return said(line, true, decision);
                }
            },
        };
        let line = format!("on credit fallback {name}, not on credits: {why}");
        return said(line, false, decision);
    }
    let left = decision.clone();
    let not_taken = |why: String| {
        let line = format!("credit fallback {name} not taken: {why}");
        said(line, false, &left)
    };
    match &*decision {
        Decision::Swap { to, .. } => return not_taken(format!("the cycle moves to {to}")),
        Decision::Stay => return not_taken("the cycle stays on the live login".into()),
        Decision::Alert => {}
    }
    if cy.live_marked {
        return not_taken("the live login is an overflow profile".into());
    }
    let because = match (cy.live_room, cy.live_evidence) {
        (LiveRoom::Room(_), _) => return not_taken("the live login still has room".into()),
        (LiveRoom::Failed, None) => return not_taken("the live login's room is unknown".into()),
        (LiveRoom::Failed, Some(e)) => e.clause(), // Issue #3987.
        (LiveRoom::NoRoom, _) => String::new(),
    };
    if let Some(held) = other_room(s, cy) {
        return not_taken(held.text());
    }
    let Some(c) = cy.measured.iter().find(|c| s.credit_fallback.is(&c.name)) else {
        let skip = cy.skips.iter().find(|(n, _)| s.credit_fallback.is(n));
        let mut out = not_taken(match skip {
            Some((_, why)) => format!("it is not a candidate this cycle: {}", why.as_str()),
            None => "it is not a candidate this cycle".into(),
        });
        // Issue #3987: only its running session keeps it out. Issue #3988:
        // a fallback the link route made a candidate, left unmeasured this
        // cycle, is kept out by that session too, so it keeps the pointer.
        let running = skip.filter(|(_, why)| *why == Skip::SessionRunning);
        let linked = cy.linked.filter(|n| s.credit_fallback.is(n));
        out.pointer = (running.map(|(n, _)| n).or(linked))
            .filter(|n| !(cy.overflow)(n) && refused(cy, n, false).is_none())
            .cloned();
        return out;
    };
    if (cy.overflow)(&c.name) {
        return not_taken("it is marked overflow".into());
    }
    if let Some(why) = refused(cy, &c.name, c.spend_limit) {
        return not_taken(why);
    }
    if (cy.kept_out)(c) {
        return not_taken("another rule keeps it out this cycle".into());
    }
    *decision = Decision::Swap {
        to: c.name.clone(),
        reason: Reason::CreditFallback,
    };
    let line = format!("moving onto credit fallback {name}: no other plan login has room{because}");
    said(line, true, decision)
}

/// The room of a stay on the credit fallback `live` for want of plan room:
/// as for a stay on a marked credit login, room when no spend-limit or
/// credit-limit block stands on it at `now`, whatever its plan figures.
pub fn stay_room(l: &RotateLedger, live: Option<&ProfileName>, now: i64) -> Room {
    match live {
        Some(n) if credit_room(l, n, now) => Room::Platform,
        _ => Room::Unread,
    }
}
