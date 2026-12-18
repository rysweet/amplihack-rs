//! Test-only read access to the private state of a live `Series`.

use super::{Held, Series, Weeks};
use crate::commands::profile::name::ProfileName;

impl Series {
    /// [`Series::note_weeks`] with no weekly figures.
    pub fn note(
        &mut self,
        name: &ProfileName,
        at: i64,
        session: f64,
        resets: Option<i64>,
        t: i64,
    ) -> bool {
        self.note_weeks(name, at, session, resets, Weeks::default(), t)
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    /// Cycles in a row the cached figures have been unchanged.
    pub fn unchanged(&self) -> u32 {
        self.unchanged
    }

    /// Whether a disagreeing re-read has marked the cache as behind.
    pub fn behind(&self) -> bool {
        self.behind
    }
}

impl Series {
    /// The series as a watch cycle leaves it after a direct reading of
    /// `name` taken at `at`, at session `session`% and week `week`%, with
    /// no reset times, the clock at `t`.
    pub fn seed_direct(&mut self, name: &ProfileName, at: i64, session: f64, week: f64, t: i64) {
        self.seen(name, session, week, false);
        if self.note(name, at, session, None, t) {
            self.hold(
                name,
                Held {
                    at,
                    session,
                    week,
                    resets: None,
                    week_resets: None,
                },
            );
        }
    }
}
