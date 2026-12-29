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
