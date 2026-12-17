//! Issue #3702, fault 3: a target below `--session-at` is chosen over one at
//! or above it.
//!
//! On 7 December the first swap went to a login at 98%, and a second swap
//! was needed 69 seconds later. Under #3752's rule 1 a plan target at 93% or
//! more is never taken with `--session-at 95 --margin 3`, a failed-probe
//! move included, so a login below the line is chosen whenever one is
//! known. The credit and overflow ways are covered by #3728's
//! `an_overflow_move_takes_a_credit_login_below_the_session_line_over_one_at_it`.
//!
//! Each test runs the real `run_cycle` of a watch under a temporary private
//! HOME and profile root (`tests_issue_2910_fixture::fleet`: `work` live,
//! `spare` and `late` stored), with stand-in readings, a live probe that
//! answers 429, and a synthetic clock. The tests assert on the cycle
//! outcome and which login is live, never on wording, and use no timer,
//! retry or poll. Wired from `tests.rs`.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter, set_clock,
};
use super::super::decide::{Decision, Probed, Reason};
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_with};
use super::super::settings::Settings;
use super::super::tests_revalidate_cause::{ctx_with, probes_for};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::test_support::{EnvGuard, env_lock};
use std::cell::{Cell, RefCell};
use std::time::Duration;

pub(super) const INTERVAL: i64 = 30;

/// The live reading, the stored logins' readings, and whether the live
/// probe answers 429.
type Scene = (Probed, Vec<(&'static str, Probed)>, bool);

thread_local! {
    static SCENE: RefCell<Option<Scene>> = RefCell::default();
    /// How many confirming reads [`confirm`] was asked for.
    pub(super) static CONFIRMS: Cell<usize> = const { Cell::new(0) };
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (live, table, http429) = SCENE.with(|s| s.borrow().clone().unwrap());
    // Issue #3879: the label is in the cycle's `Extra` when the decision is
    // made, as the rotator's own measurement sets it.
    let extra = Extra {
        live_label: http429.then_some(ProbeLabel::Http429),
        ..Extra::default()
    };
    decide_with(ctx, snap, live, probes_for(snap, &table), clock(), &extra)
}

fn confirm(_: &Ctx, target: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    CONFIRMS.with(|n| n.set(n.get() + 1));
    SCENE.with(|s| {
        let scene = s.borrow();
        let (_, table, _) = scene.as_ref().unwrap();
        let p = table
            .iter()
            .find(|(n, _)| *n == target.as_str())
            .map(|(_, p)| p.clone())
            .expect("a confirming reading");
        (p, None)
    })
}

fn call(_: &Ctx, _: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    CallAnswer::Accepted
}

/// The flags of 7 and 11 December.
fn settings() -> Settings {
    Settings {
        session_at: 95,
        week_at: 98,
        margin: 3,
        upgrade_margin: 30,
        hold: 3600,
        target_week_max: 95,
        interval: INTERVAL as u64,
        ..reporter()
    }
}

pub(super) fn exercise(scenario: impl FnOnce(&Fleet, &mut Ctx, i64)) {
    let mut f = fleet(&["late"], &[]);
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
    ctx.settings = settings();
    ctx.now = clock;
    ctx.reread = Some(confirm);
    ctx.call_check = Some(call);
    SCENE.with(|s| *s.borrow_mut() = None);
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

/// A direct reading whose session resets an hour after `start` and whose
/// week a day after it.
pub(super) fn at(start: i64, session: f64, week: f64) -> Probed {
    let mut report = UsageReport::empty(UsageState::Ok);
    report.session = Some(window("session", session, start + 3_600));
    report.week_all = Some(window("all models", week, start + 86_400));
    Probed::from_report(&report)
}

pub(super) fn cycle(
    ctx: &mut Ctx,
    t: i64,
    live: Probed,
    table: &[(&'static str, Probed)],
    http429: bool,
) -> CycleOutcome {
    set_clock(t);
    SCENE.with(|s| *s.borrow_mut() = Some((live, table.to_vec(), http429)));
    run_cycle(ctx, Mode::Watch).unwrap()
}

/// `spare` at or above the line with a nearly empty week, `late` below it
/// by the margin with a busier week. `late` at 70% is 24 points
/// below a live login at 94%, under `--upgrade-margin` 30, so no upgrade
/// moves a live login that reads.
fn table(start: i64, spare: f64) -> [(&'static str, Probed); 2] {
    [
        ("spare", at(start, spare, 5.0)),
        ("late", at(start, 70.0, 60.0)),
    ]
}

/// A threshold swap off a live login at 97% takes `late` at 70%, not
/// `spare` at 98% (the 7 December target) or at 94% (11 December).
#[test]
fn a_threshold_swap_takes_the_login_below_the_line() {
    for spare in [98.0, 94.0] {
        exercise(|f, ctx, start| {
            let got = cycle(
                ctx,
                start,
                at(start, 97.0, 12.0),
                &table(start, spare),
                false,
            );
            assert_eq!(got, CycleOutcome::Swapped, "spare at {spare}: {}", f.log());
            assert!(f.live_is("late"), "spare at {spare}: {}", f.log());
        });
    }
}

/// A live login last read at 94% that then answers 429 makes a swap due at
/// once. Issue #3734: after the 429 the cycle makes no further usage read,
/// so neither `late` below the line nor `spare` at 94% is read to confirm
/// it, and the cycle raises the ALERT on `work`.
#[test]
fn a_429_off_an_unknown_live_login_reads_no_target_and_alerts() {
    exercise(|f, ctx, start| {
        let rows = table(start, 94.0);
        let first = cycle(ctx, start, at(start, 94.0, 51.0), &rows, false);
        assert_eq!(first, CycleOutcome::Stayed, "{}", f.log());
        let t = start + INTERVAL;
        CONFIRMS.with(|n| n.set(0));
        let got = cycle(ctx, t, Probed::failed(), &rows, true);
        assert_eq!(got, CycleOutcome::Alerted, "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
        assert_eq!(CONFIRMS.with(Cell::get), 0, "no read after the 429");
    });
}

thread_local! {
    /// The snapshot the last measurement of this thread was given.
    static SNAP: RefCell<Option<Snap>> = RefCell::default();
}

fn measure_kept(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    SNAP.with(|s| *s.borrow_mut() = Some(snap.clone()));
    measure(ctx, snap)
}

/// Issue #3879, review round 3: a live login last read at 94% whose sign-in
/// end then comes within the margin, and whose next live read answers 429.
/// On the cycle's outlook (the last known reading near `--session-at`), the
/// swap off it is `reason=projected`, which is due: the outlook is applied
/// before the sign-in end move, which leaves a projected swap as it is.
/// Applied the other way round, the swap would be `reason=sign-in-end`,
/// which is not due. Issues #3943 and #3962: the live login answered 429 and
/// its swap is due, so it is left with no read of the target, unconfirmed on
/// the target's last good reading.
#[test]
fn a_failed_read_near_the_threshold_on_an_ending_sign_in_keeps_the_projected_swap() {
    use crate::commands::profile::sign_in_end::utc;
    use crate::commands::profile::tests_sign_in_end::StandIn;
    exercise(|f, ctx, start| {
        let margin = 2 * 3_600;
        let s = StandIn::new();
        // Outside the margin at `start`, inside it one interval later.
        s.answer("live", &utc(Some(start + margin + INTERVAL / 2)));
        for who in ["spare", "late"] {
            s.answer(who, &utc(Some(start + 20 * 86_400)));
        }
        ctx.sign_in_claude = s.claude();
        ctx.settings.sign_in_end_margin = margin as u64;
        ctx.measure = Some(measure_kept);
        let rows = table(start, 94.0);
        let first = cycle(ctx, start, at(start, 94.0, 51.0), &rows, false);
        assert_eq!(first, CycleOutcome::Stayed, "{}", f.log());
        ctx.reread = Some(|_, _, _| {
            CONFIRMS.with(|n| n.set(n.get() + 1));
            (Probed::failed(), Some(ProbeLabel::Http429))
        });
        ctx.call_check = None;
        CONFIRMS.with(|n| n.set(0));
        let t = start + INTERVAL;
        let got = cycle(ctx, t, Probed::failed(), &rows, true);
        assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
        assert_eq!(CONFIRMS.with(Cell::get), 0, "no read of the target");
        let room = super::tests_issue_3962::live_room(f);
        assert_eq!(room, Some(false), "unconfirmed: {}", f.log());
        // The cycle's decision on its outlook, as its freshness step made it.
        assert!(ctx.live_outlook.is_some(), "{}", f.log());
        let snap = SNAP.with(|s| s.borrow().clone()).expect("a measured cycle");
        let again = measure(ctx, &snap).unwrap().decision;
        let want = Decision::Swap {
            to: ProfileName::parse("late").unwrap(),
            reason: Reason::Projected,
        };
        assert_eq!(again, want, "{}", f.log());
    });
}
