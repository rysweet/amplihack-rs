//! Issue #4036, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs`, with the helpers of `tests_issue_3962_walk.rs`
//! (the parent module): a live login whose usage read answers HTTP 429.
//!
//! - Its last figures are carried to the cycle's time at the highest rate
//!   between two neighbouring readings. The host leaves when a carried
//!   figure reaches its threshold, not for the age of the reading.
//! - With no rate the age limit stands, and the host moves only onto a login
//!   with more room than the live one was last seen to have.
//!
//! A login that fills up while its reads answer 429 is
//! `a_run_of_live_429s_is_left_when_the_projected_figure_nears_the_line` in
//! the parent module.

use super::super::model_week_counted::fable;
use super::*;
use crate::commands::profile::rotate::settings::HostModels;
use amplihack_utils::limit_model::LimitModel;

/// The time between two readings, in seconds.
const STEP: i64 = 56;

/// Runs a cycle at each of `ages` seconds after the last reading, at `last`,
/// with the live read answering 429 and the other logins at `others`% of
/// their session, and gives the age at which the host left.
fn left_at(c: &mut Ctx, last: i64, others: f64, ages: impl Iterator<Item = i64>) -> Option<i64> {
    refuse("work");
    let mut left = ages.filter(|age| {
        others_at(last + age, others);
        cycle(c, last + age, Mode::Watch) == CycleOutcome::Swapped
    });
    left.next()
}

/// The case of the issue, at `--session-at 95 --margin 3 --interval 30`: 27
/// readings rise from 0% to 39%, at most 3 points from one to the next, then
/// every read answers 429. At the sixth 429 the last reading is 354 seconds
/// old and the login is at 58% at most, so it stays. At 3 points in 56
/// seconds it is within the margin of 95% 990 seconds after that reading, so
/// it is left in the first cycle after that.
#[test]
fn a_live_429_far_from_the_line_is_kept_until_the_carried_figure_nears_it() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        rising_flags(&mut c);
        for k in 0..27 {
            let t = t0 + STEP * k;
            others_at(t, 60.0);
            set("work", rd(t, 3.0 * ((k + 1) / 2) as f64, 40.0));
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        }
        let ages = [59, 116, 173, 230, 287].into_iter();
        let ages = ages.chain((354..2000).step_by(57));
        let left = left_at(&mut c, t0 + STEP * 26, 60.0, ages);
        assert_eq!(left, Some(354 + 12 * 57), "{}", f.log());
    });
}

/// The live login has one reading, 39%, so there is no rate, and its reads
/// answer 429 past the age limit. A login at 78% has less room than the live
/// one was last seen to have, so the host stays, and it does not read such a
/// login again in each cycle. A login at 20% has more, so the host moves.
#[test]
fn with_no_rate_only_a_login_with_more_room_than_the_last_figure_is_taken() {
    for (session, moves) in [(78.0, false), (20.0, true)] {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            rising_flags(&mut c);
            let others = |t| {
                for who in &LOGINS[1..] {
                    set(who, rd(t, session, 30.0));
                }
            };
            others(t0);
            set("work", rd(t0, 39.0, 36.0));
            assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
            refuse("work");
            others(t0 + 301);
            let outcome = cycle(&mut c, t0 + 301, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome == CycleOutcome::Swapped, moves, "{session}: {log}");
            assert_eq!(f.live_is("work"), !moves, "{session}: {log}");
            if !moves {
                others(t0 + 358);
                let (outcome, got) = counted(&mut c, t0 + 358, Mode::Watch);
                let log = f.log();
                assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
                assert!(got.iter().sum::<usize>() < 4, "{got:?}: {log}");
            }
        });
    }
}

/// A week rises by a point a reading to 93%, five points under `--week-at
/// 98`, while the session stays at 20%. Then the live reads answer 429. The
/// host leaves in the cycle in which the carried week, one look-ahead on,
/// reaches 98%: 230 seconds after the last reading. The all-models week and
/// the week of a model that `--models` names are carried the same way.
#[test]
fn a_week_that_rises_to_its_threshold_during_429s_is_left() {
    for by_model in [false, true] {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            rising_flags(&mut c);
            c.settings.models = HostModels::of(&[LimitModel::Fable]);
            for k in 0..4 {
                let t = t0 + STEP * k;
                others_at(t, 80.0);
                let week = 90.0 + k as f64;
                let (all, model) = if by_model { (40.0, week) } else { (week, 40.0) };
                set("work", fable(t, 20.0, all, Some(model)));
                assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            }
            let ages = [59, 116, 173, 230, 287].into_iter();
            let left = left_at(&mut c, t0 + STEP * 3, 80.0, ages);
            assert_eq!(left, Some(230), "by model {by_model}: {}", f.log());
        });
    }
}
