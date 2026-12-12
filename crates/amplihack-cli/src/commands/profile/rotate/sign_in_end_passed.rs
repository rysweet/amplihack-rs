//! Issue #3790: the line a cycle writes when a login's sign-in end time has
//! passed and its usage probe in this cycle still answered, once for each
//! login and end time.
//!
//! `claude auth status` can report a `loginExpiresAt` in the past for a
//! login that still works. Such a login is no longer left out for its end
//! time (`sign_in_end::leave_out`); its probe decides. A probe that answers
//! with a reading (`Reading::Measured`) or with a reached limit
//! (`Reading::Exhausted`, which still proves the login is signed in) gets
//! this line. A failed probe (`Reading::Failed`) gets none: that login is
//! no target, and its margin ALERT stands. The ledger record of the end
//! time (`SignInEndAlert::passed`) keeps the line from being written again;
//! a new end time replaces the record, as it does for the ALERTs.

use super::super::decide::Reading;
use super::super::ledger::{MAX_BLOCKS, RotateLedger};
use super::super::log::Sink;
use super::super::observe::{Probes, Snap, live_name};
use super::{Ctx, SignInEndAlert, alerts, utc};
use crate::commands::profile::ProfileError;

/// The start of the line, for readers of the rotate log.
pub(in crate::commands::profile::rotate) const PASSED: &str = "sign-in end passed:";

/// [`alerts`], then one line for each login in `snap` whose end time has
/// passed and whose probe in `probes` answered, recorded in `l`. With no
/// probes (a held cycle, or a test stub) no such line is written. A login
/// with no record is passed over when [`MAX_BLOCKS`] records are kept, as
/// [`alerts`] passes it over.
pub(in crate::commands::profile::rotate) fn with_passed(
    ctx: &Ctx,
    out: &mut Sink,
    l: &mut RotateLedger,
    snap: &Snap,
    probes: Option<&Probes>,
) -> Result<(), ProfileError> {
    alerts(ctx, out, l, snap)?;
    let Some((live, others)) = probes else {
        return Ok(());
    };
    let t = (ctx.now)();
    let live = live_name(&snap.live).map(|n| (n, &live.reading));
    let reading = |name: &str| {
        let others = others.iter().map(|(n, p)| (n, &p.reading));
        live.into_iter()
            .chain(others)
            .find(|(n, _)| n.as_str() == name)
            .map(|(_, r)| r)
    };
    for (name, &end) in &snap.sign_in_ends {
        let answered = matches!(
            reading(name),
            Some(Reading::Measured { .. } | Reading::Exhausted { .. })
        );
        if end > t || !answered {
            continue;
        }
        let kept = l.sign_in_end_alerts.get(name).copied();
        let same = kept.filter(|a| a.end == end);
        if same.is_some_and(|a| a.passed)
            || (kept.is_none() && l.sign_in_end_alerts.len() >= MAX_BLOCKS)
        {
            continue;
        }
        let line = format!(
            "{PASSED} profile {name} end {} has passed; the login still answers",
            utc(Some(end))
        );
        out.emit(t, &line);
        let mut a = same.unwrap_or(SignInEndAlert {
            end,
            days: false,
            margin: false,
            passed: false,
        });
        a.passed = true;
        l.sign_in_end_alerts.insert(name.clone(), a);
    }
    Ok(())
}
