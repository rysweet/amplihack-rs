//! Issue #3994, part (b): a failed live read with evidence of no room moves
//! the host in that cycle.
//!
//! The evidence is that of `live_no_room::judge`: a standing step limit
//! record on a counted model, or a last good reading that was full. With
//! it, the decision treats the live plan login as it treats one with a limit
//! event (E11) and moves to a plan login with room for the model. Without
//! it, a 429 is a stay as before.
//!
//! The real `run_cycle` runs on the #3867 fixture (`work` live, `spare` and
//! `reserve` plan logins, no credit fallback). The stand-in usage source
//! hands the test's readings to the real decision. The last good reading
//! goes through a first cycle that reads the live login, as in
//! `tests_issue_3987_cycle.rs`.

use super::super::account::Account;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reason};
use super::super::log::msg;
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_measured, decide_with, live_name};
use super::super::settings::live_no_room::Evidence;
use super::super::settings::{CreditFallback, HostModels, ModelSet};
use super::super::step_block::note_model_limit;
use super::super::tests_issue_1804_cycle::{CREDITS, Fx, WORK, n};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, live_after, private_env, reading_of, readings, room, spent, start, swapped_to,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::auto_switch::{self, Observation, Taken};
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::recipe::run::limit_patterns::LimitModel;
use crate::test_support::env_lock;
use std::sync::Mutex;

const DAY: i64 = 86_400;

/// What the last decision gave: the decision, its note and the evidence.
type Kept = (Decision, Option<String>, Option<Evidence>);

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
/// The live login's report for a good read.
static LIVE_REPORT: Mutex<Option<UsageReport>> = Mutex::new(None);
/// The label of a failed live read.
static LABEL: Mutex<Option<ProbeLabel>> = Mutex::new(None);

fn keep(m: &Measurement) {
    *KEPT.lock().unwrap() = Some((m.decision.clone(), m.note.clone(), m.seen.live_no_room));
}

fn kept() -> Kept {
    KEPT.lock().unwrap().take().expect("a decision")
}

fn others(snap: &Snap) -> Vec<(crate::commands::profile::name::ProfileName, Probed)> {
    (snap.candidates.iter())
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect()
}

/// A good live read of [`LIVE_REPORT`], recorded in `usage.json` as the
/// probe records a direct read.
fn measure_read(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let report = LIVE_REPORT.lock().unwrap().clone().expect("a live report");
    let root = ctx.store.root();
    let view = auto_switch::lease_view(root)?.unwrap_or_default();
    let o = Observation {
        profile: live.to_string(),
        account: view.account_in(live.as_str()).to_string(),
        report: report.clone(),
    };
    let taken = Taken {
        direct: true,
        at: Some(now()),
        ..Taken::default()
    };
    auto_switch::record_taken(root, [(&o, taken)], now())?;
    let p = Probed::from_report(&report);
    let m = decide_measured(ctx, snap, p, others(snap), now())?;
    keep(&m);
    Ok(m)
}

/// A failed live read, labelled [`LABEL`].
fn measure_failed(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let extra = Extra {
        live_label: *LABEL.lock().unwrap(),
        ..Extra::default()
    };
    let m = decide_with(ctx, snap, Probed::failed(), others(snap), now(), &extra)?;
    keep(&m);
    Ok(m)
}

/// The confirmation's read of a candidate: the test's reading of it, as a
/// production re-read gives a fresh one.
fn reread(
    _: &Ctx,
    who: &crate::commands::profile::name::ProfileName,
    _: std::time::Duration,
) -> (Probed, Option<ProbeLabel>) {
    (reading_of(who.as_str()), None)
}

/// The fixture with no credit fallback, a re-reader for the confirmation,
/// and the live read failed with `label`.
fn start_failed(label: Option<ProbeLabel>) -> (Fx, Ctx) {
    let (f, mut c) = start(None);
    *LABEL.lock().unwrap() = label;
    c.measure = Some(measure_failed);
    c.reread = Some(reread);
    (f, c)
}

fn fable_note(f: &Fx) {
    let t = now();
    note_model_limit(
        &f.root,
        &n(WORK),
        t - 40,
        Some(t + 3 * DAY),
        LimitModel::Fable,
    );
}

/// A plan login with room on its session and all-models week, and its Fable
/// week at `fable` per cent.
fn with_fable(session: f64, week: f64, fable: f64) -> Probed {
    let mut p = room(session, week);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: fable,
        resets_at: Some(now() + 3 * DAY),
        resets_text: None,
        observed_at: None,
    }];
    p
}

/// A first cycle with a good live read: session 0%, the all-models week at
/// `all` and the Fable week at `fable`. No plan login has room, so it moves
/// nothing. Later cycles read the live login as failed.
fn read_live(f: &Fx, c: &mut Ctx, all: f64, fable: f64) {
    let t = now();
    let window = |label: &str, used, resets| UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_at: Some(resets),
        resets_text: None,
        observed_at: None,
    };
    let state = match all.max(fable) >= 100.0 {
        true => UsageState::WeeklyExhausted,
        false => UsageState::Ok,
    };
    *LIVE_REPORT.lock().unwrap() = Some(UsageReport {
        session: Some(window("session", 0.0, t + 3600)),
        week_all: Some(window("all models", all, t + 4 * DAY)),
        week_models: vec![window("Fable", fable, t + 3 * DAY)],
        ..UsageReport::empty(state)
    });
    readings(&[(SPARE, Probed::failed()), (RESERVE, spent())]);
    c.measure = Some(measure_read);
    run_cycle(c, Mode::Watch).unwrap();
    kept();
    assert_eq!(live_after(f).as_deref(), Some(WORK), "{:?}", f.logged());
    c.measure = Some(measure_failed);
}

/// The `swap` line the cycle wrote.
fn swap_line(f: &Fx) -> String {
    let lines = f.logged();
    let found = lines.iter().find(|l| l.starts_with("swap "));
    found
        .cloned()
        .unwrap_or_else(|| panic!("no swap line: {lines:?}"))
}

/// Asserts the cycle moved to `to` on `want`, and that its swap line carries
/// the clause of the same evidence.
fn assert_moved(f: &Fx, got: CycleOutcome, to: &str, want: Want) {
    let (decision, _, ev) = kept();
    assert_eq!(got, CycleOutcome::Swapped, "{decision:?} {:?}", f.logged());
    let ev = ev.expect("the evidence is kept on `Seen`");
    assert!(want(ev), "{ev:?}");
    assert!(matches!(decision, Decision::Swap { .. }), "{decision:?}");
    assert_eq!(swapped_to(f).as_deref(), Some(to), "{:?}", f.logged());
    assert_eq!(live_after(f).as_deref(), Some(to));
    let line = swap_line(f);
    assert!(line.contains(&ev.clause()), "{line}");
}

/// Whether the evidence is the one a case wants.
type Want = fn(Evidence) -> bool;

fn fable_limit(e: Evidence) -> bool {
    matches!(e, Evidence::Limit(LimitModel::Fable, until) if until > now())
}

/// Case 1: a 429 with a standing counted Fable record and a plan login with
/// Fable room. On main this is a stay.
#[test]
fn a_429_with_a_standing_record_moves_to_a_plan_login_in_that_cycle() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_moved(&f, got, SPARE, fable_limit);
}

/// Case 1b: the move goes to the plan login with room for the model, past
/// one whose Fable week is at `--week-at` though it has more room otherwise.
#[test]
fn the_move_takes_the_plan_login_with_room_for_the_model() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    let _env = private_env(&f, &c);
    fable_note(&f);
    let week_at = f64::from(c.settings.week_at);
    readings(&[
        (SPARE, with_fable(5.0, 30.0, week_at)),
        (RESERVE, with_fable(20.0, 50.0, 10.0)),
    ]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_moved(&f, got, RESERVE, fable_limit);
}

/// Case 2: a 429 with no record and a last reading below 100% is a stay,
/// with the 429 note, as on main. (With no last reading at all, main makes
/// the #3962 projected move; that is left as it is.)
#[test]
fn a_429_with_no_evidence_stays_as_before() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    let _env = private_env(&f, &c);
    read_live(&f, &mut c, 60.0, 80.0);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, note, ev) = kept();
    assert_ne!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(decision, Decision::Stay, "{:?}", f.logged());
    assert_eq!(note, Some(msg::stay_live_429()));
    assert_eq!(ev, None);
    assert!(
        f.logged().contains(&msg::stay_live_429()),
        "{:?}",
        f.logged()
    );
    assert_eq!(live_after(&f).as_deref(), Some(WORK), "{:?}", f.logged());
}

/// A full last reading, then a failed read: the Fable week at 100% gives
/// `ModelWeek`, the all-models week at 100% gives `Week`.
#[test]
fn a_full_last_reading_then_a_failed_read_moves() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let cases: [(f64, f64, Want); 2] = [
        (99.0, 100.0, |e| e == Evidence::ModelWeek(LimitModel::Fable)),
        (100.0, 50.0, |e| e == Evidence::Week),
    ];
    for (all, fable, want) in cases {
        let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
        let _env = private_env(&f, &c);
        read_live(&f, &mut c, all, fable);
        readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert_moved(&f, got, SPARE, want);
    }
}

/// A record for a model the host does not count (outside `--models`, or
/// named by `--overflow-ignores-model-week`) moves nothing: the 429 stay.
#[test]
fn a_record_for_a_model_the_host_does_not_count_keeps_the_429_stay() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for by_models in [true, false] {
        let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
        let _env = private_env(&f, &c);
        match by_models {
            true => c.settings.models = HostModels::of(&[LimitModel::Opus]),
            false => c.settings.overflow_ignores_model_week = ModelSet::of(&["Fable"]),
        }
        read_live(&f, &mut c, 60.0, 80.0);
        fable_note(&f);
        readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        let (decision, note, ev) = kept();
        assert_ne!(got, CycleOutcome::Swapped, "{by_models}: {:?}", f.logged());
        assert_eq!(decision, Decision::Stay, "{by_models}: {:?}", f.logged());
        assert_eq!(note, Some(msg::stay_live_429()), "{by_models}");
        assert_eq!(ev, None);
        assert_eq!(live_after(&f).as_deref(), Some(WORK), "{:?}", f.logged());
    }
}

/// A failed read other than a 429, with a standing record, moves in the
/// first cycle, not after the failed-probe limit. Without the record the
/// first failed read is damped to a stay, as before.
#[test]
fn a_non_429_failure_with_evidence_moves_in_the_first_cycle() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for with_record in [true, false] {
        let (f, mut c) = start_failed(Some(ProbeLabel::Transport));
        let _env = private_env(&f, &c);
        read_live(&f, &mut c, 60.0, 80.0);
        if with_record {
            fable_note(&f);
        }
        readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        if with_record {
            assert_moved(&f, got, SPARE, fable_limit);
            continue;
        }
        let (decision, _, ev) = kept();
        assert_ne!(got, CycleOutcome::Swapped, "{decision:?} {:?}", f.logged());
        assert_eq!(ev, None);
        assert_eq!(live_after(&f).as_deref(), Some(WORK));
        assert_eq!(c.failed_live, 1, "the failed probe is still counted");
    }
}

/// The move made on the evidence is no failed-probe swap: damping and the
/// failed-probe rules leave it alone.
#[test]
fn a_429_with_evidence_is_no_failed_probe_swap() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    let _env = private_env(&f, &c);
    read_live(&f, &mut c, 60.0, 80.0);
    fable_note(&f);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    let (decision, _, ev) = kept();
    assert!(ev.is_some_and(fable_limit), "{ev:?}");
    assert!(
        !matches!(
            decision,
            Decision::Swap {
                reason: Reason::FailedProbe,
                ..
            }
        ),
        "{decision:?}"
    );
}

/// Review round 2, finding 1: the evidence stops the live login for the
/// hold on an unread credit login (`fresh_credit::live_can_run`). A live 429
/// with a standing record, no plan login with room and `team-credits` read
/// as nothing: the move onto it stands, as after a limit event.
#[test]
fn a_429_with_evidence_and_no_plan_room_moves_onto_an_unread_credit_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    c.settings.overflow_wait = 0;
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[
        (SPARE, spent()),
        (RESERVE, spent()),
        (CREDITS, Probed::failed()),
    ]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, _, ev) = kept();
    assert!(ev.is_some_and(fable_limit), "{ev:?}");
    assert_eq!(got, CycleOutcome::Swapped, "{decision:?} {:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(CREDITS), "{:?}", f.logged());
}

/// The live snapshot changed by `tweak` before the failed read is decided,
/// as a stand-in for the state the exclusion cases need.
fn measure_tweaked(
    ctx: &Ctx,
    snap: &Snap,
    tweak: fn(&mut Snap),
) -> Result<Measurement, ProfileError> {
    let mut snap = snap.clone();
    tweak(&mut snap);
    measure_failed(ctx, &snap)
}

/// Review round 2, finding 2: a live login left out of the evidence rule
/// keeps no evidence on `Seen` though a standing record shows no room.
fn assert_no_evidence(f: &Fx) {
    let (decision, _, ev) = kept();
    assert_eq!(ev, None, "{decision:?} {:?}", f.logged());
}

/// A live credit fallback keeps its own rules: a standing record on it
/// moves nothing on the failed-read evidence.
#[test]
fn a_live_credit_fallback_is_left_out_of_the_evidence_rule() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    c.settings.credit_fallback = CreditFallback::of(WORK);
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_no_evidence(&f);
}

/// A live overflow login is under the overflow rules, not E11.
#[test]
fn a_live_overflow_login_is_left_out_of_the_evidence_rule() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    c.measure = Some(|ctx, snap| {
        measure_tweaked(ctx, snap, |s| {
            s.overflow.push(OverflowEntry::new(n(WORK), 3))
        })
    });
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_no_evidence(&f);
}

/// A live login whose sign-in has ended, with its owner proved, is decided
/// by the ended-login rules (#2218, #3808), not on the evidence. Two guards
/// hold this: the `on` term in `observe_decide`, and the excluded reading
/// that replaces the live probe, whose room is not `Failed`. The test pins
/// the outcome, so it fails only when both are dropped.
#[test]
fn a_live_login_with_an_ended_owner_is_left_out_of_the_evidence_rule() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    c.measure = Some(|ctx, snap| {
        measure_tweaked(ctx, snap, |s| {
            let raw =
                br#"{"oauthAccount":{"accountUuid":"u-work","emailAddress":"work@example.com"}}"#;
            s.ended_owner = Account::from_claude_json(raw);
            assert!(s.ended_owner.is_some());
        })
    });
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[(SPARE, with_fable(5.0, 40.0, 10.0)), (RESERVE, spent())]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_no_evidence(&f);
}

/// Review round 3, minor finding 1: with the evidence and no login with
/// room, the cycle alerts as after a limit event. The log names the record
/// and drops the 429 stay note, and no swap line is written.
#[test]
fn a_429_with_evidence_and_no_room_anywhere_alerts_and_names_the_record() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_failed(Some(ProbeLabel::Http429));
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[(SPARE, spent()), (RESERVE, spent()), (CREDITS, spent())]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, note, ev) = kept();
    let lines = f.logged();
    assert_eq!(got, CycleOutcome::Alerted, "{decision:?} {lines:?}");
    assert!(ev.is_some_and(fable_limit), "{ev:?}");
    assert_ne!(note, Some(msg::stay_live_429()), "{lines:?}");
    assert!(!lines.contains(&msg::stay_live_429()), "{lines:?}");
    assert!(!lines.iter().any(|l| l.starts_with("swap ")), "{lines:?}");
    let named = |l: &String| l.starts_with("note: login work hit its Fable limit");
    assert!(lines.iter().any(named), "{lines:?}");
    assert_eq!(live_after(&f).as_deref(), Some(WORK), "{lines:?}");
}
