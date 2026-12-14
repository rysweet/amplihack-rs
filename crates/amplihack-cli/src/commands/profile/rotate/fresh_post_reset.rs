//! Issue #3728, points 5 and 6: a plan login whose read in the cycle failed
//! still counts as having room, on its last good reading, when that reading
//! was taken after its windows' stated resets and one test call on the login
//! is accepted.
//!
//! The usage endpoint can refuse reads (HTTP 429) for many logins in one
//! cycle while those logins still accept calls. The freshness gate took such
//! a target on its last good reading only when the swap was due (issue
//! #3725), so a move off a live credit login, which is not due, passed every
//! such login over.
//!
//! [`post_reset`]: the reading the watch kept of the login
//! (`Stored::kept`) states a reset after now for every session and
//! all-models window it reports, so it was taken within the current windows,
//! after their last stated reset. It is a measured reading, dated no later
//! than now and at most `LAST_GOOD_MAX_AGE_SECS` old. Within a window a
//! login's use only rises, so the reading is the least use the login can
//! have now. The usage history states no session reset, so its points never
//! show this on their own.
//!
//! [`room`]: such a reading shows a plan login eligible as a target (within
//! `--target-week-max`) and below `--session-at`, with no per-model week at
//! or above `--week-at` ([`below`]). The watch's walk of the candidates (`walk_read`)
//! stops at such a login as it stops at one read with room.
//!
//! [`test_call`]: one call on the login by the accepted-call check
//! (`Ctx::call_check`, the call the rotator already makes on credit logins,
//! issue #3568), at most once per login per cycle, kept in `Extra::tested`.
//! Issue #3848: an accepted call no longer lets the freshness gate take a
//! target on the reading the decision used. A target is swapped to only on
//! a successful read made for the swap.

use super::super::cycle::Ctx;
use super::super::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use super::super::decide::{Measured, Probed, Reading, target};
use super::super::measure::timeout_quiet;
use super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::CallAnswer;
use std::collections::BTreeMap;
use std::time::Duration;

/// The reading the watch kept of `name` when it was taken after its
/// windows' stated resets and may stand for the login at `now`.
pub(in crate::commands::profile::rotate) fn post_reset(
    ctx: &Ctx,
    name: &ProfileName,
    now: i64,
) -> Option<Probed> {
    let (at, p) = ctx.stored.kept(name)?;
    let w = &p.windows;
    let reported: Vec<_> = [&w.session, &w.week].into_iter().flatten().collect();
    let open = !reported.is_empty()
        && reported
            .iter()
            .all(|w| w.resets_at.is_some_and(|r| r > now));
    let dated = at <= now && now - at <= LAST_GOOD_MAX_AGE_SECS;
    let measured = matches!(p.reading, Reading::Measured { .. });
    (open && dated && measured && !p.carried).then(|| p.clone())
}

/// Whether [`post_reset`] gives `name` a reading [`below`] the thresholds.
pub(in crate::commands::profile::rotate) fn room(ctx: &Ctx, name: &ProfileName, now: i64) -> bool {
    post_reset(ctx, name, now).is_some_and(|p| below(&ctx.settings, name, &p))
}

/// Whether `p` shows the plan login `name` eligible as a target (within
/// `--target-week-max`) and below `--session-at`, with no per-model week at
/// or above `--week-at`.
pub(in crate::commands::profile::rotate) fn below(
    s: &Settings,
    name: &ProfileName,
    p: &Probed,
) -> bool {
    let m = Measured::new(name.clone(), p);
    !m.windows.model_week_reached(s.week_at) && target::room_below_at(&m, s)
}

/// One test call on `name`, at most once per cycle: the answer `tested`
/// holds, or a new call when a check is installed, the cycle may write, time
/// is `left` and no stop has been requested. The call is given `left`, the
/// probe timeout at most, and ends there. Whether the call was accepted.
pub(in crate::commands::profile::rotate) fn test_call(
    ctx: &Ctx,
    name: &ProfileName,
    tested: &mut BTreeMap<ProfileName, bool>,
    left: Duration,
) -> bool {
    if let Some(accepted) = tested.get(name) {
        return *accepted;
    }
    let may = !ctx.read_only && !left.is_zero() && !ctx.stopping();
    let Some(call) = ctx.call_check.filter(|_| may) else {
        return false;
    };
    let timeout = left.min(timeout_quiet());
    let accepted = call(ctx, name, false, timeout) == CallAnswer::Accepted;
    tested.insert(name.clone(), accepted);
    accepted
}
