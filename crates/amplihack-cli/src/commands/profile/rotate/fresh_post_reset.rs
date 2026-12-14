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
//! [`with_call`]: one call on the target by the accepted-call check
//! (`Ctx::call_check`, the call the rotator already makes on credit logins,
//! issue #3568), at most once per login per cycle. No call is made in a
//! read-only cycle, with no check installed, when nothing is left of the
//! gate's time limit, after a stop request, or when the answer could not
//! change the step. The
//! answer is kept in `Extra::tested`, so a later pass of the gate and the
//! revalidation do not call again. An accepted call stands in for a due
//! swap in `target_confirm::Facts`, so the target is taken on the reading
//! the decision used only under the issue #3725 guards: that reading is
//! recent and later than the login's last departure or damping, its
//! per-model weeks are known with none at or above `--week-at`, and it shows
//! no more use than a live login that can still run. A live credit login at
//! a threshold can still run (#3736); a blocked one cannot (`Seen::live_spent`).
//! Any other answer leaves the target to the step it had, and the gate
//! passes it over with its `reject:` line. A due swap is taken as before,
//! with no call.
//!
//! Issue #3734: the same one call is made, under the same guards, before a
//! swap that is not due takes a target whose read answered HTTP 429
//! (`target_confirm::answered_429`) on its last good reading, or a target
//! the gate does not read again because a read of the cycle was refused.
//! Such a target needs no reading after its resets: a 429 is not a reading,
//! and the call is what confirms the login still works. The walk
//! (`walk_read`) leaves such a target to the gate, which makes the call.

use super::super::cycle::Ctx;
use super::super::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use super::super::decide::target_confirm::{Facts, answered_429, refused_read};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Measured, Probed, Reading, target};
use super::super::measure::ProbeLabel;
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

/// `facts` for the target `to`, with `swap_due` set when a test call on it
/// is accepted. The call is made only when the swap is not due, the other
/// guards would let the target be taken, and either the reading the
/// decision used for `to` followed its windows' resets (`post`) or, issue
/// #3734, the target has no reading because of a 429: its own read answered
/// 429, or a read of the cycle was refused so it is not read again.
pub(super) fn with_call(
    ctx: &Ctx,
    to: &ProfileName,
    facts: Facts,
    post: bool,
    tested: &mut BTreeMap<ProfileName, bool>,
    left: Duration,
) -> Facts {
    let refused = facts.label.is_some_and(answered_429) || (facts.refused && !facts.failed_now);
    if facts.swap_due || !(post || refused) || !facts.on_record() {
        return facts;
    }
    Facts {
        swap_due: test_call(ctx, to, tested, left),
        ..facts
    }
}

/// Issue #3734: `facts` for a confirming re-read of `to` that came back
/// unknown with `label`. A refused re-read is written to the cycle's labels
/// before anything is taken, so no later read of the cycle follows it, and
/// the target's one test call (`fresh_post_reset::with_call`) sees the label.
pub(super) fn marked(
    extra: &mut Extra,
    to: &ProfileName,
    label: ProbeLabel,
    facts: Facts,
) -> Facts {
    if refused_read(label) {
        extra.labels.insert(to.clone(), label);
    }
    Facts {
        label: Some(label),
        ..facts
    }
}
