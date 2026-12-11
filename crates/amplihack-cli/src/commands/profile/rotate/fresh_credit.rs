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
//! failed; treated as unknown`). Issue #3778: it stays a target, as any
//! credit login whose read failed does, and the entry call decides. So does
//! a login that cannot be read: under the lock (`Reread::Never`), with no
//! reader, or with nothing left of the time limit (`reread: <name> time
//! limit reached; treated as unknown`). On a stop request no read is made
//! and the cycle stays. Each read replaces a carried reading with one of the
//! cycle, so the gate reads each credit login at most once. The API key is
//! never read: its reading is the synthetic one, which is never carried.

use super::super::cycle::Ctx;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reason};
use super::super::fresh_msg;
use super::super::observe::Measurement;
use super::Reread;
use super::reread::fresh_probe;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use std::time::Duration;

/// The other logins' probes, by name.
type Probes = Vec<(ProfileName, Probed)>;

/// The credit login that an `overflow-in` decision in `m` moves onto on a
/// carried reading.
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
        .any(|(n, p)| n == to && p.carried)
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
