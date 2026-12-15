//! Issue #3728, point 12: an `overflow-in` move onto a credit login is
//! decided on a reading of that login taken in the cycle.
//!
//! A cycle can decide on the reading the watch kept of a credit login in
//! place of a read (`event_read::Stored::usable`, marked `carried`). A watch
//! cycle's walk of the candidates (`walk_read`) reaches the credit logins
//! last, and stops early when a read answers HTTP 429, when the cycle's
//! deadline passes or when a stop is requested. A cycle woken by an event
//! takes figures from a reading taken within `--interval` (issue #2909). The
//! live step (issue #2211) decides again after the walk, on the live login's
//! projected session, so a live credit login's projected trigger is first
//! seen after the walk has ended. Within a window a login's use only rises,
//! so a kept reading can show a credit login below `--session-at` that is
//! now above it, and the call made before the move (issue #3627) says
//! nothing about its session. An `overflow-in` target is chosen by tier, not
//! by reading, so the confirmation of a target chosen by reading
//! (`fresh::gated_target`) does not cover it.
//!
//! So, while the decision is an `overflow-in` move onto a credit login whose
//! reading is carried ([`carried`]), the freshness gate reads that login
//! once, with its own reader and within its one time limit, and decides
//! again on what the read finds ([`read_into`]): `reread: <name> reading
//! stale ...; fresh ...`. The gate does this before it confirms a target
//! chosen by reading, and again whenever a decision it makes again moves
//! onto such a login. A read that says nothing, HTTP 429 included, leaves
//! the login with no reading for the rest of the cycle (`reread: <name>
//! failed; treated as unknown`). So does a read answered with a stored
//! (passive or cached) reading, which is no read made (issue #3848). Issue
//! #3778: it stays a target, as any credit login whose read failed does,
//! and the entry call decides. So does a login that cannot be read: under
//! the lock (`Reread::Never`), with no reader, or with nothing left of the
//! time limit (`reread: <name> time limit reached; treated as unknown`). On
//! a stop request no read is made and the cycle stays. Each read replaces a
//! carried reading with one of the cycle, so the gate reads each credit
//! login at most once. The API key is never read: its reading is the
//! synthetic one, which is never carried.
//!
//! Issue #3778: a move onto a credit login chosen by reading (an
//! `overflow-out` move off the API key) is confirmed by the gate like any
//! other, except when that login's probe failed in the cycle ([`gated`]).
//! Such a login has no reading for the gate to confirm or reject, and a
//! rejection would leave it out by making it read failed, which no longer
//! leaves a credit login out: the decision made again would choose it again
//! and the cycle would stay. The gate leaves it, as it leaves an
//! `overflow-in` target, to the entry call (`credit_entry`), which decides
//! whether it is entered. For the same reason, the gate's rejection
//! (`Extra::rejected`) never leaves a credit login out on its own: a credit
//! login rejected after a read is then a failed credit target, and the entry
//! call decides on it.

use super::super::cycle::Ctx;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::fresh_msg;
use super::super::observe::{Measurement, Snap};
use super::Reread;
use super::reread::fresh_probe;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use std::collections::BTreeSet;
use std::time::Duration;

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// Issue #3778: the credit logins of `snap`'s decision order, by the test
/// the decision and the entry call use: an entry whose tier is not the API
/// key's.
pub(in crate::commands::profile::rotate) fn logins(snap: &Snap) -> BTreeSet<ProfileName> {
    let order = snap.decision_overflow().into_iter();
    order
        .filter(|e| e.tier != PLATFORM_TIER)
        .map(|e| e.name)
        .collect()
}

/// The target the gate confirms ([`super::gated_target`]), or `None` when
/// it is a credit login (one of `credit`) whose probe failed in the cycle,
/// rejected by the gate included (issue #3778). Such a login has no reading
/// to confirm, and its entry call decides. A read still running and a
/// carried reading are confirmed as before.
pub(in crate::commands::profile::rotate) fn gated<'a>(
    m: &'a Measurement,
    credit: &BTreeSet<ProfileName>,
) -> Option<&'a ProfileName> {
    let to = super::gated_target(&m.decision)?;
    let failed = m.probed.as_ref().is_some_and(|(_, probes)| {
        probes
            .iter()
            .any(|(n, p)| n == to && p.reading == Reading::Failed && !p.carried && !p.still_running)
    });
    let rejected = m.seen.extra.rejected.contains(to);
    let left = credit.contains(to) && (failed || rejected);
    (!left).then_some(to)
}

/// The credit login that an `overflow-in` decision in `m` moves onto on a
/// carried reading, or on a passive or cached one, which is treated as
/// carried: it is read first (issue #3848).
pub(super) fn carried(m: &Measurement) -> Option<ProfileName> {
    let Decision::Swap {
        reason: Reason::OverflowIn,
        to,
    } = &m.decision
    else {
        return None;
    };
    let (_, probes) = m.probed.as_ref()?;
    probes
        .iter()
        .any(|(n, p)| n == to && (p.carried || p.passive))
        .then(|| to.clone())
}

/// Reads the credit login `to` once and puts what the read finds in its
/// place in `probes`, with the read's label in `extra` and its line in
/// `lines`; `left` is what is left of the gate's time limit. False, with no
/// read made, on a stop request.
pub(super) fn read_into(
    ctx: &Ctx,
    m: &Measurement,
    to: &ProfileName,
    (probes, extra, lines): (&mut Probes, &mut Extra, &mut Vec<String>),
    (mode, left): (Reread, Duration),
) -> bool {
    if ctx.stopping() {
        return false;
    }
    let Some(i) = probes.iter().position(|(n, _)| n == to) else {
        return true;
    };
    probes[i].1 = match ctx.reread.filter(|_| mode == Reread::Allowed) {
        Some(_) if left.is_zero() => {
            lines.push(fresh_msg::time_limit(to));
            Probed::failed()
        }
        Some(reader) => {
            let (p, label) = reader(ctx, to, left);
            if let Some(l) = label {
                extra.labels.insert(to.clone(), l);
            }
            // Issue #3848: a reading served from store is no read made, so
            // it is a failed read and a move onto the login never stands on
            // it. Tested on the reader's answer: `fresh_probe` clears the flag.
            let p = if p.passive { Probed::failed() } else { p };
            fresh_probe(ctx, to, &probes[i].1, p, m, false, lines)
        }
        // Under the lock, or with no reader: no read is made.
        None => Probed::failed(),
    };
    true
}

/// `m` with each credit login of [`carried`] read and decided again on, by
/// [`read_into`] and `decide`, until the decision moves onto none. On a stop
/// request the decision is a stay.
pub(super) fn read(
    ctx: &Ctx,
    mut m: Measurement,
    mode: Reread,
    budget: Duration,
    spent: &mut impl FnMut() -> Duration,
    decide: &mut impl FnMut(Probed, Probes, &Extra, i64) -> Result<Measurement, ProfileError>,
) -> Result<Measurement, ProfileError> {
    while let Some(to) = carried(&m) {
        let Some((live, mut probes)) = m.probed.clone() else {
            break;
        };
        let mut lines = std::mem::take(&mut m.fresh_lines);
        let mut extra = m.seen.extra.clone();
        let left = budget.saturating_sub(spent());
        let state = (&mut probes, &mut extra, &mut lines);
        if !read_into(ctx, &m, &to, state, (mode, left)) {
            m.fresh_lines = lines;
            m.decision = Decision::Stay;
            break;
        }
        m = decide(live, probes, &extra, m.measured_at)?;
        m.fresh_lines = lines;
    }
    Ok(m)
}
