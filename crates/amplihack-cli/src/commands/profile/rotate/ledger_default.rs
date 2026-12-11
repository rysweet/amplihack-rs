//! The empty rotate ledger, split from `ledger.rs` for its line budget.

use super::{RotateLedger, VERSION, high_water, model_limit};
use std::collections::BTreeMap;

impl Default for RotateLedger {
    fn default() -> Self {
        Self {
            version: VERSION,
            live: None,
            account: None,
            login_identity: None,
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
        }
    }
}
