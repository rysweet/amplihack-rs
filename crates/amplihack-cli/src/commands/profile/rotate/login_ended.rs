//! Ownership of a conclusively ended live login, separate from a fresh identity.
//! This proof authorizes preservation only. It never makes an incoming login
//! eligible or relaxes the ordinary identity reader.
use super::*;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, check_root_private};
use crate::commands::profile::expected::Record;
use crate::commands::profile::rotate::identity_claims::{self, Claim, Claims};
use crate::commands::profile::rotate::ledger::{RotateLedger, RotateState};
use crate::commands::profile::rotate::swap_authorize::{ledger_owns, refused};
use crate::commands::profile::store::ProfileStore;

const NO_PROOF: &str =
    "ended login recovery requires ledger ownership and the last swap's credential inode";
const WRONG_FILE: &str =
    "ended login recovery refused: live credential inode differs from the last swap";
const CONFLICT: &str = "ended login recovery refused: conflicting profile ownership";

/// Non-secret evidence retained until refresh-locked movement. The account
/// comes exclusively from the ledger, never from a failed read.
#[derive(Clone)]
pub struct Ended {
    pub owner: crate::commands::profile::name::ProfileName,
    pub account: Account,
    dir: PathBuf,
    stamp: Stamp,
    ledger: RotateLedger,
    record: Option<Record>,
    claims: Claims,
    preserved: bool,
}

impl Ended {
    /// Prove the ownership of the unchanged, private live file after one
    /// conclusive read. No state or credential file is written here.
    pub fn read(
        store: &ProfileStore,
        rs: &RotateState,
        home: &Path,
        reader: Reader<'_>,
    ) -> Result<Self, ProfileError> {
        check_root_private(store.root()).map_err(|_| refused(NO_PROOF))?;
        let dir = crate::commands::profile::rotate::swap::check_home(home)?;
        let before = stamp(&dir).map_err(refused)?;
        match reader.bound(&dir, false) {
            Err(cause) if reason::ended_login(cause) => (),
            Err(cause) => return Err(refused(unavailable_line(cause))),
            Ok(_) => return Err(refused("live login has no conclusive ended-login evidence")),
        };
        if stamp(&dir).as_ref() != Ok(&before) {
            return Err(refused(LOGIN_CHANGED));
        }
        let ledger = rs.load_ledger()?.ok_or_else(|| refused(NO_PROOF))?;
        let proof = ledger
            .live_credentials
            .as_ref()
            .ok_or_else(|| refused(NO_PROOF))?;
        let owner = ledger
            .live
            .as_deref()
            .and_then(|n| crate::commands::profile::name::ProfileName::parse(n).ok())
            .ok_or_else(|| refused(NO_PROOF))?;
        let account = ledger
            .login_identity
            .as_ref()
            .and_then(Identity::account)
            .ok_or_else(|| refused(NO_PROOF))?;
        if proof.profile != owner.as_str()
            || !ledger_owns(&ledger, &owner, &account)
            || ledger.live_kind.is_some()
        {
            return Err(refused(NO_PROOF));
        }
        if (proof.dev, proof.ino) != (before.file.dev, before.file.ino) {
            return Err(refused(WRONG_FILE));
        }
        let owner_dir = store
            .verify_profile_dir(&owner)
            .map_err(|_| refused(NO_PROOF))?;
        if !absent(&owner_dir.join(CREDS)) {
            return Err(refused(
                "ended login recovery refused: preservation destination is occupied or unsafe",
            ));
        }
        let state = State::new(store.root())?;
        let record = identity_claims::record(&state, &owner).map_err(refused)?;
        if record.as_ref().is_some_and(|r| !r.names(&account)) {
            return Err(refused(CONFLICT));
        }
        // Issue #3945: a new swap's scan, so an expired login is renewed
        // or claimed by its record, and a blocked scan names its profile.
        let claims = identity_claims::scan_for_swap(
            store,
            &state,
            Some(&owner),
            &account,
            reader,
            Some(&dir),
            true,
        )
        .map_err(|blocked| refused(blocked.swap_line()))?;
        if matches!(claims.claim, Claim::Claimed) {
            return Err(refused(CONFLICT));
        }
        let ended = Self {
            owner,
            account,
            dir,
            stamp: before,
            ledger,
            record,
            claims,
            preserved: false,
        };
        if !ended.current(store, rs) {
            return Err(refused(LOGIN_CHANGED));
        }
        Ok(ended)
    }

    /// Repeat all material dependencies immediately before preservation.
    pub fn current(&self, store: &ProfileStore, rs: &RotateState) -> bool {
        let Ok(state) = State::new(store.root()) else {
            return false;
        };
        stamp(&self.dir).as_ref() == Ok(&self.stamp)
            && rs.load_ledger().ok().flatten().as_ref() == Some(&self.ledger)
            && store
                .verify_profile_dir(&self.owner)
                .is_ok_and(|dir| (self.preserved && dir == self.dir) || absent(&dir.join(CREDS)))
            && identity_claims::record(&state, &self.owner).as_ref() == Ok(&self.record)
            && self.claims.current_ignoring(store, &state, None)
    }

    pub fn marker(&self) -> super::super::needs_sign_in::Login {
        super::super::needs_sign_in::Login {
            dev: self.stamp.file.dev,
            ino: self.stamp.file.ino,
            size: self.stamp.file.len,
            modified: self.stamp.file.modified,
        }
    }

    /// Rebind the original authorization retained in the private journal.
    /// The outgoing inode and metadata must still be the dead file, even
    /// after a rename changed its ctime. No failed read supplies an account.
    pub fn recover(
        store: &ProfileStore,
        rs: &RotateState,
        dir: &Path,
        journal: &super::super::ledger::RotateJournal,
        reader: Reader<'_>,
    ) -> Result<Self, ProfileError> {
        let marker = journal
            .ended_login
            .as_ref()
            .ok_or_else(|| refused(NO_PROOF))?;
        let owner = crate::commands::profile::name::ProfileName::parse(&journal.from)?;
        let owner_dir = store.verify_profile_dir(&owner)?;
        let before = stamp(dir).map_err(refused)?;
        if marker.ino != journal.live_ino || !marker.matches(dir) || journal.adopt {
            return Err(refused(WRONG_FILE));
        }
        let account = journal
            .identity
            .as_ref()
            .and_then(|i| i.outgoing.as_ref())
            .and_then(Identity::account)
            .ok_or_else(|| refused(NO_PROOF))?;
        let preserved = dir == owner_dir;
        if !preserved && !absent(&owner_dir.join(CREDS)) {
            return Err(refused(
                "ended login recovery refused: preservation destination is occupied or unsafe",
            ));
        }
        let state = State::new(store.root())?;
        let record = identity_claims::record(&state, &owner).map_err(refused)?;
        if record.as_ref().is_some_and(|r| !r.names(&account)) {
            return Err(refused(CONFLICT));
        }
        // Issue #3945: recovery renews nothing, but a blocked scan still
        // names its profile.
        let claims = identity_claims::scan_for_swap(
            store,
            &state,
            Some(&owner),
            &account,
            reader,
            Some(dir),
            false,
        )
        .map_err(|blocked| refused(blocked.swap_line()))?;
        if matches!(claims.claim, Claim::Claimed) {
            return Err(refused(CONFLICT));
        }
        let ended = Self {
            owner,
            account,
            dir: dir.to_path_buf(),
            stamp: before,
            ledger: rs.load_ledger()?.ok_or_else(|| refused(NO_PROOF))?,
            record,
            claims,
            preserved,
        };
        if !ended.current(store, rs) {
            return Err(refused(LOGIN_CHANGED));
        }
        Ok(ended)
    }
}

fn absent(path: &Path) -> bool {
    fs::symlink_metadata(path).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
        || crate::commands::profile::rotate::swap_check::credit_linked(path)
}

#[cfg(test)]
#[path = "tests_issue_3808_ended.rs"]
mod tests_issue_3808_ended;
