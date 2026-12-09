//! Issue #3716: a watch does not read a login again while the last reading
//! it took of the login shows a week spent whose stated reset is still to
//! come. Within one window a login's use only rises until the window resets,
//! so until then a read of such a login says nothing the stored reading does
//! not, and the login cannot be chosen as a target.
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
//!   100% included). Use only rises until the session resets, so until then
//!   a read cannot show the login below the line, which is what a watch
//!   cycle's walk needs to stop at it (`walk_read`). Such a login can still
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
//! No timer, retry, poll or setting ends the skip. The first cycle whose
//! clock is at or after the reset of the reading's session or all-models
//! window, or the reset of the last of its spending windows, reads the login
//! once, and that reading replaces the stored one ([`Stored::keep`]). A
//! per-model week's reset ends the skip only when no other spending window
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

#[cfg(test)]
#[path = "tests_issue_3716_cycle.rs"]
mod tests;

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
        spending(&p, s, now).then_some(p)
    }
}

/// Whether `p` has a window that leaves the login no room below the lines
/// until a stated reset after `now`: the all-models week at 100% or above
/// `--target-week-max`, a per-model week at 100% for a model not named in
/// `--overflow-ignores-model-week`, or (issue #3728) the session at or above
/// `--session-at`.
fn spending(p: &Probed, s: &Settings, now: i64) -> bool {
    let open = |reset: Option<i64>| reset.is_some_and(|r| r > now);
    let ceiling = f64::from(s.target_week_max);
    let line = f64::from(s.session_at);
    let session = (p.windows.session).is_some_and(|w| open(w.resets_at) && w.used >= line);
    let week = p
        .windows
        .week
        .is_some_and(|w| open(w.resets_at) && (w.used >= 100.0 || w.used > ceiling));
    let model = p.windows.week_models.iter().any(|w| {
        open(w.resets_at)
            && w.used_percentage >= 100.0
            && !s.overflow_ignores_model_week.contains(&w.label)
    });
    session || week || model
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
