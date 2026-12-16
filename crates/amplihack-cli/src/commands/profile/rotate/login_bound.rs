//! Trusted file binding for both successful and failed identity reads.
use super::*;

impl Reader<'_> {
    /// Reads only an unchanged private regular login. Platform evidence
    /// requires the caller's kind policy. Failed reads are revalidated too:
    /// an ended-login answer about a replaced file cannot authorize recovery.
    pub fn bound(&self, dir: &Path, platform: bool) -> Result<Bound, &'static str> {
        let before = stamp(dir)?;
        let result = (|| {
            let kind = login_kind(&dir.join(CREDS));
            if kind == LoginKind::NoOAuth && !platform {
                // Only a positively absent token is conclusive. A nonempty
                // unknown document may be another login format, not sign-out.
                crate::commands::profile::usage_direct::token_present(dir)?;
                return Err(reason::UNREADABLE_CREDS);
            }
            // Excluded logins retain the existing local-only policy.
            if kind == LoginKind::OAuth && !self.budget.is_local_only(dir) {
                crate::commands::profile::usage_direct::token_present(dir)?;
            }
            if !self.budget.available() {
                return Err(BUDGET_SPENT);
            }
            let account = match kind {
                LoginKind::OAuth if self.budget.is_local_only(dir) => {
                    Some(self.budget.local_account(dir)?)
                }
                LoginKind::OAuth => Some(self.budget.read(self.read, dir)?),
                LoginKind::NoOAuth => None,
                LoginKind::Unreadable | LoginKind::Missing => return Err(LOGIN_UNTRUSTED),
            };
            Ok(Bound {
                dir: dir.to_path_buf(),
                stamp: before.clone(),
                account,
            })
        })();
        if !stamp(dir).is_ok_and(|now| now == before) {
            return Err(LOGIN_CHANGED);
        }
        result
    }

    /// A claim scan's read. A login with no oauth token, or whose sign-in
    /// ended, can claim no account (issue #3856). It comes back with no
    /// account and stays watched by [`Bound::current`]. Any other failure,
    /// or a login that changed during the read, keeps its error.
    pub fn claim_bound(&self, dir: &Path, platform: bool) -> Result<Bound, &'static str> {
        let before = stamp(dir)?;
        match self.bound(dir, platform) {
            Err(cause)
                if reason::ended_login(cause) && stamp(dir).is_ok_and(|now| now == before) =>
            {
                Ok(Bound {
                    dir: dir.to_path_buf(),
                    stamp: before,
                    account: None,
                })
            }
            result => result,
        }
    }

    /// Read an OAuth identity without accepting a platform login.
    pub fn oauth(&self, dir: &Path) -> Result<Account, &'static str> {
        self.bound(dir, false)?.account.ok_or(reason::NO_TOKEN)
    }
}

impl Bound {
    /// Issue #3945: a login that claims no account, watched by
    /// [`Bound::current`] so a change to it is still seen.
    pub(super) fn watched(dir: &Path) -> Result<Self, &'static str> {
        Ok(Self {
            dir: dir.to_path_buf(),
            stamp: stamp(dir)?,
            account: None,
        })
    }
}
