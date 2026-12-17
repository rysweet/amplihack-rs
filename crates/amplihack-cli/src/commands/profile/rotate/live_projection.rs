//! Issue #3962: the rate and the look-ahead of the live projection, both
//! read from the [`Series`]. Pure state and functions of their arguments:
//! no file, process or clock. See "Projected swap" in
//! docs/reference/profile-command.md.

use super::{Point, Series};

impl Series {
    /// Session points per second: the larger of the rate from the first
    /// point to the last and, issue #3962, the rate between the two newest
    /// points, each over points at least `min_span` seconds apart (and at
    /// least one second). A rise that speeds up shows between the newest
    /// points first; the whole series dilutes it with the slow start.
    ///
    /// The rotator passes `--interval`. Two readings a few seconds apart, a
    /// direct read and a status line written just after it, say little
    /// about the rate, and a one-point rise over five seconds would project
    /// 24 points ahead over a 120-second interval. Over a span of at least
    /// one interval, `rate * interval` is never more than the rise the
    /// series has seen, and the look-ahead ([`Series::ahead`]) is at most
    /// two intervals, so the projection never adds more than twice that.
    pub fn rate(&self, min_span: i64) -> Option<f64> {
        let last = self.points.back()?;
        let over = |first: &Point| {
            let span = last.observation_span(first, min_span)?;
            let r = (last.session - first.session) / span as f64;
            r.is_finite().then_some(r)
        };
        let whole = over(self.points.front()?);
        let newest = self.points.iter().rev().nth(1).and_then(over);
        whole.into_iter().chain(newest).reduce(f64::max)
    }

    /// Issue #3962: notes that a cycle begins at `t`. A second call with the
    /// same clock, or an earlier one, changes nothing.
    pub fn begin_cycle(&mut self, t: i64) {
        let (_, this) = self.cycles;
        if this.is_none_or(|a| t > a) {
            self.cycles = (this, Some(t));
        }
    }

    /// Issue #3962: how far ahead the projection looks, in seconds:
    /// `--interval` (`interval`) plus the length of the last cycle, as the
    /// no-room record allows for. A watch loop waits `--interval` after a
    /// cycle ends, so that length is the time from the start of the cycle
    /// before this one to this one's, less `interval`: none for a cycle
    /// woken early or the first of a process, and at most `interval`.
    pub fn ahead(&self, interval: u64) -> u64 {
        let gap = match self.cycles {
            (Some(before), Some(this)) => u64::try_from(this - before).unwrap_or(0),
            _ => 0,
        };
        interval.saturating_add(gap.saturating_sub(interval).min(interval))
    }
}
