//! Issue #4103: the reading of the live login that another command stored in
//! `usage.json` after the rotator's last good one, for
//! [`last_due`](super::last_due) while the login's reads answer HTTP 429.
//! Read-only, as the parent module is.

use super::super::super::super::cycle::Ctx;
use super::super::super::super::decide::Probed;
use super::super::series::{Point, SESSION_WINDOW_SECS, Weeks, contradicts};
use super::stored_full;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_passive;

/// A stored reading that is newer than the last good one.
///
/// A direct reading takes the place of the last good one for each figure read
/// with it. Any other stored figure only raises: the status line writes old
/// figures again with new times, and a direct reading keeps a model's week
/// that the usage endpoint did not give. Such a figure is not carried, and it
/// restarts neither the carry of the last good one nor the age limit, so the
/// host never leaves later with it than with nothing stored.
#[derive(Clone, Copy)]
pub(super) struct Newer {
    /// Every figure the reading holds.
    pub shown: Point,
    /// The figures a direct reading was read with; `None` for one that the
    /// status line stored.
    pub direct: Option<Point>,
}

impl Newer {
    /// The stored reading of the live login `name` taken after `last`, the
    /// newest one the rotator knows of. One from the status line counts only
    /// next to a `last` that it does not contradict (#2211).
    pub fn stored(ctx: &Ctx, name: &ProfileName, last: Option<Point>, t: i64) -> Option<Self> {
        let shown = stored_full(ctx, name, t).filter(|s| last.is_none_or(|l| s.at > l.at))?;
        let max_age = u64::try_from(SESSION_WINDOW_SECS).ok()?;
        let direct = usage_passive::fresh_direct(ctx.store.root(), name, max_age, t)
            .filter(|r| r.observed_at == Some(shown.at))
            .map(|r| Point {
                weeks: Weeks::read(&Probed::from_report(&r), shown.at),
                ..shown
            });
        let stands = last.is_some_and(|l| !contradicts(&l, shown.session, shown.resets));
        (direct.is_some() || stands).then_some(Self { shown, direct })
    }
}
