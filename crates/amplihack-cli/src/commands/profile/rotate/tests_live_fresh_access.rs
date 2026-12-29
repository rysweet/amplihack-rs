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

#[test]
fn issue_4153_a_rising_omitted_week_neither_makes_a_move_due_nor_rules_out_a_target() {
    use crate::commands::profile::rotate::decide::Measured;
    use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
        name, reporter,
    };
    use crate::commands::profile::rotate::settings::HostModels;
    use crate::commands::profile::rotate::tests_issue_1870::rd;
    use crate::commands::profile::usage_parse::UsageWindow;
    use amplihack_utils::limit_model::LimitModel::{Fable, Opus};

    let probe = |used| {
        let mut p = rd(10.0, 20.0, None);
        p.set_model_weeks(vec![UsageWindow {
            label: "Fable".into(),
            used_percentage: used,
            resets_at: Some(3600),
            observed_at: None,
            resets_text: None,
        }]);
        p
    };
    let mut series = Series::default();
    let live = name("work");
    let current = probe(85.0);
    series.note_weeks(&live, 0, 10.0, None, Weeks::of(&probe(75.0)), 0);
    series.note_weeks(&live, 60, 10.0, None, Weeks::of(&current), 60);
    let target = Measured::new(name("spare"), &probe(89.0));
    let mut s = reporter();
    for (model, counted) in [(Fable, true), (Opus, false)] {
        s.models = HostModels::of(&[model]);
        let due = super::week_ahead(&series, &current, None, &s, (60, 60));
        assert_eq!(due.is_some(), counted);
        assert_eq!(series.runs_out(Some(&live), &target, &s, 60), counted);
    }
}
