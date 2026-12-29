//! Issue #4155: model weeks on an HTTP 429 after a move, with no
//! capacity, and on the two sides of a move involving credits.

use super::*;
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::profile::rotate::decide::{Decision, Reading};
use crate::commands::profile::rotate::observe::decide_with;
use crate::commands::profile::rotate::settings::CreditFallback;

/// The confirming read of the new login seeds one point, but no held
/// reading. The first cycle on it can already measure a spent model week.
#[test]
fn a_model_week_can_cross_on_the_first_429_after_a_move() {
    for org in ["org-b", "org-a"] {
        let orgs = &[("work", "org-a"), ("spare", org)];
        on_readers_in(orgs, (60.0, 60.0), Some((10.0, 20.0)), |f, ctx, t0| {
            // Record the direct usage observation, without a live step.
            TEXT.set(Some((60.0, 90.0)));
            let snap = snapshot(ctx, &State::new(&f.e.root).unwrap()).unwrap();
            let (seed, _) = measured(ctx, &snap).unwrap().probed.unwrap();
            let work = name("work");
            let probes = (Probed::failed(), vec![(work.clone(), seed)]);
            ctx.live_series.after_move(&work, Some(&probes), t0, t0);
            ctx.reread = Some(|_, _, _| (with_model(10.0, 20.0, 10.0), None));
            ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 20.0, 10.0)));
            set_clock(t0 + 30);
            REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
            TEXT.set(Some((60.0, 98.0)));
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            let log = f.log();
            assert_eq!(out, CycleOutcome::Swapped, "{org}: {log}");
            assert!(log.contains("reason=threshold"), "{log}");
            assert!(
                log.contains("last s=60%,w=60%,cached=30s fallback w=98%(Fable)"),
                "{log}"
            );
            assert_eq!(
                log.contains("affinity: crossing work->spare"),
                org == "org-b",
                "{log}"
            );
        });
    }
}

#[test]
fn a_429_model_threshold_alert_shows_the_cached_figures_and_model() {
    on_two_readers((60.0, 60.0), Some((10.0, 97.0)), |f, ctx, t0| {
        TEXT.set(Some((60.0, 90.0)));
        run_cycle(ctx, Mode::Watch).unwrap();
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        set_clock(t0 + 60);
        TEXT.set(Some((60.0, 98.0)));
        ctx.reread = Some(|_, _, _| (with_model(10.0, 97.0, 10.0), None));
        ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 97.0, 10.0)));
        run_cycle(ctx, Mode::Watch).unwrap();
        let log = f.log();
        let alert = log.lines().rfind(|l| l.contains("ALERT:")).expect(&log);
        assert!(
            alert.contains("HTTP 429, last s=60% w=60% cached=60s"),
            "{log}"
        );
        assert!(alert.contains("fallback w=98%(Fable)"), "{log}");
    });
}

/// The paid fallback leaves on its third failure even with a model at 98%.
#[test]
fn a_429_model_threshold_does_not_hasten_leaving_the_credit_fallback() {
    on_two_readers((60.0, 60.0), Some((10.0, 20.0)), |f, ctx, t0| {
        ctx.settings.credit_fallback = CreditFallback::of("work");
        ctx.reread = Some(|_, _, _| (with_model(10.0, 20.0, 10.0), None));
        ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 20.0, 10.0)));
        TEXT.set(Some((60.0, 90.0)));
        run_cycle(ctx, Mode::Watch).unwrap();
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        TEXT.set(Some((60.0, 98.0)));
        for age in [60, 120, 180] {
            set_clock(t0 + age);
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            assert_eq!(out == CycleOutcome::Swapped, age == 180, "{}", f.log());
        }
        assert!(f.log().contains("reason=failed-probe"), "{}", f.log());
    });
}

/// Feed the same refused reading into the decision with either the
/// source or the target marked for overflow. The credit reader itself
/// need not contact the endpoint to exercise this decision.
fn refused_with_overflow(credit: &str) -> Measurement {
    let mut result = None;
    let orgs = &[("work", "org-a"), ("spare", "org-b")];
    on_readers_in(orgs, (96.0, 60.0), Some((10.0, 20.0)), |f, ctx, t0| {
        ctx.settings.overflow_wait = 0;
        if credit == "spare" {
            ctx.settings.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
        }
        TEXT.set(Some((96.0, 90.0)));
        assert_ne!(run_cycle(ctx, Mode::Watch).unwrap(), CycleOutcome::Swapped);
        set_clock(t0 + 60);
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        TEXT.set(Some((96.0, 98.0)));
        let mut snap = snapshot(ctx, &State::new(&f.e.root).unwrap()).unwrap();
        let m = measured(ctx, &snap).unwrap();
        let (p, others) = m.probed.unwrap();
        assert_eq!(p.reading, Reading::Failed);
        assert!(p.windows.model_week_reached(98));
        snap.overflow.push(OverflowEntry::new(name(credit), 1));
        result = Some(decide_with(ctx, &snap, p, others, m.measured_at, &m.seen.extra).unwrap());
    });
    result.unwrap()
}

#[test]
fn a_429_model_threshold_does_not_trigger_a_live_overflow_move() {
    let m = refused_with_overflow("work");
    assert!(!m.seen.move_due);
}

/// On the aggregate alone only the session is high. The explicitly
/// selected model permits a plan crossing, but cannot authorise one
/// onto credits when the overflow rule ignores that model.
#[test]
fn a_429_model_threshold_cannot_cross_onto_ignored_overflow() {
    let m = refused_with_overflow("spare");
    assert!(m.seen.may_cross);
    assert!(
        !matches!(m.decision, Decision::Swap { .. }),
        "{:?}",
        m.decision
    );
}

/// The direct answer finished a second after the watch dated its point.
/// On refusal the stored aggregates are 32 seconds old. A rise in the
/// model week is dated separately, while a repeat keeps its old time.
fn delayed_read_then_refusal(previous: Option<f64>, current: f64, room: bool) -> String {
    let spare_week = if room { 20.0 } else { 97.0 };
    on_two_readers((60.0, 60.0), Some((10.0, spare_week)), |f, ctx, t0| {
        TEXT.set(previous.map(|week| (60.0, week)));
        run_cycle(ctx, Mode::Watch).unwrap();
        let state = State::new(&f.e.root).unwrap();
        let mut file = state.try_load_usage().unwrap();
        let work = file.accounts.get_mut("work").unwrap();
        work.observed_at = t0 + 1;
        for model in &mut work.week_models {
            model.observed_at = work.observed_at;
        }
        state.save_usage(&file).unwrap();

        set_clock(t0 + 33);
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        TEXT.set(Some((60.0, current)));
        if room {
            ctx.reread = Some(|_, _, _| (with_model(10.0, 20.0, 10.0), None));
            ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 20.0, 10.0)));
        }
        let out = run_cycle(ctx, Mode::Watch).unwrap();
        assert_eq!(out == CycleOutcome::Swapped, room, "{}", f.log());
    })
    .log()
}

#[test]
fn a_delayed_read_keeps_the_current_model_out_of_the_last_cycle_and_swap_figures() {
    for previous in [Some(90.0), None] {
        let log = delayed_read_then_refusal(previous, 98.0, true);
        for (kind, sep) in [("cycle live=", ","), ("swap work->spare", " ")] {
            let line = log.lines().rfind(|l| l.contains(kind)).expect(&log);
            let figures = format!("last s=60%{sep}w=60%{sep}cached=32s fallback w=98%(Fable)");
            assert!(line.contains(&figures), "{line}");
        }
    }
}

#[test]
fn a_delayed_read_keeps_the_current_model_out_of_the_last_alert_figures() {
    for previous in [Some(90.0), None] {
        let log = delayed_read_then_refusal(previous, 98.0, false);
        let alert = log.lines().rfind(|l| l.contains("ALERT:")).expect(&log);
        assert!(
            alert.contains("last s=60% w=60% cached=32s fallback w=98%(Fable)"),
            "{log}"
        );
    }
}

#[test]
fn a_delayed_read_keeps_a_model_week_observed_with_the_aggregates() {
    let log = delayed_read_then_refusal(Some(90.0), 90.0, false);
    let line = log
        .lines()
        .rfind(|l| l.contains("cycle live="))
        .expect(&log);
    assert!(line.contains("last s=60%,w=90%(Fable),cached=32s"), "{log}");
}

/// With only Opus counted, even a spent Fable week must leave the
/// repeated aggregates under the 429, so the last rise still projects.
#[test]
fn an_uncounted_full_model_keeps_the_429_and_the_session_projection() {
    fn spare() -> Probed {
        let mut p = rd(10.0, 20.0, None);
        p.set_model_weeks(vec![UsageWindow {
            label: "Opus".into(),
            ..fable(10.0)
        }]);
        p
    }

    for fable_week in [90.0, 100.0] {
        on_two_readers((70.0, 60.0), Some((10.0, 20.0)), |f, ctx, t0| {
            ctx.settings.models = HostModels::of(&[LimitModel::Opus]);
            ctx.reread = Some(|_, _, _| (spare(), None));
            ctx.model_read = Some(|_, _, _| Some(spare()));
            for (at, session) in [(0, 70.0), (60, 74.0), (120, 78.0)] {
                set_clock(t0 + at);
                LIVE_SESSION.with(|s| *s.lock().unwrap() = session);
                TEXT.set(Some((session, 90.0)));
                assert_ne!(run_cycle(ctx, Mode::Watch).unwrap(), CycleOutcome::Swapped);
            }
            REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
            TEXT.set(Some((78.0, fable_week)));
            // Four points per minute bring 78% to the 95% line in 255s.
            for age in [60, 120, 180, 240] {
                set_clock(t0 + 120 + age);
                let out = run_cycle(ctx, Mode::Watch).unwrap();
                let log = f.log();
                let line = log
                    .lines()
                    .rfind(|l| l.contains("cycle live="))
                    .expect(&log);
                let last = format!("unknown, HTTP 429, last s=78%,w=60%,cached={age}s");
                assert!(line.contains(&last), "Fable {fable_week}%: {log}");
                if out == CycleOutcome::Swapped {
                    break;
                }
            }
            assert!(f.live_is("spare"), "{}", f.log());
            assert!(f.log().contains("reason=projected"), "{}", f.log());
        });
    }
}

/// Only the live login separates the fallback week from its last reading.
/// A failed candidate still shows its most recent stored model week.
#[test]
fn a_failed_candidate_shows_a_model_week_newer_than_its_aggregates() {
    use crate::commands::profile::rotate::{decide::target_seen::Extra, log::cycle_shown};

    on_the_reader(60.0, 60.0, |f, ctx, t0| {
        let state = hold(f, "spare", t0);
        let mut file = state.try_load_usage().unwrap();
        let spare = file.accounts.get_mut("spare").unwrap();
        spare.week_models[0].observed_at = t0 - 30;
        state.save_usage(&file).unwrap();

        let snap = snapshot(ctx, &state).unwrap();
        let mut extra = Extra::default();
        extra.labels.insert(name("spare"), ProbeLabel::Http429);
        let m = decide_with(
            ctx,
            &snap,
            rd(60.0, 60.0, None),
            vec![(name("spare"), Probed::failed())],
            t0,
            &extra,
        )
        .unwrap();
        let (_, candidates) = cycle_shown(ctx, &snap, &m, t0);
        let (who, shown) = &candidates[0];
        assert_eq!(who, &name("spare"));
        assert_eq!(shown.label, Some(ProbeLabel::Http429.as_str()));
        assert_eq!(shown.week, Some(97.0));
        assert_eq!(shown.week_model.as_deref(), Some("Fable"));
    });
}
