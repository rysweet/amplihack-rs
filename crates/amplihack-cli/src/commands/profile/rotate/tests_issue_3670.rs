//! Rotation scenarios with scripted usage, confirmation and credit calls.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target::NoMove;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter, set_clock,
};
use super::super::decide::{Decision, ModelAccount, Probed, Reading, Reason};
use super::super::measure::ProbeLabel;
use super::super::overflow::Tag;
use super::super::settings::Settings;
use super::super::tests::tests_fixture_identity;
use super::super::tests_revalidate_cause::{ctx_with, probes_for};
use super::super::tests_swap::private;
use super::{Measurement, Snap, decide_measured, decide_with};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::test_support::{EnvGuard, env_lock};
use serde_json::json;
use std::cell::RefCell;
use std::time::Duration;

#[derive(Default)]
pub(super) struct Scenario {
    pub(super) readings: Option<(Probed, Vec<(&'static str, Probed)>)>,
    pub(super) confirmation: Option<Probed>,
    pub(super) decisions: Vec<(Probed, Decision, Option<i64>)>,
    pub(super) rereads: Vec<String>,
    pub(super) calls: Vec<String>,
    /// The overflow tag of each decision, and whether it marked the live
    /// login as one that cannot still run (`Seen::live_spent`) and whether a
    /// move off it is due (`Seen::move_due`).
    pub(super) tags: Vec<(Option<Tag>, bool, bool)>,
    /// Why each decision made no move (`Seen::why`).
    pub(super) whys: Vec<Option<NoMove>>,
    /// The plan logins each decision held back by the session line
    /// (`Seen::session_line`).
    pub(super) session_lines: Vec<Vec<ProfileName>>,
}

thread_local! {
    pub(super) static SCENARIO: RefCell<Scenario> = RefCell::default();
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (live, table) = SCENARIO.with(|s| s.borrow().readings.clone().unwrap());
    let measured = decide_measured(ctx, snap, live, probes_for(snap, &table), clock())?;
    SCENARIO.with(|s| {
        let probe = measured.probed.as_ref().unwrap().0.clone();
        s.borrow_mut()
            .decisions
            .push((probe, measured.decision.clone(), measured.next_plan_reset));
        s.borrow_mut().tags.push((
            measured.tag,
            measured.seen.live_spent,
            measured.seen.move_due,
        ));
        s.borrow_mut().whys.push(measured.seen.why.clone());
        let held = measured.seen.session_line.clone();
        s.borrow_mut().session_lines.push(held);
    });
    Ok(measured)
}

fn confirm(_: &Ctx, target: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    SCENARIO.with(|s| {
        let mut scene = s.borrow_mut();
        scene.rereads.push(target.to_string());
        (
            scene.confirmation.clone().expect("confirming reading"),
            None,
        )
    })
}

fn call(_: &Ctx, target: &ProfileName, live: bool, _: Duration) -> CallAnswer {
    assert!(!live);
    SCENARIO.with(|s| s.borrow_mut().calls.push(target.to_string()));
    CallAnswer::Accepted
}

pub(super) fn exercise(names: &[&str], scenario: impl FnOnce(&Fleet, &mut Ctx, i64)) {
    let mut f = fleet(names, &[]);
    f.inodes.insert("spare".into(), f.e.t);
    let _lock = env_lock().lock().unwrap_or_else(|err| err.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
    ]);
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    for var in ["CLAUDE_CONFIG_DIR", "AMPLIHACK_HOME", "CODEX_HOME"] {
        g.clear(var);
    }
    let mut ctx = ctx_with(&f.e, measure);
    ctx.settings = Settings {
        session_at: 95,
        week_at: 98,
        target_week_max: 99,
        overflow_wait: 0,
        overflow_unknown_reset: true,
        hold: 0,
        margin: 0,
        ..reporter()
    };
    ctx.now = clock;
    ctx.reread = Some(confirm);
    ctx.call_check = Some(call);
    SCENARIO.with(|s| *s.borrow_mut() = Scenario::default());
    scenario(&f, &mut ctx, clock());
}

fn window(label: &str, used_percentage: f64, reset: i64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage,
        resets_at: Some(reset),
        resets_text: None,
        observed_at: None,
    }
}

pub(super) fn reading(start: i64, session: f64, week: f64, models: &[(f64, i64)]) -> Probed {
    let mut report = UsageReport::empty(if session >= 100.0 {
        UsageState::SessionExhausted
    } else if week >= 100.0 {
        UsageState::WeeklyExhausted
    } else {
        UsageState::Ok
    });
    report.session = Some(window("session", session, start + 3_600));
    report.week_all = Some(window("all models", week, start + 86_400));
    report.week_models = models
        .iter()
        .enumerate()
        .map(|(i, &(used, reset))| window(["Fable", "Sonnet"][i], used, reset))
        .collect();
    Probed::from_report(&report)
}

pub(super) fn cycle(
    ctx: &mut Ctx,
    at: i64,
    live: Probed,
    table: &[(&'static str, Probed)],
) -> CycleOutcome {
    set_clock(at);
    SCENARIO.with(|s| s.borrow_mut().readings = Some((live, table.to_vec())));
    run_cycle(ctx, Mode::Watch).unwrap()
}

#[test]
fn ordinary_cycles_keep_the_model_time_and_the_higher_figure_of_a_window() {
    exercise(&[], |f, ctx, start| {
        let reset = start + 60;
        let table = [("spare", reading(start, 100.0, 100.0, &[]))];
        for (offset, session, models, expected) in [
            (0, 80.0, vec![(97.0, reset)], Some((97.0, start))),
            (1, 81.0, vec![], Some((97.0, start))),
            (2, 82.0, vec![(97.0, reset)], Some((97.0, start + 2))),
            (3, 83.0, vec![], Some((97.0, start + 2))),
            (4, 40.0, vec![(90.0, reset)], Some((97.0, start + 2))),
            // Issue #3431: a week never falls within its window.
            (5, 84.0, vec![(90.0, reset)], Some((97.0, start + 2))),
            (6, 40.0, vec![(98.0, reset)], Some((98.0, start + 6))),
            (7, 85.0, vec![(99.0, reset)], Some((99.0, start + 6))),
            (8, 86.0, vec![], Some((99.0, start + 6))),
            (9, 87.0, vec![(100.0, reset)], Some((100.0, start + 9))),
            (60, 88.0, vec![], None),
        ] {
            let mut probe = reading(start, session, 80.0, &models);
            if offset == 7 {
                probe.windows.week_models[0].resets_at = None;
            }
            cycle(ctx, start + offset, probe, &table);
            SCENARIO.with(|s| {
                let scene = s.borrow();
                let (probe, _, _) = scene.decisions.last().unwrap();
                assert_eq!(probe.windows.session.unwrap().used, session);
                assert_eq!(probe.windows.week.unwrap().used, 80.0);
                if offset == 8 {
                    assert_eq!(probe.windows.week_models[0].resets_at, Some(reset));
                    assert!(probe.windows.model_week_reached(ctx.settings.week_at));
                }
                assert_eq!(
                    probe
                        .windows
                        .week_models
                        .first()
                        .map(|w| (w.used_percentage, w.observed_at.unwrap())),
                    expected
                );
                if offset == 60 {
                    assert_eq!(
                        probe.reading,
                        Reading::Measured {
                            session,
                            week: 80.0
                        }
                    );
                }
            });
            assert!(f.live_is("work"));
        }
    });
}

#[test]
fn failed_live_probe_cannot_move_to_a_full_model_until_its_reset() {
    exercise(&[], |f, ctx, start| {
        let reset = start + 60;
        let aggregate = reading(start, 81.0, 80.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        for offset in 0..6 {
            let spare = if offset % 2 == 0 {
                reading(start, 81.0, 80.0, &[(100.0, reset)])
            } else {
                aggregate.clone()
            };
            let result = cycle(ctx, start + offset, Probed::failed(), &[("spare", spare)]);
            assert_ne!(result, CycleOutcome::Swapped);
            assert!(f.live_is("work"));
        }
        assert_eq!(
            cycle(ctx, reset, Probed::failed(), &[("spare", aggregate)]),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
        SCENARIO.with(|s| assert_eq!(s.borrow().rereads, ["spare"]));
    });
}

#[test]
fn aggregate_confirmation_rejects_a_selected_target_at_the_model_threshold() {
    exercise(&[], |f, ctx, start| {
        let aggregate = reading(start, 81.0, 80.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate));
        let selected = reading(start, 81.0, 80.0, &[(98.0, start + 60)]);
        let result = cycle(
            ctx,
            start,
            reading(start, 100.0, 80.0, &[]),
            &[("spare", selected)],
        );
        assert_ne!(result, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        SCENARIO.with(|s| {
            let scene = s.borrow();
            assert!(
                matches!(&scene.decisions[0].1, Decision::Swap { to, .. } if to.as_str() == "spare")
            );
            assert_eq!(scene.rereads, ["spare"]);
        });
    });
}

#[test]
fn a_resetless_increase_keeps_the_dated_week_through_an_aggregate_read() {
    exercise(&[], |f, ctx, start| {
        let reset = start + 60;
        let live = reading(start, 100.0, 80.0, &[]);
        let aggregate = reading(start, 40.0, 80.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        cycle(
            ctx,
            start,
            reading(start, 10.0, 80.0, &[]),
            &[("spare", reading(start, 40.0, 80.0, &[(94.0, reset)]))],
        );

        let mut resetless = reading(start, 20.0, 80.0, &[(100.0, reset)]);
        resetless.windows.week_models[0].resets_at = None;
        for (offset, spare) in [(1, resetless), (2, aggregate.clone())] {
            assert_ne!(
                cycle(ctx, start + offset, live.clone(), &[("spare", spare)]),
                CycleOutcome::Swapped
            );
            assert!(f.live_is("work"));
        }
        assert_eq!(
            cycle(ctx, reset, live, &[("spare", aggregate)]),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
    });
}

#[test]
fn a_redecision_reuses_the_cycles_stored_usage_for_each_login() {
    exercise(&["other"], |f, ctx, start| {
        use crate::commands::profile::auto_switch::kit::State;

        f.model_week("other", 94.0);
        f.model_week("spare", 94.0);
        let snap = super::snapshot(ctx, &State::new(&f.e.root).unwrap()).unwrap();
        let live = reading(start, 10.0, 80.0, &[]);
        let probes = probes_for(
            &snap,
            &[
                ("other", reading(start, 20.0, 80.0, &[])),
                ("spare", reading(start, 30.0, 80.0, &[])),
            ],
        );
        let first = decide_measured(ctx, &snap, live.clone(), probes.clone(), start).unwrap();
        f.model_week("other", 100.0);
        f.model_week("spare", 100.0);
        let reevaluated = decide_with(
            ctx,
            &snap,
            live.clone(),
            probes.clone(),
            start,
            &first.seen.extra,
        )
        .unwrap();
        let next_cycle = decide_measured(ctx, &snap, live, probes, start).unwrap();
        let check = |measurement: Measurement, percentage| {
            let (_, probes) = measurement.probed.unwrap();
            assert_eq!(probes.len(), 2);
            for (_, probe) in probes {
                assert_eq!(probe.windows.week_models[0].used_percentage, percentage);
            }
        };
        check(first, 94.0);
        check(reevaluated, 94.0);
        check(next_cycle, 100.0);
    });
}

#[test]
fn confirmation_drops_model_usage_from_another_account() {
    exercise(&[], |f, ctx, start| {
        let account = tests_fixture_identity::read(&f.e.home.join(".claude")).unwrap();
        let mut confirming = reading(start, 5.0, 80.0, &[(100.0, start + 60)]);
        confirming.windows.model_account = Some(ModelAccount::Verified(account.usage_key()));
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(confirming));
        assert_eq!(
            cycle(
                ctx,
                start,
                reading(start, 100.0, 80.0, &[]),
                &[("spare", reading(start, 5.0, 80.0, &[]))],
            ),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
        SCENARIO.with(|s| assert_eq!(s.borrow().rereads, ["spare"]));
    });
}

#[test]
fn a_model_only_week_records_the_session_peak_and_keeps_it_until_reset() {
    exercise(&[], |f, ctx, start| {
        let reset = start + 3_600;
        let model_only = |session, at| {
            let mut report = UsageReport::empty(if session >= 100.0 {
                UsageState::SessionExhausted
            } else {
                UsageState::Ok
            });
            report.session = Some(window("session", session, at + 3_600));
            report.week_models = vec![window("Fable", 60.0, reset + 86_400)];
            Probed::from_report(&report)
        };
        cycle(
            ctx,
            start,
            reading(start, 5.0, 5.0, &[]),
            &[("spare", model_only(75.0, start))],
        );
        let session_peak = |ctx: &Ctx, at| {
            let ledger = ctx.rs.load_ledger().unwrap().unwrap();
            let peaks = ledger.high_water.applicable("spare", Some(reset), None, at);
            assert!(peaks.week.is_none());
            peaks.session.unwrap().used
        };
        assert_eq!(session_peak(ctx, start), 75.0);
        let live = reading(start, 100.0, 80.0, &[]);
        assert_ne!(
            cycle(
                ctx,
                start + 1,
                live.clone(),
                &[("spare", model_only(100.0, start))]
            ),
            CycleOutcome::Swapped
        );
        assert_eq!(session_peak(ctx, start + 1), 100.0);

        assert_ne!(
            cycle(ctx, start + 2, live, &[("spare", model_only(5.0, start))]),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("work"));
        SCENARIO.with(|s| assert!(s.borrow().rereads.is_empty()));

        let spare = model_only(5.0, reset);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(spare.clone()));
        assert_eq!(
            cycle(
                ctx,
                reset,
                reading(reset, 100.0, 80.0, &[]),
                &[("spare", spare)]
            ),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
    });
}

#[test]
fn replacing_a_login_does_not_inherit_its_persisted_model_limit() {
    exercise(&[], |f, ctx, start| {
        f.model_week("spare", 100.0);
        let live = reading(start, 100.0, 80.0, &[]);
        let spare = reading(start, 5.0, 60.0, &[]);
        assert_ne!(
            cycle(ctx, start, live.clone(), &[("spare", spare.clone())]),
            CycleOutcome::Swapped
        );

        let name = ProfileName::parse("spare").unwrap();
        crate::commands::profile::login_check::login_checked(
            &f.e.store,
            &name,
            Some(&f.e.home),
            || {
                let slot = f.e.slot("spare");
                private(
                    &slot.with_file_name(".claude.json"),
                    &json!({"oauthAccount": {"accountUuid": "u-replacement"}}).to_string(),
                );
                private(&slot, &tests_fixture_identity::body(&slot));
                Ok(())
            },
        )
        .unwrap();
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(spare.clone()));
        assert_eq!(
            cycle(ctx, start + 1, live, &[("spare", spare)]),
            CycleOutcome::Swapped
        );
        let account = tests_fixture_identity::read(&f.e.home.join(".claude")).unwrap();
        assert_eq!(account.key(), "u-replacement");
    });
}

#[test]
fn a_legacy_weekly_peak_cannot_hold_a_login_out_after_its_model_week_resets() {
    exercise(&[], |f, ctx, start| {
        ctx.settings.target_week_max = 95;
        // The old writer filed the 98% Fable reading under the later
        // all-models reset, without recording the figure's origin.
        let mut legacy = serde_json::to_value(ctx.rs.load_ledger().unwrap().unwrap()).unwrap();
        legacy["high_water"] = json!({"spare": {
            "session": {"used": 20.0, "resets_at": start + 3_600},
            "week": {"used": 98.0, "resets_at": start + 86_400}
        }});
        private(&ctx.rs.ledger, &legacy.to_string());
        private(
            &f.e.root.join(".auto-switch.d/usage.json"),
            &json!({"version": 1, "accounts": {"spare": {
                "seven_day": {"used_percentage": 80.0, "resets_at": start + 86_400},
                "week_models": [{"label": "Fable", "used_percentage": 98.0,
                    "resets_at": start - 1, "observed_at": start - 60}],
                "observed_at": start - 60,
                "source": "statusline"
            }}})
            .to_string(),
        );
        let aggregate = reading(start, 5.0, 80.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        assert_eq!(
            cycle(
                ctx,
                start,
                reading(start, 100.0, 80.0, &[]),
                &[("spare", aggregate)],
            ),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("spare"));
        let ledger = ctx.rs.load_ledger().unwrap().unwrap();
        let peaks = ledger.high_water.applicable("spare", None, None, start);
        assert_eq!(peaks.session.unwrap().used, 20.0);
        assert_eq!(peaks.week.unwrap().used, 80.0);
    });
}

#[test]
fn only_the_credit_login_has_room_at_the_model_threshold() {
    for used in [98.0, 100.0] {
        exercise(&["credit"], |f, ctx, start| {
            f.mark_overflow("credit");
            let live = reading(
                start,
                81.0,
                80.0,
                &[(used, start + 60), (98.0, start + 120)],
            );
            let spare = reading(start, 10.0, 40.0, &[(98.0, start + 180)]);
            let credit = reading(start, 0.0, 0.0, &[]);
            assert_eq!(
                cycle(ctx, start, live, &[("spare", spare), ("credit", credit)]),
                CycleOutcome::Swapped
            );
            assert!(f.live_is("credit"));
            SCENARIO.with(|s| {
                let scene = s.borrow();
                assert_eq!(scene.calls, ["credit"]);
                assert!(scene.rereads.is_empty());
                let (_, decision, reset) = &scene.decisions[0];
                assert!(matches!(decision, Decision::Swap { to, reason: Reason::OverflowIn } if to.as_str() == "credit"));
                assert_eq!(*reset, Some(start + 120));
            });
        });
    }
}

/// Concern `unreadable-account-record-drops-model-week`: a record that
/// exists but cannot be read is not a different account. The known Fable
/// week stays, so a failed live probe does not move onto a login with no
/// Fable room, and the cause is logged.
#[test]
fn an_unreadable_account_record_keeps_the_known_model_week() {
    exercise(&[], |f, ctx, start| {
        f.model_week("spare", 100.0);
        // An `org` entry is required, so this record exists and is unusable.
        private(
            &f.e.root.join(".auto-switch.d/expected/spare.json"),
            &json!({"account": "u-spare"}).to_string(),
        );
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        // The failed-probe rule acts from the third failure on.
        for offset in 0..6 {
            assert_ne!(
                cycle(
                    ctx,
                    start + offset,
                    Probed::failed(),
                    &[("spare", aggregate.clone())]
                ),
                CycleOutcome::Swapped
            );
        }
        assert!(f.live_is("work"));
        SCENARIO.with(|s| {
            let scene = s.borrow();
            for (_, decision, _) in &scene.decisions {
                assert!(
                    !matches!(decision, Decision::Swap { .. }),
                    "the known Fable week was dropped: {decision:?}"
                );
            }
            assert!(scene.rereads.is_empty());
        });
        assert!(
            f.log().contains("model usage for spare kept"),
            "{}",
            f.log()
        );
    });
}

/// Concern `unreadable-account-record-drops-model-week`, the other branch: a
/// usable record naming another account still drops the evidence, so the
/// same fleet moves to `spare` once its record is repaired to name a
/// different login than the one the stored week belongs to.
#[test]
fn a_record_for_another_account_still_drops_the_model_week() {
    exercise(&[], |f, ctx, start| {
        f.model_week("spare", 100.0);
        private(
            &f.e.root.join(".auto-switch.d/expected/spare.json"),
            &json!({"account": "u-elsewhere", "org": null}).to_string(),
        );
        let aggregate = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(aggregate.clone()));
        for offset in 0..6 {
            cycle(
                ctx,
                start + offset,
                Probed::failed(),
                &[("spare", aggregate.clone())],
            );
        }
        SCENARIO.with(|s| {
            let scene = s.borrow();
            assert!(
                scene.decisions.iter().any(
                    |(_, d, _)| matches!(d, Decision::Swap { to, .. } if to.as_str() == "spare")
                ),
                "{:?}",
                scene.decisions
            );
        });
        assert!(!f.log().contains("model usage for spare kept"));
    });
}

/// Concern `recordless-profile-accepts-any-account-evidence`: a profile with
/// no record trusts the login it holds, but stored weeks carry the login that
/// observed them, so a replaced login's full Fable week is never adopted, and
/// the first record written afterwards names only the new account.
#[test]
fn a_recordless_profile_does_not_adopt_a_replaced_logins_model_week() {
    exercise(&[], |f, ctx, start| {
        use crate::commands::profile::auto_switch::kit::State;
        use crate::commands::profile::expected;

        let name = ProfileName::parse("spare").unwrap();
        let state = State::new(&f.e.root).unwrap();
        assert_eq!(expected::recorded(&state, &name), None);
        f.model_week("spare", 100.0);
        // Replace the login out of band, so no record is written.
        let slot = f.e.slot("spare");
        private(
            &slot.with_file_name(".claude.json"),
            &json!({"oauthAccount": {"accountUuid": "u-replacement"}}).to_string(),
        );
        private(&slot, &tests_fixture_identity::body(&slot));
        assert_eq!(expected::recorded(&state, &name), None);

        let spare = reading(start, 5.0, 60.0, &[]);
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(spare.clone()));
        cycle(
            ctx,
            start,
            reading(start, 100.0, 80.0, &[]),
            &[("spare", spare)],
        );
        SCENARIO.with(|s| {
            let scene = s.borrow();
            assert!(
                matches!(&scene.decisions[0].1, Decision::Swap { to, .. } if to.as_str() == "spare"),
                "the replaced login's week was adopted: {:?}",
                scene.decisions[0].1
            );
        });
        let record = expected::recorded(&state, &name);
        assert!(
            record.as_deref().is_none_or(|r| r == "u-replacement"),
            "{record:?}"
        );
    });
}
