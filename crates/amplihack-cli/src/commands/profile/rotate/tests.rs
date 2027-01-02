//! Test modules for `rotate` that no other test module uses, gathered here
//! so that `rotate/mod.rs` stays within its line budget
//! (`rotate_files_stay_within_the_line_budget`). Each file still sits beside
//! `mod.rs`; the glob import below keeps their `super::` paths pointing at
//! the `rotate` items they test.

#[allow(unused_imports)]
use super::*;

#[path = "tests_adopt_unreadable.rs"]
mod tests_adopt_unreadable;
#[path = "tests_autostart_owner.rs"]
mod tests_autostart_owner;
#[path = "tests_damp.rs"]
mod tests_damp;
#[path = "tests_decide.rs"]
mod tests_decide;
#[path = "tests_fixture_identity.rs"]
pub(super) mod tests_fixture_identity;
#[path = "tests_gate_record.rs"]
mod tests_gate_record;
#[path = "tests_identity_limits.rs"]
mod tests_identity_limits;
#[path = "tests_issue_1886_collide.rs"]
mod tests_issue_1886_collide;
#[path = "tests_issue_1947.rs"]
mod tests_issue_1947;
#[path = "tests_issue_2136.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_2136;
#[path = "tests_issue_2211.rs"]
mod tests_issue_2211;
#[macro_use]
#[path = "tests_issue_2211_cycle.rs"]
mod tests_issue_2211_cycle;
#[path = "tests_high_water.rs"]
mod tests_high_water;
#[path = "tests_issue_2885.rs"]
mod tests_issue_2885;
#[path = "tests_issue_2889_cycle.rs"]
mod tests_issue_2889_cycle;
#[path = "tests_issue_3181_budget.rs"]
mod tests_issue_3181_budget;
#[path = "tests_issue_3181_cycle.rs"]
mod tests_issue_3181_cycle;
#[path = "tests_issue_3217.rs"]
mod tests_issue_3217;
#[path = "tests_issue_3301_confirmation.rs"]
mod tests_issue_3301_confirmation;
#[path = "tests_issue_3301_reading.rs"]
mod tests_issue_3301_reading;
#[path = "tests_issue_3431.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3431;
#[path = "tests_issue_3458.rs"]
mod tests_issue_3458;
#[path = "tests_issue_3484_cycle.rs"]
mod tests_issue_3484_cycle;
#[path = "tests_issue_3486.rs"]
mod tests_issue_3486;
#[path = "tests_issue_3488.rs"]
mod tests_issue_3488;
#[path = "tests_issue_3489.rs"]
mod tests_issue_3489;
#[path = "tests_issue_3494_cycle.rs"]
mod tests_issue_3494_cycle;
#[path = "tests_issue_3504_cycle.rs"]
mod tests_issue_3504_cycle;
#[path = "tests_issue_3514_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3514_cycle;
#[path = "tests_issue_3515_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3515_cycle;
#[path = "tests_issue_3568_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3568_cycle;
#[path = "tests_issue_3627_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3627_cycle;
#[path = "tests_issue_3702_cycle.rs"]
mod tests_issue_3702_cycle;
#[path = "tests_issue_3702_target.rs"]
mod tests_issue_3702_target;
#[path = "tests_issue_3702_wake.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3702_wake;
#[path = "tests_issue_3726_shared.rs"]
mod tests_issue_3726_shared;
#[path = "tests_issue_3755_block.rs"]
mod tests_issue_3755_block;
#[path = "tests_issue_3758_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3758_cycle;
#[path = "tests_issue_3763.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3763;
#[path = "tests_issue_3765_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3765_cycle;
#[path = "tests_issue_3768_avoid.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3768_avoid;
#[path = "tests_issue_3768_check.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3768_check;
#[path = "tests_issue_3768_claude.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3768_claude;
#[path = "tests_issue_3774_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3774_cycle;
#[path = "tests_issue_3777_cycle.rs"]
#[cfg(target_os = "linux")]
pub(super) mod tests_issue_3777_cycle;
#[path = "tests_issue_3778_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3778_cycle;
#[path = "tests_issue_3783_moved.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3783_moved;
#[path = "tests_issue_3804_cycle.rs"]
mod tests_issue_3804_cycle;
#[path = "tests_issue_3804_msg.rs"]
mod tests_issue_3804_msg;
#[path = "tests_issue_3810.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3810;
#[path = "tests_issue_3812.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3812;
#[path = "tests_issue_3818_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3818_cycle;
#[path = "tests_issue_3851_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3851_cycle;
#[path = "tests_issue_3860_order.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3860_order;
#[path = "tests_issue_3867_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3867_cycle;
#[path = "tests_issue_3867_round2.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3867_round2;
#[path = "tests_issue_3867_rulings.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3867_rulings;
#[path = "tests_issue_3867_settings.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3867_settings;
#[path = "tests_issue_3879_rulings.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3879_rulings;
#[path = "tests_issue_3884_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3884_cycle;
#[path = "tests_issue_3884_rulings.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3884_rulings;
#[path = "tests_issue_3977_cycle.rs"]
mod tests_issue_3977_cycle;
#[path = "tests_issue_3987_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3987_cycle;
#[path = "tests_issue_3987_hook.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3987_hook;
#[path = "tests_issue_3987_stored.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3987_stored;
#[path = "tests_issue_3994_failed_read.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3994_failed_read;
#[path = "tests_issue_3997.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3997;
#[path = "tests_issue_3997_key.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3997_key;
#[path = "tests_issue_4026.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_4026;
#[path = "tests_issue_4035.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_4035;
#[path = "tests_issue_4046.rs"]
mod tests_issue_4046;
#[path = "tests_ledger.rs"]
mod tests_ledger;
#[path = "tests_live_readers.rs"]
mod tests_live_readers;
#[path = "tests_log.rs"]
mod tests_log;
#[path = "tests_login_identity.rs"]
mod tests_login_identity;
#[path = "tests_overflow.rs"]
mod tests_overflow;
#[path = "tests_owner.rs"]
mod tests_owner;
#[path = "tests_pin_platform.rs"]
mod tests_pin_platform;
#[path = "tests_platform.rs"]
mod tests_platform;
#[path = "tests_platform_identify.rs"]
mod tests_platform_identify;
#[path = "tests_settings.rs"]
mod tests_settings;
#[path = "tests_step_block.rs"]
mod tests_step_block;
#[path = "tests_swap_record.rs"]
mod tests_swap_record;

#[path = "tests_issue_3808_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3808_cycle;
#[path = "tests_issue_3808_handfix.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3808_handfix;
#[path = "tests_issue_3808_parked_status.rs"]
mod tests_issue_3808_parked_status;
#[path = "tests_issue_3808_status.rs"]
mod tests_issue_3808_status;
#[path = "tests_issue_3981_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3981_cycle;
#[path = "tests_issue_3981_live.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3981_live;
#[path = "tests_issue_3981_reading.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_3981_reading;
#[path = "tests_issue_4238_cycle.rs"]
#[cfg(target_os = "linux")]
mod tests_issue_4238_cycle;
