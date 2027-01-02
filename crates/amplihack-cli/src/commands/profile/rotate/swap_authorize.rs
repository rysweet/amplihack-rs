//! Authorization shared by automatic rotation, switching, and recovery.
//! All trusted evidence is rechecked while refresh locks are held.

use super::identify::Account;
use super::identity_claims::{self, Claim, Claims};
use super::ledger::RotateState;
use super::login_identity::{Bound, Reader, SwapIdentity, UNAVAILABLE, unavailable_line};
use super::swap::Source;
use super::swap_expect::{ACCOUNT_MISMATCH, Pending};
use super::swap_outgoing::Outgoing;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::expected::Record;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

/// Report a refusal before any login movement.
pub fn refused(why: impl Into<String>) -> ProfileError {
    ProfileError::RotateRefused(why.into())
}

/// Report a failed identity read by its cause (issue #1962).
fn read_refused(cause: &'static str) -> ProfileError {
    refused(unavailable_line(cause))
}

/// Whether full trusted ledger provenance establishes this profile's ownership.
pub fn ledger_owns(l: &super::ledger::RotateLedger, name: &ProfileName, account: &Account) -> bool {
    l.live.as_deref() == Some(name.as_str())
        && l.account
            .as_deref()
            .is_some_and(|key| account.matches_key(key))
        && l.login_identity
            .as_ref()
            .is_some_and(|prior| prior.names(account))
}

/// Evidence required in addition to current expected records.
#[derive(Clone, Copy)]
pub enum Proof<'a> {
    /// A new operation must prove ownership from current state.
    Live,
    /// Recovery retains the complete original authorization, when available.
    Recovery(Option<&'a SwapIdentity>),
    /// A journal retained the ended outgoing file's original authorization.
    EndedRecovery(&'a super::ledger::RotateJournal),
}

/// Keep the final authorization tied to the accounts the accepted snapshot
/// measured. A target without a record still cannot change accounts in the
/// gap between revalidation and the refresh-locked swap guard.
pub fn check_snapshot(
    authorized: &Authorized,
    snapshot: Option<&super::observe::Snap>,
    to: &ProfileName,
) -> Result<(), ProfileError> {
    let Some(snapshot) = snapshot else {
        return Ok(());
    };
    let same = |a: Option<&Account>, b: Option<&Account>| match (a, b) {
        (Some(a), Some(b)) => a.same(b),
        (None, None) => true,
        _ => false,
    };
    let target = snapshot
        .candidate_accounts
        .iter()
        .find(|(name, _)| name == to);
    if (!snapshot.candidates.contains(to) && authorized.incoming.account().is_some())
        || !same(
            authorized.outgoing.account(),
            match &authorized.outgoing {
                Outgoing::Usable(_) | Outgoing::Absent if snapshot.ended_owner.is_none() => {
                    snapshot.trusted_live.as_ref()
                }
                Outgoing::Ended(_) if snapshot.trusted_live.is_none() => {
                    snapshot.ended_owner.as_ref()
                }
                _ => {
                    return Err(refused(
                        "live login authorization changed after revalidation",
                    ));
                }
            },
        )
        || !same(
            authorized.incoming.account(),
            target.and_then(|(_, a)| a.as_ref()),
        )
    {
        return Err(refused(
            "trusted login identity changed after revalidation; nothing moved",
        ));
    }
    Ok(())
}

/// Who asked for a swap. Issues #3777 and #3884: only [`Mover::Rotator`],
/// with its setting on, may hold Claude Code's account-move choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mover {
    /// A `profile switch`, a test primitive or any other hand move.
    Hand,
    /// The rotator's cycle: its decision's `may_cross` (S4) and its setting.
    Rotator {
        may_cross: bool,
        approve_moves: bool,
    },
}

impl Mover {
    /// The rotator's move under its decision's `may_cross` and its setting.
    pub fn rotator(may_cross: bool, approve_moves: bool) -> Self {
        Mover::Rotator {
            may_cross,
            approve_moves,
        }
    }

    /// The organisation rule [`check_org`] applies: none for a hand move.
    pub fn may_cross(self) -> Option<bool> {
        match self {
            Mover::Hand => None,
            Mover::Rotator { may_cross, .. } => Some(may_cross),
        }
    }
}

/// The refusal of a crossing the rotator's decision did not allow (S4).
pub const CROSS_REFUSED: &str =
    "the incoming login is in a different organisation from the live login";

/// Issue #2910 (S4): after authorisation, a rotator swap (`may_cross` is
/// `Some`) compares the organisations of the two logins authorisation read,
/// with no further read. A confirmed crossing the decision did not allow is
/// refused; one it allowed goes ahead with the crossing warning the cycle
/// writes, and an unknown organisation on either side goes ahead as before.
/// A hand switch passes `None` and is not checked. The swap runs it on both
/// authorisation reads, the first and the one the swap acts on.
///
/// It applies the decision's own rule (`affinity_pool::org_check`, the rule
/// of `affinity_pool::pool`), so on the organisations the decision saw it
/// never refuses. It refuses only when authorisation reads an organisation
/// the decision did not see and no earlier check caught the change:
/// revalidation reconsiders a target whose organisation changed while the
/// cycle measured, and `check_snapshot` refuses a login with a uuid whose
/// organisation changed after that. What is left is a login with no uuid,
/// which `Account::same` compares by e-mail alone, that changes organisation
/// under the lock. The refusal moves nothing, and the next cycle decides on a
/// snapshot that reads the new organisation, so that login is then a
/// crossing and the next qualifying login is chosen
/// (`tests_issue_2910_deployed`).
pub fn check_org(authorized: &Authorized, may_cross: Option<bool>) -> Result<(), ProfileError> {
    use super::observe::affinity::affinity_pool::{OrgCheck, org_check};
    let Some(may_cross) = may_cross else {
        return Ok(());
    };
    match org_check(
        authorized.outgoing.account().and_then(Account::org),
        authorized.incoming.account().and_then(Account::org),
        may_cross,
    ) {
        OrgCheck::Same | OrgCheck::Cross => Ok(()),
        OrgCheck::Refuse => Err(refused(CROSS_REFUSED)),
    }
}

/// Trusted accounts and ownership dependencies accepted for one swap.
pub struct Authorized {
    /// The login being filed under the outgoing profile.
    pub outgoing: Outgoing,
    /// The login being made live.
    pub incoming: Bound,
    /// Deferred expected-record update from these trusted accounts.
    pub pending: Pending,
    records: Vec<(ProfileName, Option<Record>)>,
    claims: Vec<Claims>,
}

impl Authorized {
    /// Whether every material observation still holds.
    pub fn current(&self, store: &ProfileStore) -> bool {
        self.current_ignoring(store, None)
    }
    /// Validate dependencies, allowing a directory introduced by adoption.
    pub fn current_ignoring(&self, store: &ProfileStore, introduced: Option<&ProfileName>) -> bool {
        let Ok(state) = State::new(store.root()) else {
            return false;
        };
        self.outgoing.current(store)
            && self.incoming.current()
            && self
                .records
                .iter()
                .all(|(n, r)| identity_claims::record(&state, n).as_ref() == Ok(r))
            && self
                .claims
                .iter()
                .all(|c| c.current_ignoring(store, &state, introduced))
    }
    /// Compare full identities and expected records across fresh readings.
    pub fn same(&self, next: &Self) -> bool {
        self.outgoing.same(&next.outgoing)
            && self.incoming.same(&next.incoming)
            && self.records == next.records
    }
}

/// Authorizes the actual login at each supplied directory, including the
/// outgoing login temporarily in the target after an interrupted exchange.
#[allow(clippy::too_many_arguments)]
pub fn authorize(
    store: &ProfileStore,
    rs: &RotateState,
    from: &Source,
    to: &ProfileName,
    outgoing_dir: &Path,
    incoming_dir: &Path,
    platform_in: bool,
    platform_out: bool,
    reader: Reader<'_>,
    proof: Proof<'_>,
) -> Result<Authorized, ProfileError> {
    if let Source::Profile(name) = from {
        let dir = store
            .verify_profile_dir(name)
            .map_err(|_| refused(UNAVAILABLE))?;
        let creds = dir.join(crate::commands::profile::auto_switch::kit::CREDS);
        // Issue #3988: the rotator's recorded link is no login of its own.
        if dir != outgoing_dir
            && crate::commands::profile::auto_switch::kit::exists(&creds)
            && !super::swap_check::credit_linked(&creds)
        {
            return Err(refused(UNAVAILABLE));
        }
    }
    let state = State::new(store.root()).map_err(|_| refused(UNAVAILABLE))?;
    // Issue #3945: only a new swap renews an expired login before reading it.
    let renew = matches!(proof, Proof::Live);
    let outgoing = Outgoing::read(store, rs, from, outgoing_dir, platform_out, reader, proof)?;
    if rs
        .load_ledger()?
        .as_ref()
        .is_some_and(|l| super::needs_sign_in::blocked(l, to.as_str(), incoming_dir))
    {
        return Err(refused(format!(
            "profile {to} needs sign-in; its preserved login is ineligible"
        )));
    }
    let incoming = if renew {
        reader.bound_renewed(incoming_dir, platform_in)
    } else {
        reader.bound(incoming_dir, platform_in)
    }
    .map_err(read_refused)?;
    if let Proof::Recovery(Some(prior)) = proof
        && !prior.names(outgoing.account(), incoming.account())
    {
        return Err(refused(
            "trusted login identity conflicts with the swap journal; no recovery movement",
        ));
    }
    if let Proof::EndedRecovery(j) = proof
        && !j
            .identity
            .as_ref()
            .is_some_and(|prior| prior.names(outgoing.account(), incoming.account()))
    {
        return Err(refused(
            "ended login recovery conflicts with the swap journal",
        ));
    }
    // Issue #3945: a blocked claim scan is refused naming its profile.
    let scan = |except: Option<&ProfileName>, a: &Account, ignored: Option<&Path>| {
        identity_claims::scan_for_swap(store, &state, except, a, reader, ignored, renew)
            .map_err(|blocked| refused(blocked.swap_line()))
    };
    let mut records = Vec::new();
    let mut claims = Vec::new();
    let incoming_record = identity_claims::record(&state, to).map_err(refused)?;
    if matches!(proof, Proof::Recovery(None))
        && incoming.account().is_some()
        && incoming_record.is_none()
    {
        return Err(refused(
            "trusted login identity: legacy journal lacks incoming ownership evidence",
        ));
    }
    if let Some(a) = incoming.account() {
        match &incoming_record {
            Some(r) if !r.names(a) => {
                return Err(refused(format!(
                    "trusted login identity conflicts with the account recorded for profile {to}"
                )));
            }
            None => {
                // The dead outgoing file was authorized separately. Keep
                // its record in the claim scan without asking it for a
                // successful identity. The incoming account cannot be it.
                let ended = outgoing.marker().is_some();
                if ended && outgoing.account().is_some_and(|old| old.same(a)) {
                    return Err(refused("incoming login is the ended account"));
                }
                let scan = scan(Some(to), a, ended.then_some(outgoing_dir))?;
                if matches!(scan.claim, Claim::Claimed) {
                    let refused_login = Box::new((incoming, scan));
                    reader.budget.claimed.replace(Some(refused_login));
                    return Err(refused(
                        "trusted login identity: incoming login is claimed by another profile",
                    ));
                }
                claims.push(scan);
            }
            _ => {}
        }
    }
    records.push((to.clone(), incoming_record));
    let pending = match (from, outgoing.account()) {
        _ if outgoing.marker().is_some() => Pending::Nothing,
        (Source::Profile(name), Some(a)) => {
            let rec = identity_claims::record(&state, name).map_err(refused)?;
            let pending = match &rec {
                Some(r) if !r.names(a) => {
                    return Err(refused(format!("{ACCOUNT_MISMATCH} {name}")));
                }
                Some(_) => super::swap_expect::relabel_for(store, name, a),
                None => {
                    let came_from = match proof {
                        Proof::Recovery(Some(prior)) => {
                            prior.outgoing.as_ref().is_some_and(|p| p.names(a))
                        }
                        _ => rs.load_ledger()?.is_some_and(|l| ledger_owns(&l, name, a)),
                    };
                    if !came_from {
                        return Err(refused(format!(
                            "trusted login identity: outgoing ownership is not established; run: amplihack profile seed-record {name}"
                        )));
                    }
                    let scan = scan(Some(name), a, Some(outgoing_dir))?;
                    if matches!(scan.claim, Claim::Claimed) {
                        return Err(refused(
                            "trusted login identity: outgoing login is claimed by another profile",
                        ));
                    }
                    claims.push(scan);
                    Pending::Backfill(a.clone())
                }
            };
            records.push((name.clone(), rec));
            pending
        }
        (Source::Adopt, Some(a)) => {
            let scan = scan(None, a, Some(outgoing_dir))?;
            let claimed = matches!(scan.claim, Claim::Claimed);
            claims.push(scan);
            if claimed {
                Pending::AdoptedUnrecorded
            } else {
                Pending::Adopted(a.clone())
            }
        }
        (Source::Empty, _) | (_, None) => Pending::Nothing,
    };
    let auth = Authorized {
        outgoing,
        incoming,
        pending,
        records,
        claims,
    };
    if !auth.current(store) {
        return Err(refused(UNAVAILABLE));
    }
    Ok(auth)
}

/// Account checks that need no claim scan, for the completed placement of
/// an interrupted swap. An existing unusable record always refuses.
pub fn check_record(
    store: &ProfileStore,
    name: &ProfileName,
    account: Option<&Account>,
) -> Result<(), ProfileError> {
    let state = State::new(store.root()).map_err(|_| refused(UNAVAILABLE))?;
    let rec = identity_claims::record(&state, name).map_err(refused)?;
    if let (Some(r), Some(a)) = (rec, account)
        && !r.names(a)
    {
        return Err(refused(format!(
            "trusted login identity conflicts with the account recorded for profile {name}"
        )));
    }
    Ok(())
}

#[cfg(all(test, unix))]
#[path = "tests_issue_3945_swap.rs"]
mod tests_issue_3945_swap;
