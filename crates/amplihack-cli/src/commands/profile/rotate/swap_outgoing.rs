//! Keep an ended login's ownership proof distinct from a fresh identity.
use super::identify::Account;
use super::ledger::RotateState;
use super::login_identity::{Bound, Ended, Reader, UNAVAILABLE, unavailable_line};
use super::swap::Source;
use super::swap_authorize::{Proof, refused};
use crate::commands::profile::ProfileError;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

pub enum Outgoing {
    Usable(Bound),
    Ended(Box<Ended>),
    /// Issue #4137: `~/.claude` never had a login, so none goes out.
    Absent,
}

impl Outgoing {
    /// The retained swap inode keeps a signed-out `{}` classified as OAuth,
    /// as in the snapshot. A replacement or legacy file keeps the ordinary
    /// kind policy; neither can gain ended-login recovery authorization.
    pub fn read(
        store: &ProfileStore,
        rs: &RotateState,
        from: &Source,
        dir: &Path,
        platform: bool,
        reader: Reader<'_>,
        proof: Proof<'_>,
    ) -> Result<Self, ProfileError> {
        if *from == Source::Empty {
            return Ok(Self::Absent);
        }
        if let Proof::EndedRecovery(j) = proof {
            return Ok(Self::Ended(Box::new(Ended::recover(
                store, rs, dir, j, reader,
            )?)));
        }
        let recorded_oauth = match proof {
            Proof::Recovery(Some(identity)) => identity.outgoing.is_some(),
            _ => rs.load_ledger()?.is_some_and(|l| {
                matches!(from, Source::Profile(n) if l.live.as_deref() == Some(n.as_str()))
                    && l.live_kind.is_none()
                    && (l.login_identity.is_some() || l.account.is_some())
                    && l.live_credentials.as_ref().is_some_and(|p| {
                        l.live.as_deref() == Some(p.profile.as_str())
                            && super::login_identity::retained_file(dir, p)
                    })
            }),
        };
        // Issue #3945: a new swap renews an expired login once first; a
        // failed renewal is the read's cause.
        let platform = platform && !recorded_oauth;
        let read = if matches!(proof, Proof::Live) {
            reader.bound_renewed(dir, platform)
        } else {
            reader.bound(dir, platform)
        };
        match read {
            Ok(login) => Ok(Self::Usable(login)),
            Err(cause)
                if matches!(proof, Proof::Live)
                    && crate::commands::profile::usage_direct::reason::ended_login(cause) =>
            {
                let home = dir.parent().ok_or_else(|| refused(UNAVAILABLE))?;
                let ended = Ended::read(store, rs, home, reader)?;
                if !matches!(from, Source::Profile(n) if n == &ended.owner) {
                    return Err(refused(
                        "ended login recovery owner differs from the outgoing profile",
                    ));
                }
                Ok(Self::Ended(Box::new(ended)))
            }
            Err(cause) => Err(refused(unavailable_line(cause))),
        }
    }

    pub fn account(&self) -> Option<&Account> {
        match self {
            Self::Usable(login) => login.account(),
            Self::Ended(login) => Some(&login.account),
            Self::Absent => None,
        }
    }

    pub fn current(&self, store: &ProfileStore) -> bool {
        match self {
            Self::Usable(login) => login.current(),
            Self::Ended(login) => {
                login.current(store, &super::ledger::RotateState::new(store.root()))
            }
            Self::Absent => true,
        }
    }

    pub fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Usable(a), Self::Usable(b)) => a.same(b),
            (Self::Ended(a), Self::Ended(b)) => a.owner == b.owner && a.account.same(&b.account),
            (Self::Absent, Self::Absent) => true,
            _ => false,
        }
    }

    pub fn marker(&self) -> Option<super::needs_sign_in::Login> {
        match self {
            Self::Usable(_) | Self::Absent => None,
            Self::Ended(login) => Some(login.marker()),
        }
    }
}
