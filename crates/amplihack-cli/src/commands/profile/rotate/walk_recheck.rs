//! Issue #4031, point 1: every watch cycle reads one login that it would
//! otherwise leave unread for its kept reading, the one with the oldest
//! reading. A login's owner can have its allowance reset in the middle of a
//! window, and no kept reading shows that, so a rule that waits for the
//! window's stated end would leave the login unused until then.
//!
//! The logins it picks from are plan logins with a kept reading that still
//! stands for them (`Stored::usable`, kept under the login's account):
//!
//! - those the spent rule does not read (`spent_read.rs`);
//! - those whose open kept session is above `--session-at` minus `--margin`,
//!   which a due swap passes over (`walk_due::kept_no_room`);
//! - those with a first direct reading below a peak, which wait for a second
//!   one (`reset_seen.rs`): the peak still counts them as they were.
//!
//! The oldest reading goes first, then name order. An attempt counts as a
//! reading for this order only (`Stored::tried`), so a login whose read
//! fails does not hold up the others. With 40 such logins each is read once
//! in 40 cycles.
//!
//! The read goes with the first batch of the walk (`walk_read.rs`), so it
//! adds one request to a cycle at most and no step that waits. No timer,
//! retry, poll or setting is added.

use super::super::decide::Cycle;
use super::super::models_belong;
use super::due;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::fresh::{made_read, read_at};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::Snap;

/// A login and the kept reading that stands for it.
type Kept = (ProfileName, Probed);

/// Takes the login the cycle at `at` reads for this rule from `to_read` or
/// `spent`, with the reading the watch kept of it.
pub(super) fn pick(
    ctx: &Ctx,
    snap: &Snap,
    to_read: &mut Vec<ProfileName>,
    spent: &mut Vec<Kept>,
    at: i64,
) -> Option<Kept> {
    let overflow = snap.decision_overflow();
    let waits = |n: &ProfileName| {
        let account = snap.measured_account(n)?;
        let kept = ctx.stored.accounts.get(n)?;
        if !kept.same(account) || overflow.iter().any(|e| &e.name == n) {
            return None;
        }
        let belongs = |p: &Probed| models_belong(ctx, snap, n, p);
        if ctx.stored.lows.contains_key(n) {
            return ctx.stored.usable(n, at, i64::MAX).filter(belongs);
        }
        due::kept_no_room(ctx, n, at, f64::INFINITY, belongs)
    };
    let others = to_read.iter().filter_map(|n| Some((n.clone(), waits(n)?)));
    let last = |(n, p): &Kept| {
        (
            p.observed_at.max(ctx.stored.tried.get(n).copied()),
            n.clone(),
        )
    };
    let picked = spent.iter().cloned().chain(others).min_by_key(last)?;
    to_read.retain(|n| n != &picked.0);
    spent.retain(|(n, _)| n != &picked.0);
    Some(picked)
}

/// Ends the read of the login [`pick`] gave in the cycle `c`. With a new
/// reading of it in `got`, the marks its kept reading had are dropped and its
/// name comes back. Without one, HTTP 429 included, the kept reading goes to
/// `carried` with its marks and its age, as if the login had not been read.
pub(super) fn settle(
    c: &mut Cycle<'_>,
    picked: Option<Kept>,
    got: &mut Vec<Kept>,
    labels: &mut Vec<(ProfileName, ProbeLabel)>,
    carried: &mut Vec<Kept>,
) -> Option<ProfileName> {
    let (name, kept) = picked?;
    let at = c.at;
    let new = got.iter().any(|(n, p)| {
        let later = made_read(p, at) || read_at(p, at) > kept.observed_at;
        n == &name && read_at(p, at).is_some() && later
    });
    c.rechecked = Some(name.clone());
    if !new {
        got.retain(|(n, _)| n != &name);
        labels.retain(|(n, _)| n != &name);
        carried.push((name, kept));
        return None;
    }
    c.spent.remove(&name);
    c.kept_above.retain(|n| n != &name);
    Some(name)
}
