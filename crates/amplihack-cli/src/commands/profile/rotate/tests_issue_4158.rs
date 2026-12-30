//! Renewal preference through the session guard and the watch's stand-in reader.
use super::*;
use crate::commands::profile::rotate::decide::{Measured, decide, session_room, target_msg};

fn plan(t: i64, session: f64, week: f64, end: Option<i64>) -> Probed {
    let mut p = rd(t, session, week);
    p.windows.week.as_mut().unwrap().resets_at = end;
    p
}

#[test]
fn only_future_all_models_ends_rank_qualifying_targets_by_hour() {
    let t = 500_000 * 3600;
    let soon = t + 10 * 3600;
    let later = Some(t + 5 * DAY);
    let live = rd(t, 100.0, 20.0);
    let mut settings = reporter();
    settings.week_at = 98; // Even the 95% ceiling is below the threshold.
    for (session, week, end, other_end, expected) in [
        (10., 60., Some(soon), later, "soon"),
        (83., 60., Some(soon), later, "fresh"), // 85 minus margin 3
        (10., 96., Some(soon), later, "fresh"), // ceiling 95
        (10., 60., Some(soon - 30), Some(soon), "fresh"),
        (10., 60., Some(soon - 1), Some(soon), "fresh"),
        (10., 60., Some(soon + 1799), Some(soon + 1800), "soon"),
        (10., 60., Some(t + 1), later, "soon"),
        (10., 95., Some(soon), later, "soon"),
        (10., 60., Some(soon), None, "soon"),
        (10., 60., Some(soon), Some(t - 1), "soon"),
        (10., 60., Some(soon), Some(t), "soon"),
        (10., 60., None, Some(t), "fresh"),
    ] {
        let a = plan(t, session, week, end);
        let b = plan(t, 10., 10., other_end);
        let targets = [
            Measured::new(name("soon"), &a),
            Measured::new(name("fresh"), &b),
        ];
        let result = session_room::decide(&settings, &live, false, &targets, None, t);
        assert_eq!(
            result,
            Decision::Swap {
                to: name(expected),
                reason: Reason::Threshold
            },
            "{session}/{week} ends {end:?} vs {other_end:?}"
        );
    }
}

#[test]
fn renewal_does_not_reorder_targets_without_ranking_room() {
    let t = 500_000 * 3600;
    let a = plan(t, 92., 60., Some(t + 3600));
    let b = plan(t, 86., 10., Some(t + DAY));
    let targets = [
        Measured::new(name("soon"), &a),
        Measured::new(name("fresh"), &b),
    ];
    assert_eq!(
        decide(&reporter(), &Reading::EXHAUSTED, &targets, None, t),
        Decision::Swap {
            to: name("fresh"),
            reason: Reason::Threshold
        }
    );
}

#[test]
fn a_short_walk_reads_the_earlier_week_first() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        set("work", rd(t, 10., 20.));
        for (who, week, end) in [("alder", 10., t + 5 * DAY), ("spare", 60., t + 10 * 3600)] {
            let p = plan(t, 10., week, Some(end));
            keep(&mut c, who, p.clone(), t - 60);
            set(who, p);
        }
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        assert!(reads("spare") > 0 && reads("alder") == 0, "{}", f.log());
    });
}

#[test]
fn an_upgrade_reads_the_earlier_week_first_even_after_a_session_reset() {
    for reset in [false, true] {
        let f = fleet(&["alder"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            set("work", rd(t, 80., 20.)); // Both targets clear the upgrade margin.
            for (who, week, end) in [("alder", 10., t + 5 * DAY), ("spare", 40., t + 10 * 3600)] {
                let fresh = plan(t, 10., week, Some(end));
                let mut kept = fresh.clone();
                if reset {
                    kept.windows.session.as_mut().unwrap().resets_at = Some(t - 60);
                }
                keep(&mut c, who, kept, t - 900);
                set(who, fresh);
            }
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
            assert!(f.live_is("spare"), "reset={reset}: {}", f.log());
            assert!(reads("spare") > 0 && reads("alder") == 0, "{}", f.log());
            assert_eq!(swaps().last(), Some(&Reason::Upgrade));
        });
    }
}

#[test]
fn a_due_move_logs_the_earlier_end_and_the_hold_keeps_the_target() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let end = t + 10 * 3600;
        set("work", rd(t, 97., 20.));
        set("alder", plan(t, 10., 10., Some(t + 5 * DAY)));
        set("spare", plan(t, 10., 60., Some(end)));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("spare"), "{}", f.log());
        let log = f.log();
        assert!(
            lines_with(&log, "swap work->spare")
                .iter()
                .any(|line| line.contains(&target_msg::utc_minute(end))),
            "{log}"
        );
        for at in [t + 60, t + 120] {
            assert_eq!(
                cycle(&mut c, at, Mode::Watch),
                CycleOutcome::Stayed,
                "{}",
                f.log()
            );
            assert!(f.live_is("spare"));
        }
    });
}

#[test]
fn due_walk_prefers_a_session_that_lasts_then_the_earlier_renewal() {
    // The previous cycle took two intervals between starts. Six points per
    // interval puts the earlier renewal exactly at the session threshold.
    for (rise, later, expected) in [
        (None, 0., "alder"),
        (Some(5.), 0., "alder"),
        (Some(6.), 84., "alder"),
        (Some(6.), 0., "spare"),
    ] {
        let f = fleet(&["alder"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            c.settings.session_at = 95;
            c.live_series.begin_cycle(t - 120);
            if let Some(rise) = rise {
                for i in [3, 2] {
                    c.live_series.note_weeks(
                        &name("work"),
                        t - i * 60,
                        97. - i as f64 * rise,
                        Some(t + 3600),
                        Default::default(),
                        t,
                    );
                }
            }
            set("work", rd(t, 97., 20.));
            for (who, session, week, days) in [("alder", 83., 30., 1), ("spare", later, 20., 3)] {
                let p = plan(t, session, week, Some(t + days * DAY));
                keep(&mut c, who, p.clone(), t - 60);
                set(who, p);
            }
            // A due walk reads both, so the final choice alone cannot show
            // which login the walk put first on the kept readings.
            c.live_series.begin_cycle(t);
            let snap = snapshot(&c, &State::new(c.store.root()).unwrap()).unwrap();
            let candidates = vec![name("alder"), name("spare")];
            let order = super::super::order::order(&c, &snap, candidates, t, &Default::default());
            assert_eq!(order[0], name(expected), "{rise:?}, {later}");
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
            assert!(f.live_is(expected), "{rise:?}, {later}: {}", f.log());
            if expected == "spare" {
                use crate::commands::profile::rotate::log::wake_msg::Won;
                let log = f.log();
                assert!(
                    lines_with(&log, "wake: swap due")
                        .iter()
                        .any(|line| line.ends_with(Won::SessionLasts.words())),
                    "{log}"
                );
            }
            assert_eq!(
                f.e.rs.load_ledger().unwrap().unwrap().live,
                Some(expected.into())
            );
            assert_eq!((reads("alder"), reads("spare")), (1, 1));
            DECIDED.with(|d| {
                assert!(matches!(
                    d.borrow().last(),
                    Some(Decision::Swap { to, .. }) if to == &name(expected)
                ))
            });
        });
    }
}

#[test]
fn the_live_read_that_first_establishes_a_rate_changes_the_due_choice() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.session_at = 95;
        c.live_series.note_weeks(
            &name("work"),
            t - 60,
            85.,
            Some(t + 3600),
            Default::default(),
            t,
        );
        set("work", rd(t, 97., 20.));
        set("alder", plan(t, 83., 30., Some(t + DAY)));
        set("spare", plan(t, 0., 20., Some(t + 3 * DAY)));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("spare"), "{}", f.log());
        assert_eq!((reads("alder"), reads("spare")), (1, 1));
    });
}

#[test]
fn an_upgrade_keeps_renewal_order_when_the_earlier_session_would_run_out() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.session_at = 95;
        c.settings.week_at = 98;
        // Forty points ahead puts work at 90% and alder at 96%, above
        // the threshold but below exhaustion. Both clear the upgrade margin.
        c.live_series.begin_cycle(t - 120);
        for (at, session) in [(t - 120, 10.), (t - 60, 30.)] {
            c.live_series.note_weeks(
                &name("work"),
                at,
                session,
                Some(t + 3600),
                Default::default(),
                t,
            );
        }
        set("work", rd(t, 50., 93.));
        for (who, session, days) in [("alder", 56., 1), ("spare", 0., 3)] {
            let p = plan(t, session, 20., Some(t + days * DAY));
            keep(&mut c, who, p.clone(), t - 60);
            set(who, p);
        }
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert_eq!(swaps().last(), Some(&Reason::Upgrade));
        assert!(f.live_is("alder"), "{}", f.log());
    });
}
