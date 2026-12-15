//! The empty rotate ledger, split from `ledger.rs` for its line budget.

use super::{RotateLedger, RotateState, VERSION, high_water, model_limit};
use crate::commands::profile::ProfileError;
use std::collections::BTreeMap;

impl Default for RotateLedger {
    fn default() -> Self {
        Self {
            version: VERSION,
            live: None,
            account: None,
            login_identity: None,
            live_credentials: None,
            needs_sign_in: BTreeMap::new(),
            ended_observation: None,
            since: None,
            swapped_at: None,
            live_login_at: None,
            previous: None,
            alert: None,
            advisory_alert: None,
            last_cycle: None,
            overflow_blocked: BTreeMap::new(),
            guidance: None,
            hand_suspect: None,
            home_unreadable_since: None,
            lost_login: Vec::new(),
            live_kind: None,
            platform_block: None,
            no_room: None,
            swapped_away: BTreeMap::new(),
            high_water: high_water::HighWater::default(),
            model_limits: model_limit::ModelLimits::default(),
            sign_in_end_alerts: BTreeMap::new(),
            login_files: BTreeMap::new(),
            login_files_left_out: Vec::new(),
            switch_reread: None,
        }
    }
}

impl RotateState {
    /// Issue #3774: sets the switch marker at `at`, so the next cycle reads
    /// the live login again. Creates the default ledger when none exists.
    pub fn mark_switch_reread(&self, at: i64) -> Result<(), ProfileError> {
        let mut l = self.load_ledger()?.unwrap_or_default();
        l.switch_reread = Some(at);
        self.save_ledger(&l)
    }

    /// Issue #3774: [`Self::mark_switch_reread`] for `profile switch --none`,
    /// which writes the marker after the hold is removed. The marker is
    /// advisory, so a ledger that cannot be read or written does not fail the
    /// release: it is left as it was, with a warning on stderr, and the next
    /// cycle judges the live login by the usual staleness rules.
    pub fn note_switch_reread(&self, at: i64) {
        if let Err(e) = self.mark_switch_reread(at) {
            eprintln!(
                "warning: the rotate ledger was not marked for a fresh read of the live login ({e})"
            );
        }
    }
}
