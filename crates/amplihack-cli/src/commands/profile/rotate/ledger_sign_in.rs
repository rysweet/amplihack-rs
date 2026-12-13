//! Validation of optional sign-in recovery and display fields in the ledger.

use super::{ProfileError, ProfileName, RotateLedger, refuse};

pub(super) fn validate(ledger: &RotateLedger) -> Result<(), ProfileError> {
    if ledger
        .live_credentials
        .as_ref()
        .is_some_and(|p| ProfileName::parse(&p.profile).is_err() || p.ino == 0)
    {
        return Err(refuse("invalid live_credentials"));
    }
    if ledger
        .needs_sign_in
        .iter()
        .any(|(name, file)| ProfileName::parse(name).is_err() || !file.valid())
    {
        return Err(refuse("invalid needs_sign_in"));
    }
    if ledger
        .ended_observation
        .as_ref()
        .is_some_and(|file| !file.valid())
    {
        return Err(refuse("invalid ended_observation"));
    }
    Ok(())
}
