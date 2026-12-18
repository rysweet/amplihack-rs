//! Issue #2378: the one renewal of an expired candidate login before its
//! identity is read, and the cycle context's access to the identity reader.

use super::identity_read_timeout;
use super::{Bound, Budget, Reader};
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::identify::{Account, LoginKind, login_kind};
use crate::commands::profile::rotate::prelude::live_refresh::RefreshFn;
use crate::commands::profile::usage_direct::{Refused, Rejection, reason};
use std::path::{Path, PathBuf};

impl Reader<'_> {
    /// Issue #2378: [`Self::oauth`], after one renewal of an expired login.
    /// When `renew` is given, the folder holds an OAuth login that is not
    /// local-only (#2218), the budget allows another read and the token's
    /// `expiresAt` is at or before `now_ms` (epoch milliseconds, UTC), the
    /// login is refreshed once through `renew` (the usage read's refresh,
    /// under `.oauth_refresh.lock`) before [`Self::bound`] takes its stamp,
    /// and then read once. A refresh that fails ends the read with its
    /// reason, with no identity request. A folder already tried this cycle is
    /// not refreshed again: a failure gives the same reason, and a success
    /// only the read. [`Budget::reset`] clears the record at each cycle start,
    /// so a login the server rejected is tried once in every cycle.
    ///
    /// Issue #3968: the read compares the token's `expiresAt` with the UTC
    /// clock at the moment of the read, which is later than `now_ms`. A
    /// token that lapses in between is not passed over as `token expired`:
    /// it gets the same one renewal, with the expiry checked on that clock,
    /// and is then read once more. It is never a second renewal: a folder
    /// this cycle already tried gives that attempt's result, so a folder
    /// renewed earlier in the cycle whose token is found lapsed again is
    /// still read as `token expired`. Without this, the next cycle, whose
    /// clock is taken after the lapse, renews the login: the race costs one
    /// cycle (`tests_issue_3968_cycle`, the two-cycle test).
    pub fn oauth_renewed(
        &self,
        dir: &Path,
        renew: Option<(&Path, RefreshFn)>,
        now_ms: i64,
    ) -> Result<Account, &'static str> {
        let Some((root, refresh)) = renew else {
            return self.oauth(dir);
        };
        self.renew_once(dir, root, refresh, now_ms)?;
        match self.oauth(dir) {
            Err(reason::EXPIRED) => {
                let read_ms = chrono::Utc::now().timestamp_millis().max(now_ms);
                self.renew_once(dir, root, refresh, read_ms)?;
                self.oauth(dir)
            }
            read => read,
        }
    }

    fn renew_once(
        &self,
        dir: &Path,
        root: &Path,
        refresh: RefreshFn,
        now_ms: i64,
    ) -> Result<(), &'static str> {
        let tried = self
            .budget
            .renewed
            .borrow()
            .iter()
            .find(|(d, _)| d == dir)
            .map(|(_, r)| r.as_ref().map(|refused| refused.why));
        if let Some(previous) = tried {
            return previous.map_or(Ok(()), Err);
        }
        let due = login_kind(&dir.join(CREDS)) == LoginKind::OAuth
            && !self.budget.is_local_only(dir)
            && self.budget.available()
            && crate::commands::profile::usage_direct::expired(dir, now_ms);
        if !due {
            return Ok(());
        }
        let failed = self.budget.renewal(|| refresh(root, dir)).err();
        let why = failed.as_ref().map(|refused| refused.why);
        self.budget
            .renewed
            .borrow_mut()
            .push((dir.to_path_buf(), failed));
        why.map_or(Ok(()), Err)
    }
}

impl Reader<'_> {
    /// Issue #3945: the one renewal a swap's own read makes of an expired
    /// login, through the refresh the cycle set ([`Budget::set_refresh`]).
    /// It is [`Self::renew_once`], so a folder this cycle already tried is
    /// not refreshed again, and a cycle that set no refresh sends nothing.
    fn swap_renewal(&self, dir: &Path) -> Result<(), &'static str> {
        let Some((root, refresh)) = self.budget.refresh.borrow().clone() else {
            return Ok(());
        };
        let now_ms = chrono::Utc::now().timestamp_millis();
        self.renew_once(dir, &root, refresh, now_ms)
    }

    /// Issue #3945: [`Self::bound`] for the outgoing or incoming login of a
    /// swap, after at most one renewal of an expired token. A renewal that
    /// fails ends the read with its reason.
    pub fn bound_renewed(&self, dir: &Path, platform: bool) -> Result<Bound, &'static str> {
        self.swap_renewal(dir)?;
        self.bound(dir, platform)
    }

    /// Issue #3945: a swap's claim-scan read of another profile's login.
    /// An expired OAuth login with a record (`recorded`) is not read or
    /// refreshed: its record claims, and its file stays watched. One with no
    /// record is renewed once, then read by [`Self::claim_bound`]. A renewal
    /// the token server rejects, or an expired login with no refresh token,
    /// claims nothing, as an ended sign-in does (#3856); any other failed
    /// renewal ends the read with its reason. A folder the lease view bars
    /// from refresh is never renewed: it is read as it is, so an expired
    /// login there stops the swap and the refusal names it. A cycle that set
    /// no refresh reads as [`Self::claim_bound`] does.
    pub fn claim_renewed(
        &self,
        dir: &Path,
        platform: bool,
        recorded: bool,
    ) -> Result<Bound, &'static str> {
        if self.budget.refresh.borrow().is_none() {
            return self.claim_bound(dir, platform);
        }
        let expired = login_kind(&dir.join(CREDS)) == LoginKind::OAuth
            && !self.budget.is_local_only(dir)
            && crate::commands::profile::usage_direct::expired(
                dir,
                chrono::Utc::now().timestamp_millis(),
            );
        if expired && recorded {
            return Bound::watched(dir);
        }
        if expired && self.lease_barred(dir) {
            return self.claim_bound(dir, platform);
        }
        match self.swap_renewal(dir) {
            Ok(()) => self.claim_bound(dir, platform),
            Err(why) if reason::refresh_rejected(why) || why == reason::NO_REFRESH_TOKEN => {
                Bound::watched(dir)
            }
            Err(why) if reason::ended_login(why) => self.claim_bound(dir, platform),
            Err(why) => Err(why),
        }
    }
}

impl Reader<'_> {
    /// Issue #3945: whether the lease view bars `dir` from refresh, as it
    /// bars the usage read (`no_refresh_dirs`): a folder that hosts another
    /// profile's login or has lent its own. A lease view that cannot be read
    /// bars every folder, as it does there.
    fn lease_barred(&self, dir: &Path) -> bool {
        let Some((root, _)) = self.budget.refresh.borrow().clone() else {
            return true;
        };
        let Ok(view) = crate::commands::profile::auto_switch::lease_view(&root) else {
            return true;
        };
        let Some(view) = view else {
            return false;
        };
        view.hosts
            .iter()
            .filter(|(host, live)| host != live)
            .any(|(host, live)| dir == root.join(host) || dir == root.join(live))
    }
}

impl Budget {
    /// Issue #3945: lets a swap's own reads renew an expired login once,
    /// through `refresh` with the profile `root`. A cycle that may write
    /// logins sets it; until then, and in a read-only run, nothing is sent.
    pub fn set_refresh(&self, root: &Path, refresh: RefreshFn) {
        *self.refresh.borrow_mut() = Some((root.to_path_buf(), refresh));
    }
}

impl Budget {
    /// Issue #2378: runs one renewal and charges it to the identity budget
    /// no more than an identity read could cost.
    ///
    /// A renewal that succeeds is charged nothing. Before #2378 the usage
    /// read made this same refresh, and the cycle excludes usage measurement
    /// from the budget (`exclude_measurement`); the renewal only moves that
    /// work ahead of the identity read, so a cycle with many expired but
    /// renewable logins has the same allowance for identity reads as before.
    ///
    /// A renewal that fails, by a refusal or a slow or failing token server,
    /// is charged at most [`identity_read_timeout`], the cost
    /// [`Budget::read`] allows an identity read that fails in transport.
    /// The refresh may run for up to its own limit (`LIVE_REFRESH_TIMEOUT`,
    /// 10 s); the excess is excluded. A few logins whose refresh hangs
    /// therefore cannot use up the allowance and leave the unexpired logins
    /// after them unread.
    pub(in crate::commands::profile::rotate) fn renewal(
        &self,
        refresh: impl FnOnce() -> Result<bool, Refused>,
    ) -> Result<bool, Refused> {
        let started = (self.now)();
        let result = refresh();
        let elapsed = (self.now)().saturating_duration_since(started);
        let charged = if result.is_ok() {
            std::time::Duration::ZERO
        } else {
            identity_read_timeout()
        };
        self.exclude(elapsed.saturating_sub(charged));
        result
    }
}

impl Budget {
    /// Issue #3748: the token server's refusal of this cycle's renewal of
    /// `dir`, when the server rejected it. Cleared by [`Budget::reset`].
    pub fn renewal_rejection(&self, dir: &Path) -> Option<Rejection> {
        self.renewed
            .borrow()
            .iter()
            .find(|(d, _)| d == dir)
            .and_then(|(_, r)| r.as_ref()?.rejection.clone())
    }
}

impl crate::commands::profile::rotate::cycle::Ctx {
    pub(in crate::commands::profile::rotate) fn identity_reader(&self) -> Reader<'_> {
        Reader {
            read: &self.identity,
            budget: &self.identity_budget,
        }
    }

    /// Issue #2218: the folders whose identity this cycle takes from local
    /// files only; replaces the previous set.
    pub(in crate::commands::profile::rotate) fn set_excluded_dirs(&self, dirs: Vec<PathBuf>) {
        self.identity_budget.set_local_only(&self.home, dirs);
    }

    /// Issue #2218: whether `~/.claude` holds an excluded login this cycle,
    /// so its identity is local evidence only and hand-change recovery,
    /// which would move logins on that evidence, does not run.
    pub(in crate::commands::profile::rotate) fn home_local_only(&self) -> bool {
        self.identity_budget
            .is_local_only(&self.home.join(".claude"))
    }
}

#[cfg(all(test, unix))]
#[path = "tests_issue_2378_cycle.rs"]
mod tests_issue_2378_cycle;

#[cfg(all(test, unix))]
#[path = "tests_issue_3968_cycle.rs"]
mod tests_issue_3968_cycle;
