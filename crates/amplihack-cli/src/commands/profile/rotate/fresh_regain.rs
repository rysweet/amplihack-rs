//! Issue #3860 (PR #3864, the maintainer's comments on 4770476e, 8b763a06
//! and review round 9): the confirming read of the move to the plan login
//! that regains first (issue #3568, [`Fallback::RegainsFirst`]).
//!
//! - The cycle's first reads fix the regain order.
//! - The confirming read checks that the target's reading is fresh (the
//!   gate's own test) and that it still gives a regain time, whichever
//!   window keeps the login full: the session, the week or a model's week
//!   ([`kept`]). It does not make the regain order again, and it makes no
//!   session test: the move is reached only when no login of the pool has
//!   room. The gate then records the target in `Extra::regains_first`.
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
//! - A target whose confirming read gives no regain time is decided again,
//!   as any confirmed target is.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::observe::Measurement;
use crate::commands::profile::rotate::overflow::{Fallback, regains};

/// Whether the move of `m` is the one to `to` that regains first, and the
/// fresh confirming reading `p` of `to` still gives a regain time.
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
        && regains(&ctx.settings, &p.reading, &p.windows).is_some()
}
