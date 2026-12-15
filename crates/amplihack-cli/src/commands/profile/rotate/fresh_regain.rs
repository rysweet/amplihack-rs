//! Issue #3860 (PR #3864, the maintainer's comment on 4770476e): the
//! confirming read of the move to the plan login that regains first (issue
//! #3568, [`Fallback::RegainsFirst`]).
//!
//! - The cycle's first reads fix the regain order.
//! - The confirming read checks that the target's reading is fresh (the
//!   gate's own test) and that the target still has no session room. It does
//!   not make the regain order again. The gate then records the target in
//!   [`Extra::regains_first`] ([`kept`]).
//! - Every later decision of the cycle, the gate's own and those of the
//!   revalidation under the lock, keeps that target as the one that regains
//!   first while it is still eligible and still has no session room
//!   ([`fixed`]). A reset time that moves by a second between two reads then
//!   cannot turn the move into a stay.
//! - A target that has session room on the confirming read is decided
//!   again, as any confirmed target is.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::session_room::has_session_room;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::{Decision, Measured, Probed, Reading};
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::overflow::{Fallback, Verdict};
use crate::commands::profile::rotate::settings::Settings;

/// Whether the move of `m` is the one to `to` that regains first, and the
/// fresh confirming reading `p` of `to` leaves it without session room.
pub(in crate::commands::profile::rotate) fn kept(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    p: &Probed,
) -> bool {
    m.seen
        .serve_way
        .as_ref()
        .is_some_and(|w| w.fallback == Fallback::RegainsFirst && &w.to == to)
        && !has_session_room(&ctx.settings, &Measured::new(to.clone(), p))
}

/// `verdict` with its move to the plan login that regains first made onto
/// [`Extra::regains_first`], when the cycle confirmed that login and it is
/// still an eligible plan login of `measured` with a reading and without
/// session room. Any other verdict is returned as it is.
pub(in crate::commands::profile::rotate) fn fixed(
    s: &Settings,
    snap: &Snap,
    mut verdict: Verdict,
    extra: &Extra,
    (measured, eligible): (&[Measured], &[bool]),
) -> Verdict {
    let Some(to) = extra.regains_first.as_ref() else {
        return verdict;
    };
    let overflow = snap.decision_overflow();
    let still = measured.iter().zip(eligible).any(|(c, ok)| {
        &c.name == to
            && *ok
            && c.reading != Reading::Failed
            && !overflow.iter().any(|e| &e.name == to)
            && !has_session_room(s, c)
    });
    let Some(way) = verdict.serve_way.as_mut() else {
        return verdict;
    };
    if !still || way.fallback != Fallback::RegainsFirst || &way.to == to {
        return verdict;
    }
    if let Decision::Swap { to: target, .. } = &mut verdict.decision {
        (*target, way.to) = (to.clone(), to.clone());
    }
    verdict
}
