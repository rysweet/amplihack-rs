//! A swap onto a full login starts that login's own wait (issue #3754).
//!
//! On a shared-login host the rotator may move `$HOME/.claude` onto a login
//! it records with no room: one at or above `--session-at`, or one it could
//! not read. The room gate (`change_may_end`, issue #2857) rightly holds such
//! a change back from ending the wait with a retry. Before #3754 the wait
//! then kept waiting for the old login's reset, said nothing, and started no
//! wait for the login now live, so its log showed no line while the step was
//! in fact on another login.
//!
//! Now the wait that sees such a change ends `login full`, which earns no
//! retry, and `Waiter::after_limit` starts a wait for the new login at once.
//! That wait names the login (`account=`), the limit the rotator's swap
//! record read on it (`limit=`) and its deadline, the earlier of the reset
//! the rotate ledger records for that login and the replaced wait's own
//! (`plan::after_full_login`). It ends on recorded room for that login, a
//! further change to a login with room, its deadline, a stop signal or the
//! end of the session; a further change to another full login repeats this.
//!
//! Every reader here fails closed: a ledger that cannot be read is not a
//! full login, so the wait goes on as before rather than moving its anchor.

use super::changed;
use super::fingerprint::{Source, Watch};
use super::plan::Plan;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::rotator_status::{Ledger, swap_record};
use std::path::Path;

/// The login the rotate ledger names live, when it is not the login `anchor`
/// names and the ledger records no room for it; `None` otherwise.
///
/// Only a `$HOME/.claude` step with a rotate ledger it can read gets an
/// answer: the rotator swaps logins into that directory and no other. A
/// login-change wait never does, because its room gate is always open
/// (issue #2731). A ledger that names no live login, or names the anchor's
/// own login, is not a change of login, whatever else moved.
pub(super) fn full_login(
    plan: &Plan,
    watch: &Watch,
    anchor: &Option<(Source, String)>,
) -> Option<String> {
    if plan.is_login_change() || !watch.is_home() {
        return None;
    }
    let Ledger::Read(c) = watch.rotator_state() else {
        return None;
    };
    if c.has_capacity() && c.says_room() {
        return None;
    }
    let live = c.live?;
    changed(anchor, Some((Source::Cycle, live.clone()))).then_some(live)
}

/// The limit the rotator's swap record read on `login`, for the new wait's
/// `limit=`: a spend limit for a marked overflow login that met a limit in
/// the cycle that moved onto it, the weekly limit when the week was at or above 100%, and otherwise
/// the session limit. `None` when the record under `root` cannot be read or
/// is not the swap onto `login`.
pub(super) fn recorded_limit(root: Option<&Path>, login: &str, now: i64) -> Option<LimitKind> {
    let r = swap_record::read_swap(root?, now).filter(|r| r.live_login == login)?;
    Some(if r.overflow.is_some_and(|o| o.spend_block) {
        LimitKind::Spend
    } else if r.reading.week >= 100 {
        LimitKind::Weekly
    } else {
        LimitKind::Session
    })
}
