//! `platform_blocked`, split from `switch.rs` (issue #3988) so that file
//! stays within its size.

use super::super::ledger::RotateState;
use super::super::platform_block;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::kind::{self, Kind};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::store::ProfileStore;
use std::path::Path;

/// `PlatformBlocked` when `name` is an API-key profile and the API-key
/// block is active (issue #1700). One block covers every API-key profile,
/// since they share the one Claude Platform credential. A ledger that
/// cannot be read fails the switch, since the block is then unknown.
pub(super) fn platform_blocked(
    rs: &RotateState,
    store: &ProfileStore,
    home: &Path,
    name: &ProfileName,
) -> Result<(), ProfileError> {
    if kind::kind_of(store, name, home) != Kind::Platform {
        return Ok(());
    }
    let Some(l) = rs.load_ledger()? else {
        return Ok(());
    };
    match platform_block::active(&l, now()) {
        Some(b) => Err(ProfileError::PlatformBlocked {
            name: name.to_string(),
            reason: b.reason.clone(),
            until: b.until,
        }),
        None => Ok(()),
    }
}
