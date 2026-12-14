//! Real reader, passive reconstruction, decision, confirmation and swap.
//! Only the probes are injected. Every profile and usage file is temporary.

use super::cycle::{Ctx, CycleOutcome, Mode};
use super::decide::Probed;
use super::decide::target_confirm::Why;
use super::decide::target_msg::reject;
use super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, run_full, set_clock,
};
use super::measure::{self, ProbeLabel};
use super::observe::{Measurement, Snap, decide_measured};
use super::tests_issue_1870::exh;
use super::tests_issue_3301_reading::{env, report};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::usage_cmd::{ErrorReason, Probe};
use crate::commands::profile::usage_source::Source;
use std::cell::RefCell;
use std::time::Duration;

struct Scene {
    mode: ProbeMode,
    model: Option<f64>,
    /// The per-model week in the target's stored reading, by percentage
    /// used; `None` for a reading with no per-model week.
    stored_model: Option<f64>,
    calls: Vec<ProfileName>,
    /// The label of each confirming read.
    labels: Vec<Option<ProbeLabel>>,
}

thread_local! {
    static SCENE: RefCell<Scene> = const { RefCell::new(Scene {
        mode: ProbeMode::Text, model: Some(100.0), stored_model: None, calls: Vec::new(),
        labels: Vec::new(),
    }) };
}

fn measure_passive(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let probes = snap
        .candidates
        .iter()
        .map(|who| {
            let stored_model = SCENE.with(|s| s.borrow().stored_model);
            let reader = measure::reader(ctx, env(ProbeMode::Text), 1, clock());
            reader.profile_with(who, false, |mode| {
                let mut r = report(mode, clock(), stored_model.is_some());
                if let Some(used) = stored_model {
                    r.week_models[0].used_percentage = used;
                }
                r.session.as_mut().unwrap().used_percentage =
                    if who.as_str() == "top" { 10.0 } else { 99.0 };
                Probe::read(r, Source::Fallback)
            });
            // Recording uses its own clock. The fixture may have waited for
            // the environment lock since fleet creation, so reconstruct at
            // the recorded observation time rather than before it.
            let state = State::new(ctx.store.root()).unwrap();
            let observed_at = state.try_load_usage().unwrap().accounts[who.as_str()].observed_at;
            set_clock(observed_at);
            let reader = measure::reader(ctx, env(ProbeMode::Ordered), 1, clock());
            let p = reader.profile_with(who, false, |_| panic!("expected passive reconstruction"));
            assert_eq!(p.source, Some(Source::Passive));
            assert_eq!(
                p.report.week_models.len(),
                usize::from(stored_model.is_some())
            );
            (who.clone(), measure::reading(who.as_str(), &p))
        })
        .collect();
    decide_measured(ctx, snap, exh(100.0, 20.0), probes, clock())
}

fn confirm(ctx: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    let (mode, model) = SCENE.with(|s| {
        let mut s = s.borrow_mut();
        s.calls.push(who.clone());
        (s.mode, s.model)
    });
    let reader = measure::reader(ctx, env(mode), 1, clock());
    let p = reader.profile_with(who, false, |mode| {
        let Some(used) = model else {
            return Probe::failed(ErrorReason::ReadFailed, None);
        };
        let mut r = report(mode, clock(), true);
        r.week_models[0].used_percentage = used;
        Probe::read(r, Source::Fallback)
    });
    let label = measure::label_of(&p);
    SCENE.with(|s| s.borrow_mut().labels.push(label));
    (measure::reading(who.as_str(), &p), label)
}

#[test]
fn issue_3301_every_swap_confirms_its_fresh_passive_target_and_rejects_model_equality() {
    for mode in [ProbeMode::Auto, ProbeMode::Text] {
        for used in [97.0, 98.0, 100.0] {
            let f = fleet(&["top"], &[]);
            SCENE.with(|s| {
                *s.borrow_mut() = Scene {
                    mode,
                    model: Some(used),
                    stored_model: None,
                    calls: Vec::new(),
                    labels: Vec::new(),
                }
            });
            let mut settings = reporter();
            settings.week_at = 98;
            settings.target_week_max = 100;
            let out = run_full(
                &f,
                settings,
                exh(100.0, 20.0),
                &[],
                &[],
                Mode::Watch,
                Some(confirm),
                measure_passive,
            );
            assert_eq!(
                out == CycleOutcome::Swapped,
                used < 98.0,
                "mode={mode:?}, model={used}, outcome={out:?}\n{}",
                f.log(),
            );
            assert_eq!(f.live_is("top"), used < 98.0);
            assert_eq!(f.live_is("work"), used >= 98.0);
            SCENE.with(|s| assert_eq!(s.borrow().calls, [name("top")]));
        }
    }
}

#[test]
fn issue_3301_reconsideration_waits_for_another_cycle_to_confirm_an_alternative() {
    let f = fleet(&["top", "alternative"], &[]);
    SCENE.with(|s| {
        *s.borrow_mut() = Scene {
            mode: ProbeMode::Text,
            model: Some(100.0),
            stored_model: None,
            calls: Vec::new(),
            labels: Vec::new(),
        }
    });
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 20.0),
        &[],
        &[],
        Mode::Watch,
        Some(confirm),
        measure_passive,
    );
    assert_ne!(out, CycleOutcome::Swapped);
    assert!(f.live_is("work"));
    SCENE.with(|s| assert_eq!(s.borrow().calls, [name("top")]));
}

/// Runs one cycle with the live login `work` week-blocked, the target `top`
/// read passively from a recent stored reading whose all-models week is
/// below `--week-at`, with the stored per-model week `stored_model`, and a
/// confirming read that fails with a label.
fn blocked_live_unread_target(stored_model: Option<f64>) -> (Fleet, CycleOutcome) {
    let f = fleet(&["top"], &[]);
    f.block("work", "week", clock() + 3600);
    SCENE.with(|s| {
        *s.borrow_mut() = Scene {
            mode: ProbeMode::Text,
            model: None,
            stored_model,
            calls: Vec::new(),
            labels: Vec::new(),
        }
    });
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 20.0),
        &[],
        &[],
        Mode::Watch,
        Some(confirm),
        measure_passive,
    );
    (f, out)
}

/// Issue #3848: a week-blocked live login does not let a target whose
/// confirming read failed be taken on its stored reading, whatever its
/// stored per-model week. A target whose stored model week is used up is
/// rejected unread; one with room is read once and rejected on the failure.
#[test]
fn issue_3301_blocked_login_recovery_never_takes_a_target_whose_read_failed() {
    for (stored_model, read) in [(100.0, false), (10.0, true)] {
        let (f, out) = blocked_live_unread_target(Some(stored_model));
        assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
        assert!(!f.live_is("top"), "{}", f.log());
        SCENE.with(|s| {
            let expected = if read { vec![name("top")] } else { vec![] };
            assert_eq!(s.borrow().calls, expected);
        });
    }
}

/// Issue #3347, test 1: the target's stored reading has no per-model week,
/// so a used-up model week may be unseen. Its confirming read is unknown, and
/// it is rejected as unknown: no swap.
#[test]
fn issue_3347_a_target_with_no_known_model_week_is_unknown_and_not_swapped_to() {
    let (f, out) = blocked_live_unread_target(None);
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
    assert!(!f.live_is("top"), "{}", f.log());
    let label = SCENE.with(|s| {
        let s = s.borrow();
        assert_eq!(s.calls, [name("top")]);
        s.labels[0].expect("the confirming read is unknown")
    });
    let rejected = reject(
        &name("top"),
        &Why::Unknown(label),
        reporter().target_week_max,
    );
    assert!(
        f.log().lines().any(|l| l.ends_with(&rejected)),
        "{}",
        f.log()
    );
}

/// Issue #3347, test 2, reversed by issue #3848: a stored per-model week
/// below `--week-at` no longer lets a target whose confirming read failed be
/// taken unread. It is read once and the live login stays.
#[test]
fn issue_3347_a_known_model_week_below_the_threshold_is_not_taken_unread() {
    let below = f64::from(reporter().week_at) - 1.0;
    let (f, out) = blocked_live_unread_target(Some(below));
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
    SCENE.with(|s| assert_eq!(s.borrow().calls, [name("top")]));
}

/// Issue #3347, test 3: a stored per-model week at or above `--week-at` is
/// rejected, as today.
#[test]
fn issue_3347_a_known_model_week_at_the_threshold_is_rejected() {
    let week_at = f64::from(reporter().week_at);
    for used in [week_at, 100.0] {
        let (f, out) = blocked_live_unread_target(Some(used));
        assert_ne!(out, CycleOutcome::Swapped, "{used}: {}", f.log());
        assert!(f.live_is("work"), "{used}: {}", f.log());
    }
}

#[test]
fn issue_3301_stored_exhausted_model_is_never_selected_from_passive_usage() {
    let f = fleet(&["top"], &[]);
    SCENE.with(|s| {
        *s.borrow_mut() = Scene {
            mode: ProbeMode::Text,
            model: Some(10.0),
            stored_model: Some(100.0),
            calls: Vec::new(),
            labels: Vec::new(),
        }
    });
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 20.0),
        &[],
        &[],
        Mode::Watch,
        Some(confirm),
        measure_passive,
    );
    assert_ne!(out, CycleOutcome::Swapped);
    assert!(f.live_is("work"));
    SCENE.with(|s| assert!(s.borrow().calls.is_empty()));
}

/// A model observation can be recorded after selection took its passive
/// snapshot. A failed confirmation must still respect that retained limit.
#[test]
fn issue_3301_failed_confirmation_respects_a_model_limit_recorded_after_selection() {
    fn observe_model_after_selection(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
        let m = measure_passive(ctx, snap)?;
        for who in &snap.candidates {
            let reader = measure::reader(ctx, env(ProbeMode::Text), 1, clock());
            reader.profile_with(who, false, |mode| {
                Probe::read(report(mode, clock(), true), Source::Fallback)
            });
        }
        Ok(m)
    }
    let f = fleet(&["top"], &[]);
    f.block("work", "week", clock() + 3600);
    SCENE.with(|s| {
        *s.borrow_mut() = Scene {
            mode: ProbeMode::Text,
            model: None,
            stored_model: None,
            calls: Vec::new(),
            labels: Vec::new(),
        }
    });
    let out = run_full(
        &f,
        reporter(),
        exh(100.0, 20.0),
        &[],
        &[],
        Mode::Watch,
        Some(confirm),
        observe_model_after_selection,
    );
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"));
    SCENE.with(|s| assert_eq!(s.borrow().calls, [name("top")]));
}
