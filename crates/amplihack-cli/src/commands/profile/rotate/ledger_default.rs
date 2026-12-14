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
            switch_reread: None,
            credit_pointed: None,
        }
    }
}

impl RotateState {
    /// `profile switch --none` (issues #3774 and #3733): sets the switch
    /// marker at `at`, so the next cycle reads the live login again. With
    /// `pointer_gone` (the release removed the pointer, or there was none)
    /// it also clears the `credit_pointed` marker. A pointer the release
    /// could not remove keeps its marker, so it is never left looking like a
    /// person's pointer that the rotator would not clear. Creates the
    /// default ledger when none exists.
    pub fn mark_release(&self, at: i64, pointer_gone: bool) -> Result<(), ProfileError> {
        let mut l = self.load_ledger()?.unwrap_or_default();
        l.switch_reread = Some(at);
        if pointer_gone {
            l.credit_pointed = None;
        }
        self.save_ledger(&l)
    }

    /// [`Self::mark_release`] for `profile switch --none`, which writes the
    /// ledger after the hold and the pointer are removed. Both markers are
    /// advisory, so a ledger that cannot be read or written does not fail
    /// the release: it is left as it was, with a warning on stderr. The next
    /// cycle then judges the live login by the usual staleness rules, and a
    /// `credit_pointed` marker left behind names no pointer, so nothing
    /// takes it for the rotator's until a pointer naming that login appears.
    pub fn note_release(&self, at: i64, pointer_gone: bool) {
        if let Err(e) = self.mark_release(at, pointer_gone) {
            eprintln!(
                "warning: the rotate ledger was not updated for the release ({e}); \
                 it may still mark a credit pointer as the rotator's"
            );
        }
    }
}
