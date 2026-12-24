//! Issue #4034: the credit fallback (`--credit-fallback`) is the last plan
//! login the rotator takes, and the first it leaves.
//!
//! - Last: while another plan login has room ([`ahead`]), the cycle decides
//!   as if the fallback were no candidate (`observe_decide::decide_with`), so
//!   no pass takes it: not a threshold, a projection, an upgrade, a preferred
//!   model or a sign-in end. With none, it is ranked on its own plan room,
//!   after every login with room (`Measured::place`). Only its own plan room
//!   is kept back: with none ([`Ahead::own_room`]), the move onto credits
//!   keeps its own tests (`credit_fallback_hook::apply`). While the live login
//!   has no room or cannot last (issue #3977), two kinds of login do not keep
//!   the fallback out, since they cannot carry the host on: one whose read
//!   failed in this cycle, and one this cycle may not take because of its
//!   organisation.
//! - Never as an upgrade: `affinity::decide` turns that move into a stay.
//! - The way off ([`way_off`]): on the fallback with plan room, the cycle
//!   moves to another plan login with room once `--hold` is over. With no
//!   plan room the ordinary relief move takes the host there.
//!
//! Both ways use one test of room, `overflow_near::plan_room`: no model week
//! at or above `--week-at`, a week within `--target-week-max`, and the session
//! room every swap target needs. With two tests the host could move onto the
//! fallback and straight back. A login that is itself at a threshold keeps
//! the fallback out and is no way off it ([`takes`]): the next cycle would
//! move the host again.
//!
//! A fallback also marked overflow is left to the overflow rules.

use super::super::super::decide::{Decision, Measured, Probed, Reading, Reason, held, needs_swap};
use super::super::super::overflow::near::plan_room;
use super::super::super::overflow::{OverflowInput, Verdict};
use super::super::super::settings::Settings;
use super::super::super::settings::credit_fallback_hook::Ahead;
use super::super::Snap;
use crate::commands::profile::name::ProfileName;

/// The plan logins that keep the credit fallback's plan room out of this
/// cycle: each has room, and `out` (no target this cycle, whatever its room)
/// does not hold for it. The fallback's own room goes by the same test. None
/// with no fallback, on the fallback itself, or with one marked overflow.
pub(in crate::commands::profile::rotate) fn ahead(
    s: &Settings,
    live: Option<&ProfileName>,
    is_overflow: &dyn Fn(&ProfileName) -> bool,
    measured: &[Measured],
    out: impl Fn(&Measured) -> bool,
) -> Ahead {
    let named = |n: &ProfileName| s.credit_fallback.is(n);
    let mut plan = measured.iter().filter(|c| !is_overflow(&c.name));
    let fallback = plan.find(|c| named(&c.name));
    let Some(fallback) = fallback.filter(|_| !live.is_some_and(named)) else {
        return Ahead::default();
    };
    let room = |c: &&Measured| plan_room(s, c) && !out(c);
    let other = |c: &&Measured| !named(&c.name) && Some(&c.name) != live && !is_overflow(&c.name);
    let with_room = measured.iter().filter(other).filter(room);
    Ahead {
        logins: with_room.map(|c| c.name.clone()).collect(),
        own_room: room(&fallback),
    }
}

/// Whether the host leaves the fallback for the plan login `c`: it has room
/// and is not itself due to move.
pub(in crate::commands::profile::rotate) fn takes(s: &Settings, c: &Measured) -> bool {
    plan_room(s, c) && !needs_swap(s, &c.reading)
}

/// `verdict`, a stay or an ALERT on the live fallback, as the move to another
/// plan login that [`takes`] the work, once the hold is over. The login is
/// chosen as for a move off a login with no room: any organisation, the live
/// login's own first, then the lifetime preference and the ranking. Any other
/// verdict is unchanged, as is one on a failed read or an ended sign-in,
/// which have their own rules.
pub(super) fn way_off(
    snap: &Snap,
    input: &OverflowInput<'_>,
    measured: &[Measured],
    eligible: &[bool],
    verdict: Verdict,
) -> Verdict {
    let s = input.settings;
    let is_overflow = |n: &ProfileName| input.overflow.iter().any(|e| &e.name == n);
    let on = |n: &ProfileName| s.credit_fallback.is(n) && !is_overflow(n);
    if matches!(verdict.decision, Decision::Swap { .. })
        || !input.live_name.is_some_and(on)
        || snap.ended_owner.is_some()
        || !matches!(input.live.reading, Reading::Measured { .. })
        || held(s.hold, input.swapped_at, input.now)
    {
        return verdict;
    }
    let ways: Vec<bool> = (measured.iter().zip(eligible))
        .map(|(c, ok)| *ok && !is_overflow(&c.name) && takes(s, c))
        .collect();
    if !ways.contains(&true) {
        return verdict;
    }
    let spent = Probed {
        reading: Reading::Exhausted {
            session: None,
            week: None,
        },
        ..input.live.clone()
    };
    let relief = OverflowInput {
        live: &spent,
        ..*input
    };
    match super::restricted(snap, &relief, measured, &ways, true).decision {
        Decision::Swap { to, .. } if !is_overflow(&to) => Verdict {
            decision: Decision::Swap {
                to,
                reason: Reason::CreditFallbackOut,
            },
            tag: None,
            key_held: Vec::new(),
            model_declined: None,
            model_held: false,
            ..verdict
        },
        _ => verdict,
    }
}
