//! Issue #4035: the `/usage` text of the live login is run only when the
//! week of the model in use could matter: the all-models week says how far
//! that week can have risen since it was read. The cycles run on the #4026
//! fixture, whose stand-in for `claude` counts its runs.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::decide::target_seen::tests_issue_2910_fixture::{Fleet, set_clock};
use super::super::observe::snapshot;
use super::tests_issue_4026::{TEXT, TEXTS, measured, on_the_reader, set_week};
use crate::commands::profile::auto_switch::kit::{ModelWeek, State};

const DAY: i64 = 86_400;

/// What the `/usage` text shows for Fable from now on. With `None` it fails.
fn text(fable: Option<f64>) {
    TEXT.with(|t| t.set(fable.map(|used| (10.0, used))));
}

/// One watch cycle: its text runs, and whether it moved off the login.
fn cycle(ctx: &mut Ctx) -> (usize, bool) {
    TEXTS.with(|t| t.borrow_mut().clear());
    let out = run_cycle(ctx, Mode::Watch).unwrap();
    let runs = TEXTS.with(|t| t.borrow().len());
    (runs, out == CycleOutcome::Swapped)
}

/// Runs `then` a minute after a login's reading was stored: 20% of the
/// all-models week and `kept` of Fable's. `--week-at` is 95.
fn on_a_stored_week(kept: f64, then: impl FnOnce(&Fleet, &mut Ctx, i64)) {
    on_the_reader(10.0, 20.0, |f, ctx, t0| {
        ctx.settings.week_at = 95;
        text(Some(kept));
        let snap = snapshot(ctx, &State::new(&f.e.root).unwrap()).unwrap();
        measured(ctx, &snap).unwrap();
        set_clock(t0 + 60);
        then(f, ctx, t0);
    });
}

/// The text is run with no stored week, after five points of the all-models
/// week, when that week is lower, and in a new window. In the cycles between
/// them the stored figure stands and shows its age.
#[test]
fn the_text_is_run_only_when_it_can_tell_something_new() {
    on_the_reader(10.0, 20.0, |f, ctx, t0| {
        ctx.settings.week_at = 95;
        text(Some(40.0));
        let (ends, next) = (t0 + 3 * DAY, t0 + 5 * DAY);
        let steps = [
            (20.0, ends, 1),
            (20.0, ends, 0),
            (24.0, ends, 0),
            (25.0, ends, 1),
            (25.0, ends, 0),
            (10.0, ends, 1),
            (10.0, ends, 0),
            (10.0, next, 1),
            (10.0, next, 0),
        ];
        for (i, (week, resets, runs)) in steps.into_iter().enumerate() {
            set_clock(t0 + 60 * i as i64);
            set_week(week, resets);
            assert_eq!(cycle(ctx), (runs, false), "cycle {i}: {}", f.log());
            if i == 1 {
                let kept = "w=40%(Fable),model-cached=";
                assert!(f.log().contains(kept), "{}", f.log());
            }
        }
    });
}

/// `kept`, the points the all-models week has moved, what the text shows, and
/// the cycle's text runs and move. A week of the model that stands is judged
/// with two points more for each point moved, and two for the one under way.
#[test]
fn the_text_is_run_when_the_rise_could_reach_the_threshold() {
    let rows = [
        (40.0, 1.0, None, (0, false)),
        (40.0, 4.0, None, (0, false)),
        (40.0, 5.0, Some(45.0), (1, false)),
        (88.0, 2.0, None, (0, false)),
        (88.0, 3.0, Some(92.0), (1, false)),
        // The run fails: 88 is judged as 96.
        (88.0, 3.0, None, (1, true)),
        // At the threshold, a reading could change nothing.
        (95.0, 0.0, None, (0, true)),
    ];
    for (kept, moved, shows, want) in rows {
        on_a_stored_week(kept, |f, ctx, t0| {
            set_week(20.0 + moved, t0 + 3 * DAY);
            text(shows);
            assert_eq!(cycle(ctx), want, "{kept} {moved} {shows:?}: {}", f.log());
        });
    }
}

/// Two logins at 88%, and no text run answers: each week can have reached 95%.
/// They do not change places in every cycle.
#[test]
fn two_logins_near_the_threshold_do_not_change_places() {
    on_a_stored_week(88.0, |f, ctx, t0| {
        let state = State::new(&f.e.root).unwrap();
        let mut file = state.try_load_usage().unwrap();
        let week = file.accounts["work"].week_models[0].clone();
        let spare = file.accounts.get_mut("spare").unwrap();
        spare.week_models = vec![ModelWeek {
            login: None,
            ..week
        }];
        state.save_usage(&file).unwrap();
        ctx.reread = Some(|ctx, who, _| {
            let m = measured(
                ctx,
                &snapshot(ctx, &State::new(ctx.store.root()).unwrap()).unwrap(),
            );
            let (_, others) = m.unwrap().probed.unwrap();
            let read = others.into_iter().find(|(n, _)| n == who);
            (read.unwrap().1, None)
        });
        ctx.model_read = Some(|_, _, _| Some(Probed::failed()));
        set_week(23.0, t0 + 3 * DAY);
        text(None);
        assert!(!cycle(ctx).1, "{}", f.log());
        let line = "its last one can have reached 95%, as the live login's";
        assert!(f.log().contains(line), "{}", f.log());
    });
}

/// Fable's week rises 1.6 points a cycle. The five cycles between its two
/// readings are not taken for one: 88% is not projected to `--week-at`.
#[test]
fn a_rise_since_an_earlier_reading_is_not_the_rise_of_one_cycle() {
    on_the_reader(10.0, 20.0, |f, ctx, t0| {
        ctx.settings.week_at = 95;
        for (i, runs) in [1, 0, 0, 0, 0, 1].into_iter().enumerate() {
            set_clock(t0 + 60 * i as i64);
            set_week(20.0 + i as f64, t0 + 3 * DAY);
            text(Some((80.0 + 1.6 * i as f64).round()));
            assert_eq!(cycle(ctx), (runs, false), "cycle {i}: {}", f.log());
        }
    });
}

/// A state file from before this change does not say at which all-models week
/// the model was read: the text is run once.
#[test]
fn a_stored_week_without_the_all_models_figure_is_read_once() {
    on_a_stored_week(40.0, |f, ctx, _| {
        let state = State::new(&f.e.root).unwrap();
        let path = state.dir.join("usage.json");
        let mut file: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let week = &mut file["accounts"]["work"]["week_models"][0];
        week.as_object_mut().unwrap().remove("all_models");
        std::fs::write(&path, file.to_string()).unwrap();
        assert_eq!(cycle(ctx), (1, false), "{}", f.log());
        assert_eq!(cycle(ctx), (0, false), "{}", f.log());
    });
}

/// The file is refused above 64 KiB, and then no login has a stored reading.
#[test]
fn the_model_weeks_of_eighty_logins_are_stored() {
    on_a_stored_week(40.0, |f, _, _| {
        let state = State::new(&f.e.root).unwrap();
        let mut file = state.try_load_usage().unwrap();
        let one = file.accounts["work"].clone();
        assert_eq!(one.week_models.len(), 1);
        file.accounts = (0..80)
            .map(|i| (format!("login-{i:02}"), one.clone()))
            .collect();
        state.save_usage(&file).unwrap();
        assert_eq!(state.try_load_usage().unwrap().accounts.len(), 80);
    });
}
