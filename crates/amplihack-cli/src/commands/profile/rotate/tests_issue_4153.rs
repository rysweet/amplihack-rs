//! The same model weeks count for a target and for the live login.
use super::*;
use crate::commands::profile::rotate::decide::target::Unfit;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::stub;
use LimitModel::{Fable, Opus, Sonnet};

#[test]
fn only_a_counted_week_can_keep_a_better_target_out() {
    for (weeks, take) in [
        ((80.0, 98.0), true),
        ((80.0, 100.0), true),
        ((97.0, 10.0), false),
    ] {
        let (all, model) = weeks;
        for (models, listed) in [
            (HostModels::of(&[Opus, Sonnet]), false),
            (HostModels::of(&[Fable, Opus, Sonnet]), true),
            (HostModels::default(), true),
        ] {
            let f = fleet(&["other"], &[]);
            let s = Settings {
                models,
                ..reporter_deployed()
            };
            let table = [
                ("spare", with_model(0.0, all, model)),
                ("other", rd(0.0, 85.0, None)),
            ];
            let live = rd(96.0, 50.0, None);
            run_tuned(&f, s, live, &table, &[], Mode::Watch, &|ctx| {
                if all == 97.0 {
                    ctx.measure = Some(|ctx, snap| {
                        let m = stub(ctx, snap)?;
                        assert_eq!(m.seen.logins[&name("spare")].fit, Err(Unfit::AboveCeiling));
                        Ok(m)
                    });
                }
            });
            let want = if take && !listed { "spare" } else { "other" };
            let log = f.log();
            assert!(f.live_is(want), "{models} {weeks:?} expected {want}: {log}");
            if !listed {
                let figures = format!("spare:s=0%,w={all}%,not-counted={model}%(Fable)");
                assert!(log.contains(&figures), "{log}");
            }
        }
    }
}

#[test]
fn an_omitted_week_alone_never_moves_the_live_login() {
    for model in [98.0, 100.0] {
        let f = fleet(&[], &[]);
        let s = Settings {
            models: HostModels::of(&[Opus, Sonnet]),
            upgrade_margin: 100,
            ..reporter_deployed()
        };
        let live = if model == 100.0 {
            f.model_week("work", model);
            rd(10.0, 80.0, None)
        } else {
            with_model(10.0, 80.0, model)
        };
        let table = [("spare", rd(0.0, 20.0, None))];
        let out = run_tuned(&f, s, live, &table, &[], Mode::Watch, &|_| {});
        let log = f.log();
        assert_eq!(out, CycleOutcome::Stayed, "{log}");
        assert!(f.live_is("work"), "{log}");
        let figures = format!("work:s=10%,w=80%,not-counted={model}%(Fable)");
        assert!(log.contains(&figures), "{log}");
    }
}

/// Both targets fit under the ceiling. An omitted week at the swap
/// threshold must not put the better target in the spent class.
#[test]
fn a_spent_omitted_week_does_not_lower_a_targets_rank() {
    let f = fleet(&["other"], &[]);
    let s = Settings {
        models: HostModels::of(&[Opus, Sonnet]),
        week_at: 90,
        ..reporter_deployed()
    };
    let mut spare = rd(0.0, 20.0, None);
    spare.set_model_weeks(vec![
        fable(92.0),
        UsageWindow {
            label: "Opus".into(),
            ..fable(35.0)
        },
    ]);
    let table = [("spare", spare), ("other", rd(0.0, 50.0, None))];
    run_tuned(
        &f,
        s,
        rd(96.0, 50.0, None),
        &table,
        &[],
        Mode::Watch,
        &|_| {},
    );
    assert!(f.live_is("spare"), "{}", f.log());
    assert!(
        f.log().contains("w=35%(Opus),not-counted=92%(Fable)"),
        "{}",
        f.log()
    );
}

#[test]
fn ranking_keeps_the_all_models_peak_when_the_only_model_is_omitted() {
    for model in [98.0, 10.0] {
        let f = fleet(&["other"], &[]);
        let s = Settings {
            models: HostModels::of(&[Opus, Sonnet]),
            ..reporter_deployed()
        };
        let reset = Some(clock() + DAY);
        let mut peak = rd(0.0, 80.0, None);
        peak.windows.week.as_mut().unwrap().resets_at = reset;
        let mut ledger = f.e.rs.load_ledger().unwrap().unwrap();
        ledger.high_water.raise("spare", &peak, clock());
        f.e.rs.save_ledger(&ledger).unwrap();

        let mut spare = with_model(0.0, 60.0, model);
        spare.windows.week.as_mut().unwrap().resets_at = reset;
        // Tie renewal so only the remembered peak can put spare behind other.
        let mut other = rd(0.0, 70.0, None);
        other.windows.week.as_mut().unwrap().resets_at = reset;
        let table = [("spare", spare), ("other", other)];
        run_tuned(
            &f,
            s,
            rd(96.0, 50.0, None),
            &table,
            &[],
            Mode::Watch,
            &|_| {},
        );
        assert!(f.live_is("other"), "Fable {model}%: {}", f.log());
    }
}

#[test]
fn a_failed_live_reread_does_not_keep_a_move_for_an_omitted_week() {
    let f = fleet(&[], &[]);
    let s = Settings {
        models: HostModels::of(&[Opus, Sonnet]),
        ..reporter_deployed()
    };
    // The cached session would trigger a move. Its re-read fails and only
    // the omitted week reaches the model threshold.
    let mut live = with_model(96.0, 20.0, f64::from(s.week_at));
    live.passive = true;
    live.observed_at = Some(clock() - 180);
    let table = [("spare", rd(0.0, 30.0, None))];
    let outcome = run_tuned(&f, s, live, &table, &[], Mode::Watch, &|ctx| {
        ctx.reread_live = Some(|_, _, _| (Probed::failed(), None));
    });
    assert_eq!(outcome, CycleOutcome::Stayed, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}
