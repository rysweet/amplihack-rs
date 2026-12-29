//! Issue #3716: a watch leaves a login unread while the last reading it took
//! of the login shows a week spent whose stated reset is still to come. Use
//! rises within a window, so a read before that reset nearly always says what
//! the stored reading does. It does not when the login's owner has its
//! allowance reset in mid-window (issue #4031), so each cycle reads one of
//! these logins all the same (`walk_recheck.rs`). Above the ceiling the login
//! is a target only as weekly room with session room (issue #3860), decided
//! on the stored reading, which the confirmation reads again before a swap.
//!
//! In every watch cycle, interval and event alike, a candidate is not read
//! when its [`Stored`] reading stands under this rule at the cycle's clock
//! `now`:
//!
//! - a spending window has a stated reset after `now`. A spending window is
//!   the all-models week at 100% or above `--target-week-max`, or a per-model
//!   week at 100% whose model is not named in `--overflow-ignores-model-week`.
//!   A login at exactly the ceiling can still be chosen, so it is read.
//!   Issue #3728: so is the session at or above `--session-at` (a session at
//!   100% included). Until the session resets a read is not expected to show
//!   the login below the line, which is what a watch cycle's walk needs to
//!   stop at it (`walk_read`). Such a login can still
//!   be chosen as a target at or above the line when no login below it has
//!   room: it is decided on the stored reading, and the freshness gate reads
//!   it before any swap to it, as below;
//! - every session and all-models window the reading reports has a stated
//!   reset after `now`, the rule of [`Stored::usable`], with no `--interval`
//!   age limit. The no-room record and the overflow regain time take a full
//!   window's reset as the time the login regains room, so a reading with a
//!   window already reset never stands for the login;
//! - the reading is dated no later than `now`;
//! - the login's bound account is the one the reading was kept under, and
//!   any per-model weeks it reports were read under that account
//!   ([`models_belong`](super::models_belong)).
//!
//! The reading enters the decision unchanged and marked `carried`, with
//! `observed_at` the time it was taken, as an event cycle's stored readings
//! are. It has no reading time in the cycle, so the freshness gate reads the
//! login again before any swap to it.
//!
//! Issue #3717: each login taken this way for a spending window is recorded
//! in the usage history as spent ([`mark`]), with when no spending window of
//! its reading is left and the all-models week it then holds, so `rotate
//! status` counts it as a login with no room rather than as one the cycle
//! did not read. A login taken for its session alone (#3728) is not spent:
//! its week can have room, so the history records its kept reading as any
//! cycle's stored reading, and `rotate status` counts it from that reading.
//! Issue #3860: nor is a login taken only for an all-models week above
//! `--target-week-max` and below 100%, which may be weekly room above the
//! ceiling; only a week at 100% gets the mark. Each cycle that keeps such a
//! reading records it in its own history line, at the time it was taken
//! ([`kept_above`]), so `rotate status` counts the login from that line and
//! not from an older one.
//!
//! Two things end the skip; no timer, retry, poll or setting does. A read of
//! `walk_recheck.rs` that shows room ends it at once. Otherwise the first
//! cycle whose clock is at or after the reset of the reading's session or
//! all-models window, or the reset of the last of its spending windows, reads
//! the login once. Either reading replaces the stored one ([`Stored::keep`]).
//! A per-model week's reset ends the skip only when no other spending window
//! is left. The live login is never a candidate, so it is read in
//! every cycle. Credit (overflow) logins are read as before: a credit login
//! can be chosen whatever its plan week shows, and its read carries the
//! spend-limit state. A one-shot `rotate` and `--dry-run` run in a new
//! process with nothing stored, so they read every login.

use super::super::super::decide::Probed;
use super::super::super::observe::Snap;
use super::super::super::settings::Settings;
use super::super::Ctx;
use super::Stored;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_history::{Spent, whole_pct};
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "tests_issue_3716_cycle.rs"]
mod tests;
#[cfg(test)]
#[path = "tests_issue_3717_cycle.rs"]
mod tests_3717;
#[cfg(test)]
#[path = "tests_issue_3860_status.rs"]
mod tests_3860_status;
#[cfg(test)]
#[path = "tests_issue_4031_cycle.rs"]
mod tests_4031;
#[cfg(test)]
#[path = "tests_issue_4031_record.rs"]
mod tests_4031_record;

impl Stored {
    /// The reading kept for `name`, marked as [`Stored::usable`] marks it,
    /// when it stands for the login at `now` under the spent rule of this
    /// module, as kept under the login's account `account`. The per-model
    /// weeks are taken as the account's; the caller checks that.
    fn spent(
        &self,
        name: &ProfileName,
        account: &super::super::super::identify::Account,
        s: &Settings,
        now: i64,
    ) -> Option<Probed> {
        if !self
            .accounts
            .get(name)
            .is_some_and(|kept| kept.same(account))
        {
            return None;
        }
        let p = self.usable(name, now, i64::MAX)?;
        (spent_until(&p, s, now).is_some() || session_full(&p, s, now)).then_some(p)
    }
}

/// When the last window of `p` that leaves the login no room as a target
/// resets, if any has a stated reset after `now`: the all-models week at 100%
/// or above `--target-week-max`, or a per-model week at 100% for a model not
/// named in `--overflow-ignores-model-week`. `None` when no such window is
/// open.
fn spent_until(p: &Probed, s: &Settings, now: i64) -> Option<i64> {
    spending_until(p, s, now, s.target_week_max)
}

/// [`spent_until`] with the all-models week spending above `ceiling`.
fn spending_until(p: &Probed, s: &Settings, now: i64, ceiling: u8) -> Option<i64> {
    let open = |reset: Option<i64>| reset.filter(|r| *r > now);
    let ceiling = f64::from(ceiling);
    let week = p
        .windows
        .week
        .filter(|w| w.used >= 100.0 || w.used > ceiling)
        .and_then(|w| open(w.resets_at));
    let models = p.windows.week_models.iter().filter_map(|w| {
        let spending = s.models.counts_week(&w.label)
            && w.used_percentage >= 100.0
            && !s.overflow_ignores_model_week.contains(&w.label);
        open(w.resets_at).filter(|_| spending)
    });
    week.into_iter().chain(models).max()
}

/// Issue #3728: whether the session of `p` is at or above `--session-at`
/// with a stated reset after `now`. Such a login is not read, but it is not
/// spent: its week can have room, so it gets no [`mark`].
fn session_full(p: &Probed, s: &Settings, now: i64) -> bool {
    let line = f64::from(s.session_at);
    let open = |reset: Option<i64>| reset.is_some_and(|r| r > now);
    p.windows
        .session
        .is_some_and(|w| open(w.resets_at) && w.used >= line)
}

/// Issue #3717: the spent mark of `p`, a reading [`split`] took in place of a
/// read at `now`. `until` is when no spending window of it is left
/// ([`spent_until`]), counting the all-models week only at 100%: issue
/// #3860, a week above `--target-week-max` and below 100% may be weekly room
/// above the ceiling, so it is not marked spent. `w_after` is the all-models week still used then: 0
/// when that week's stated reset is at or before `until`, its figure (whole,
/// half away from zero) when it resets later, and 100 when the reading has
/// no all-models week or no stated reset for it.
fn mark(p: &Probed, s: &Settings, now: i64) -> Option<Spent> {
    let until = spending_until(p, s, now, 100)?;
    let w_after = match p.windows.week.and_then(|w| Some((w.used, w.resets_at?))) {
        Some((_, reset)) if reset <= until => 0,
        Some((used, _)) => whole_pct(used).unwrap_or(100),
        None => 100,
    };
    Some(Spent { until, w_after })
}

/// Issue #3717: the spent mark of each stored reading [`split`] kept, by
/// login, for the usage history line of the watch cycle at `now`. A reading
/// kept for its session alone has none.
pub(super) fn marks(
    spent: &[(ProfileName, Probed)],
    s: &Settings,
    now: i64,
) -> BTreeMap<ProfileName, Spent> {
    spent
        .iter()
        .filter_map(|(name, p)| Some((name.clone(), mark(p, s, now)?)))
        .collect()
}

/// Issue #3860, review round 7: the logins of `spent` kept for an all-models
/// week above `--target-week-max` and below 100% alone: a spending window
/// under this module's rule ([`spent_until`]) and no [`mark`]. Such a login
/// may be weekly room above the ceiling, so the usage history records it
/// from its kept reading in the cycle's own line (`history::record`), and
/// `rotate status` counts it from that line.
pub(super) fn kept_above(
    spent: &[(ProfileName, Probed)],
    s: &Settings,
    now: i64,
) -> Vec<ProfileName> {
    spent
        .iter()
        .filter(|(_, p)| spent_until(p, s, now).is_some() && mark(p, s, now).is_none())
        .map(|(name, _)| name.clone())
        .collect()
}

/// `candidates` split into the logins a watch cycle at `now` reads and the
/// stored readings of the spent ones that stand for them, each in the order
/// of `candidates`. Credit logins and logins with no bound account are read.
pub(super) fn split(
    ctx: &Ctx,
    snap: &Snap,
    candidates: &[ProfileName],
    now: i64,
) -> (Vec<ProfileName>, Vec<(ProfileName, Probed)>) {
    let overflow = snap.decision_overflow();
    let (mut read, mut stored) = (Vec::new(), Vec::new());
    for name in candidates {
        let kept = snap
            .measured_account(name)
            .filter(|_| !overflow.iter().any(|e| &e.name == name))
            .and_then(|account| ctx.stored.spent(name, account, &ctx.settings, now))
            .filter(|p| super::models_belong(ctx, snap, name, p));
        match kept {
            Some(p) => stored.push((name.clone(), p)),
            None => read.push(name.clone()),
        }
    }
    (read, stored)
}
