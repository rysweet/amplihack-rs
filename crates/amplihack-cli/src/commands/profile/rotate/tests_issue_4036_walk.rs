//! Issue #4036, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs`, with the helpers of `tests_issue_3962_walk.rs`
//! (the parent module): a live login whose usage read answers HTTP 429.
//!
//! - Its last figures are carried to the cycle's time at the highest rate
//!   between two neighbouring readings. The host leaves when a carried
//!   figure reaches its threshold, not for the age of the reading.
//! - With no rate the age limit stands, and the host moves only onto a login
//!   with more room than the live one was last seen to have. A week with no
//!   rate, within `--margin` of `--week-at`, holds the age limit too.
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

/// The session rises by a point a reading and the weeks are flat. Then the
/// live reads answer 429. A week at 97%, one point under `--week-at 98`,
/// shows no rate to carry it by, so the host leaves in the first cycle past
/// the age limit of 300 seconds. That holds for the all-models week and for
/// the week of a model that `--models` names, also when that week was read in
/// the first of eight cycles only, at 95%, and kept since, so that no point of
/// the series holds it. With no `--models` it holds for the week of any model.
/// At 90% the host stays.
#[test]
fn a_flat_week_within_the_margin_is_left_at_the_age_limit() {
    let rows = [
        (97.0, 40.0, true, 4, Some(344)),
        (40.0, 97.0, true, 4, Some(344)),
        (40.0, 95.0, true, 8, Some(344)),
        (40.0, 97.0, false, 4, Some(344)),
        (90.0, 40.0, true, 4, None),
    ];
    for (week, model, named, cycles, expected) in rows {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            rising_flags(&mut c);
            if named {
                c.settings.models = HostModels::of(&[LimitModel::Fable]);
            }
            for k in 0..cycles {
                let t = t0 + STEP * k;
                others_at(t, 80.0);
                let mut p = fable(t, 20.0 + k as f64, week, Some(model));
                if cycles > 4 {
                    p.windows.week_models[0].observed_at = Some(t0);
                }
                set("work", p);
                assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            }
            let ages = [59, 116, 173, 230, 287, 344, 401].into_iter();
            let left = left_at(&mut c, t0 + STEP * (cycles - 1), 80.0, ages);
            let row = format!("{week}, model {model}, named {named}, {cycles} cycles");
            assert_eq!(left, expected, "{row}: {}", f.log());
        });
    }
}

/// A login at `figures`% of its session, its week and its Fable week and,
/// with `opus`, at that much of its Opus week.
fn with_opus(t: i64, figures: [f64; 3], opus: Option<f64>) -> Probed {
    let [session, week, model] = figures;
    let mut p = fable(t, session, week, Some(model));
    let mut weeks = p.windows.week_models.clone();
    if let Some(used) = opus {
        let mut w = weeks[0].clone();
        w.label = "Opus".into();
        w.used_percentage = used;
        weeks.push(w);
    }
    p.set_model_weeks(weeks);
    p
}

/// Stores a reading of `work` in `usage.json`, as `source` does at `at`: its
/// session, its all-models week and its Fable week at `figures`%, in the
/// windows open at `t0`.
fn stored(f: &Fleet, t0: i64, at: i64, figures: [u8; 3], source: &str) {
    let [session, week, model] = figures;
    let window = |used| serde_json::json!({"used_percentage": used, "resets_at": t0 + DAY});
    let mut fable = window(model);
    fable["label"] = "Fable".into();
    fable["observed_at"] = at.into();
    let work = serde_json::json!({
        "five_hour": {"used_percentage": session, "resets_at": t0 + 3600},
        "seven_day": window(week), "week_models": [fable],
        "observed_at": at, "source": source,
    });
    let file = serde_json::json!({"version": 1, "accounts": {"work": work}});
    let path = f.e.root.join(".auto-switch.d/usage.json");
    crate::commands::profile::rotate::tests_swap::private(&path, &file.to_string());
}

/// Issue #4103: the session rises by a point a reading to 27% and the weeks
/// are flat at 40%. Then the live reads answer 429, and 112 seconds after the
/// last good reading another command stores a newer one. A week at 97%, for
/// all models or for a model that `--models` names, is left in the first
/// cycle past the age limit of 300 seconds from that newer reading. A session
/// at 94%, which is near `--session-at 95`, is left in the first cycle after
/// it, also when the status line stored it.
#[test]
fn a_newer_reading_that_another_command_stores_during_429s_counts() {
    let rows = [
        ([27, 97, 40], "direct", 458),
        ([27, 40, 97], "direct", 458),
        ([94, 40, 40], "statusline", 116),
    ];
    for (figures, source, expected) in rows {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            rising_flags(&mut c);
            c.settings.models = HostModels::of(&[LimitModel::Fable]);
            for k in 0..8 {
                let t = t0 + STEP * k;
                others_at(t, 60.0);
                set("work", fable(t, 20.0 + k as f64, 40.0, Some(40.0)));
                assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            }
            let last = t0 + STEP * 7;
            stored(&f, t0, last + 2 * STEP, figures, source);
            let ages = (59..4000).step_by(57);
            let left = left_at(&mut c, last, 60.0, ages);
            assert_eq!(left, Some(expected), "{figures:?}: {}", f.log());
        });
    }
}

/// The live login was last seen at 39% of its session, 36% of its week and
/// 60% of a model's week, which `--models` names or, naming none, leaves to
/// count. A login at 20%, 30% and 40% has more room in each, so it is taken
/// when the move is due for age alone. A rotator that restarted since has the
/// model's week from the stored reading. A fuller week of a model that
/// `--models` does not name, 70% on the live login and 65% on the others,
/// counts on both sides, so such a login is taken too.
#[test]
fn a_login_with_more_room_in_every_figure_is_taken_for_age() {
    let opus = Some((70.0, 65.0));
    let rows = [
        (false, true, None),
        (true, true, None),
        (false, false, None),
        (false, true, opus),
    ];
    for (restarted, named, opus) in rows {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let start = || {
                let mut c = watch(&f);
                rising_flags(&mut c);
                if named {
                    c.settings.models = HostModels::of(&[LimitModel::Fable]);
                }
                c
            };
            let others = |t| {
                for who in &LOGINS[1..] {
                    set(who, with_opus(t, [20.0, 30.0, 40.0], opus.map(|o| o.1)));
                }
            };
            let mut c = start();
            others(t0);
            set("work", with_opus(t0, [39.0, 36.0, 60.0], opus.map(|o| o.0)));
            assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
            if restarted {
                stored(&f, t0, t0, [39, 36, 60], "direct");
                c = start();
            }
            refuse("work");
            others(t0 + 301);
            let outcome = cycle(&mut c, t0 + 301, Mode::Watch);
            let log = f.log();
            assert_eq!(
                outcome,
                CycleOutcome::Swapped,
                "restarted {restarted}, named {named}, {opus:?}: {log}"
            );
        });
    }
}
