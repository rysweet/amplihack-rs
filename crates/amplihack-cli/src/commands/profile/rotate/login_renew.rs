//! Issue #2378: the one renewal of an expired candidate login before its
//! identity is read, and the cycle context's access to the identity reader.

use super::Reader;
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::identify::{Account, LoginKind, login_kind};
use crate::commands::profile::rotate::prelude::live_refresh::RefreshFn;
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
    /// only the read.
    pub fn oauth_renewed(
        &self,
        dir: &Path,
        renew: Option<(&Path, RefreshFn)>,
        now_ms: i64,
    ) -> Result<Account, &'static str> {
        if let Some((root, refresh)) = renew
            && let Err(why) = self.renew_once(dir, root, refresh, now_ms)
        {
            return Err(why);
        }
        self.oauth(dir)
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
            .map(|(_, r)| *r);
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
        let failed = refresh(root, dir).err();
        self.budget
            .renewed
            .borrow_mut()
            .push((dir.to_path_buf(), failed));
        failed.map_or(Ok(()), Err)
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
