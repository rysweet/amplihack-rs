//! Issue #3860 (PR #3864, the maintainer's comments on 4770476e and
//! 8b763a06): the confirming read of the move to the plan login that regains
//! first (issue #3568, [`Fallback::RegainsFirst`]).
//!
//! - The cycle's first reads fix the regain order.
//! - The confirming read checks that the target's reading is fresh (the
//!   gate's own test), that the target still has no session room, and that
//!   its reading still gives a regain time ([`kept`]). It does not make the
//!   regain order again. The gate then records the target in
//!   `Extra::regains_first`.
//! - Every later decision of the cycle, the gate's own and those of the
//!   revalidation under the lock, passes that login to the one choice of the
//!   move (`overflow_capacity::first_to_regain`, through
//!   `OverflowInput::regains_first`). There it is taken while it is in the
//!   organisation pool the decision builds now and its reading gives a regain
//!   time. A reset time that moves by a second between two reads then cannot
//!   turn the move into a stay.
//! - A kept login outside the pool the decision builds under the lock is not
//!   taken: the order is made again from the pool, and revalidation sees the
//!   decision change (`Changed::Affinity`).
//! - A target that has session room, or no known regain time, on the
//!   confirming read is decided again, as any confirmed target is.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::session_room::has_session_room;
use crate::commands::profile::rotate::decide::{Measured, Probed};
use crate::commands::profile::rotate::observe::Measurement;
use crate::commands::profile::rotate::overflow::{Fallback, regains};

/// Whether the move of `m` is the one to `to` that regains first, and the
/// fresh confirming reading `p` of `to` leaves it without session room and
/// with a known regain time.
pub(in crate::commands::profile::rotate) fn kept(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    p: &Probed,
) -> bool {
    let c = Measured::new(to.clone(), p);
    let s = &ctx.settings;
    m.seen
        .serve_way
        .as_ref()
        .is_some_and(|w| w.fallback == Fallback::RegainsFirst && &w.to == to)
        && !has_session_room(s, &c)
        && regains(s, &c.reading, &c.windows).is_some()
}
