//! The room the watch's walk of the candidates (`walk_read`) and its read
//! order (`walk_order`) look for in a plan login's reading: [`below`].
//!
//! Issue #3848: this module no longer lets a plan login whose read in the
//! cycle failed count as having room. Issue #3728 (points 5 and 6) had such
//! a login confirmed on the reading the watch kept of it after its windows'
//! stated resets, and made one test call on it so that the freshness gate
//! could take it on that reading. The gate now takes a target only on a
//! successful read made for the swap and rejects such a login without a
//! read, so neither the kept reading nor a call's answer could change the
//! swap. Both were removed: the walk reads on past such a login, and no test
//! call is made on it.

use super::super::decide::{Measured, Probed, target};
use super::super::settings::Settings;
use crate::commands::profile::name::ProfileName;

/// Whether `p` shows the plan login `name` eligible as a target (within
/// `--target-week-max`) and below `--session-at`, with no per-model week at
/// or above `--week-at`.
pub(in crate::commands::profile::rotate) fn below(
    s: &Settings,
    name: &ProfileName,
    p: &Probed,
) -> bool {
    let m = Measured::new(name.clone(), p);
    !m.windows.model_week_reached(s.week_at) && target::room_below_at(&m, s)
}
