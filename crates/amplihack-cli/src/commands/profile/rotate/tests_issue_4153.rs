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
