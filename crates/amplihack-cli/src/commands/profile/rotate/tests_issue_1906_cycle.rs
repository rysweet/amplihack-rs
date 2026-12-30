//! Issue #1906: a move off a live plan login takes only a plan login whose
//! session is at or below `--session-at` minus `--margin`, a swap the live
//! session makes due only one below the live login's session, and with none
//! the rotator stays and logs that once.
//!
//! Each cycle test runs the real `run_cycle` of a watch under a temporary
//! HOME and profile root (`tests_issue_2910_fixture::fleet`: `work` live,
//! `spare` stored), with stand-in readings and a synthetic clock. The flags
//! are the issue's: `--session-at 95 --week-at 98 --margin 3
//! --upgrade-margin 30 --hold 3600 --target-week-max 95 --interval 30`.
//! The tests assert on outcomes only: the cycle outcome, the decision, which
//! login is live, `Seen::why` and how many times the stay line was written.
//! None asserts on wording.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target::NoMove;
use super::super::decide::target_msg::stay_note;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, reporter, set_clock,
};
use super::super::decide::{Decision, Measured, Probed, Reading};
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::settings::Settings;
use super::super::tests_revalidate_cause::{ctx_with, probes_for};
use super::session_room::has_room;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;
use std::time::Duration;

/// `--interval`, and the clock step between cycles.
const INTERVAL: i64 = 30;

#[derive(Default)]
struct Scenario {
    readings: Option<(Probed, Vec<(&'static str, Probed)>)>,
    /// What a confirming read of a target returns, by name.
    confirm: Vec<(&'static str, Probed)>,
    /// The first decision of each cycle, before the live step.
    decisions: Vec<Decision>,
    /// The last decision's `Seen::why`, after every step of the cycle.
    whys: Vec<Option<NoMove>>,
}

thread_local! {
    static SCENARIO: RefCell<Scenario> = RefCell::default();
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (live, table) = SCENARIO.with(|s| s.borrow().readings.clone().unwrap());
    let measured = decide_measured(ctx, snap, live, probes_for(snap, &table), clock())?;
    SCENARIO.with(|s| s.borrow_mut().decisions.push(measured.decision.clone()));
    Ok(measured)
}

fn confirm(_: &Ctx, target: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    SCENARIO.with(|s| {
        let scene = s.borrow();
        let p = scene
            .confirm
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

/// The issue's flags.
fn settings() -> Settings {
    Settings {
        session_at: 95,
        week_at: 98,
        margin: 3,
        upgrade_margin: 30,
        hold: 3600,
        target_week_max: 95,
        interval: 30,
        ..reporter()
    }
}

fn exercise(names: &[&str], scenario: impl FnOnce(&Fleet, &mut Ctx, i64)) {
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
    ctx.settings = settings();
    ctx.now = clock;
    ctx.reread = Some(confirm);
    ctx.call_check = Some(call);
    SCENARIO.with(|s| *s.borrow_mut() = Scenario::default());
    scenario(&f, &mut ctx, clock());
}

fn window(label: &str, used_percentage: f64, reset: Option<i64>) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage,
        resets_at: reset,
        resets_text: None,
        observed_at: None,
    }
}

/// A direct reading: `session` and all-models `week`, with the session
/// window resetting at `reset` (`None`: no reset known).
fn reading(session: f64, week: f64, reset: Option<i64>, week_reset: i64) -> Probed {
    let mut report = UsageReport::empty(UsageState::Ok);
    report.session = Some(window("session", session, reset));
    report.week_all = Some(window("all models", week, Some(week_reset)));
    Probed::from_report(&report)
}

/// A reading whose session resets an hour after `start` and whose week a day
/// after it.
fn at(start: i64, session: f64, week: f64) -> Probed {
    reading(session, week, Some(start + 3_600), start + 86_400)
}

/// One cycle at `t` on the live reading `live` and the stored logins'
/// `table`; a confirming read of a stored login returns its `table` reading.
fn cycle(ctx: &mut Ctx, t: i64, live: Probed, table: &[(&'static str, Probed)]) -> CycleOutcome {
    set_clock(t);
    SCENARIO.with(|s| {
        let mut s = s.borrow_mut();
        s.readings = Some((live, table.to_vec()));
        s.confirm = table.to_vec();
    });
    let before = ctx.whys.len();
    let outcome = run_cycle(ctx, Mode::Watch).unwrap();
    assert_eq!(ctx.whys.len(), before + 1, "one decided cycle");
    let why = ctx.whys.last().cloned().flatten();
    SCENARIO.with(|s| s.borrow_mut().whys.push(why));
    outcome
}

fn last_why() -> Option<NoMove> {
    SCENARIO.with(|s| s.borrow().whys.last().cloned().flatten())
}

/// The live sessions of the issue's projected case: 79%, 85% and 91% one
/// interval apart, so the third cycle projects the live login past
/// `--session-at`.
const RISING: [f64; 3] = [79.0, 85.0, 91.0];

/// Runs one cycle per figure of `rising` (the live sessions, one interval
/// apart, week `live_week`) with `spare` reading `spare_session` (week
/// `spare_week`) throughout. Every cycle but the last stays. The last outcome.
fn projected(
    ctx: &mut Ctx,
    start: i64,
    (rising, live_week): (&[f64], f64),
    spare_session: f64,
    spare_week: f64,
) -> CycleOutcome {
    let mut outcome = CycleOutcome::Stayed;
    for (i, session) in rising.iter().enumerate() {
        let t = start + INTERVAL * i as i64;
        let table = [("spare", at(start, spare_session, spare_week))];
        outcome = cycle(ctx, t, at(start, *session, live_week), &table);
        if i + 1 < rising.len() {
            assert_ne!(outcome, CycleOutcome::Swapped, "cycle {i}");
        }
    }
    outcome
}

/// Asserts that the last cycle stayed on `work` because no target had
/// session room.
fn stayed_for_session_room(f: &Fleet, outcome: CycleOutcome) {
    assert_ne!(outcome, CycleOutcome::Swapped);
    assert!(f.live_is("work"));
    assert!(
        matches!(last_why(), Some(NoMove::NoSessionRoom { .. })),
        "{:?}",
        last_why()
    );
}

/// (a) The issue's projected swap: live `work` at 91% (week 83%) projected
/// past `--session-at`, and `spare` at 93% (week 12%). No swap; the cycle
/// stays on `work` with no target that has session room.
#[test]
fn a_projected_swap_never_takes_a_login_without_session_room() {
    exercise(&[], |f, ctx, start| {
        let outcome = projected(ctx, start, (&RISING, 83.0), 93.0, 12.0);
        stayed_for_session_room(f, outcome);
    });
}

/// The 21:33Z case: live `work` at 93% session (week 54%) projected past
/// `--session-at`, and `spare` read fresh in the same cycle at 95%. No swap.
/// The 95% target fails the room rule (95 is above 92) as well as the
/// less-session rule, so this pins the reported case, not the less-session
/// rule alone; the 85/88 case below is the one that pins that rule.
#[test]
fn a_projected_swap_never_takes_a_target_at_95_from_a_live_login_at_93() {
    exercise(&[], |f, ctx, start| {
        let outcome = projected(ctx, start, (&[81.0, 87.0, 93.0], 54.0), 95.0, 20.0);
        stayed_for_session_room(f, outcome);
    });
}

/// A target below the line by the margin, but with more session use than
/// the live login, is not taken: live `work` at 85% projected past the line,
/// `spare` at 88% (room 12, enough for the relief rule).
#[test]
fn a_projected_swap_never_takes_a_target_with_more_session_use_than_the_live_login() {
    exercise(&[], |f, ctx, start| {
        let outcome = projected(ctx, start, (&[65.0, 75.0, 85.0], 30.0), 88.0, 12.0);
        stayed_for_session_room(f, outcome);
    });
}

/// (b) The issue's threshold swap: live `work` at 97% (week 12%) and `spare`
/// at 94% (week 83%). No swap back to a login still over the line.
#[test]
fn a_threshold_swap_never_takes_a_login_without_session_room() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 94.0, 83.0))];
        let outcome = cycle(ctx, start, at(start, 97.0, 12.0), &table);
        let first = SCENARIO.with(|s| s.borrow().decisions[0].clone());
        assert_eq!(first, Decision::Alert);
        stayed_for_session_room(f, outcome);
    });
}

/// A threshold swap the week alone makes due is exempt from the less-session
/// rule (the maintainer's ruling on #1906 of 11 December 01:37Z, rule 2):
/// live `work` at 40% session and 99% week (past `--week-at` 98, its session
/// far below `--session-at`), `spare` at 85% session and 10% week. `spare`
/// meets the room rule (85 is at or below 92) and the week rules, so the
/// move is taken although `spare` has more session use than `work`.
#[test]
fn a_week_only_threshold_swap_takes_a_target_with_more_session_use_and_room() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 85.0, 10.0))];
        let outcome = cycle(ctx, start, at(start, 40.0, 99.0), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("spare"));
    });
}

/// The ruling's first example: live `work` at 2% session and 99% week moves
/// to `spare` at 5% session and 10% week.
#[test]
fn a_week_only_threshold_swap_off_a_session_near_0_moves_to_a_login_with_room() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 5.0, 10.0))];
        let outcome = cycle(ctx, start, at(start, 2.0, 99.0), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("spare"));
    });
}

/// The ruling's second example: the same live login never moves to a login
/// at 93% of its session, which fails the room rule (93 is above 92).
#[test]
fn a_week_only_threshold_swap_never_takes_a_target_without_session_room() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 93.0, 10.0))];
        let outcome = cycle(ctx, start, at(start, 2.0, 99.0), &table);
        stayed_for_session_room(f, outcome);
    });
}

/// A threshold swap the week alone makes due still takes a target with less
/// session use than the live login: live `work` at 40% session and 99% week,
/// `spare` at 30% session and 10% week.
#[test]
fn a_week_only_threshold_swap_takes_a_target_with_less_session_use() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 30.0, 10.0))];
        let outcome = cycle(ctx, start, at(start, 40.0, 99.0), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("spare"));
    });
}

/// (c) A target at exactly `--session-at` minus `--margin` (92%), or lower,
/// is still taken by a threshold swap.
#[test]
fn a_threshold_swap_takes_a_target_at_the_margin_or_below() {
    for session in [92.0, 85.0] {
        exercise(&[], |f, ctx, start| {
            let table = [("spare", at(start, session, 40.0))];
            let outcome = cycle(ctx, start, at(start, 97.0, 12.0), &table);
            assert_eq!(outcome, CycleOutcome::Swapped, "spare at {session}");
            assert!(f.live_is("spare"));
        });
    }
}

/// (c) A target at exactly 92%, or lower, is still taken by a projected swap
/// off a live login at 93%, which it is below.
#[test]
fn a_projected_swap_takes_a_target_at_the_margin_or_below() {
    for session in [92.0, 85.0] {
        exercise(&[], |f, ctx, start| {
            let outcome = projected(ctx, start, (&[81.0, 87.0, 93.0], 83.0), session, 12.0);
            assert_eq!(outcome, CycleOutcome::Swapped, "spare at {session}");
            assert!(f.live_is("spare"));
        });
    }
}

/// The 11 December 00:29Z and 01:29Z cases: live `work` used up (100% of
/// its session, week 50%) and the only plan target, `spare`, at 99% (00:29Z)
/// or 98% (01:29Z) of its session (week 20%). The plan-room move that took
/// `spare` is not made: the cycle stays on `work`, as no overflow login is
/// set up, for want of session room.
#[test]
fn a_plan_room_move_off_a_used_up_login_never_takes_a_target_at_99_or_98() {
    for session in [99.0, 98.0] {
        exercise(&[], |f, ctx, start| {
            let table = [("spare", at(start, session, 20.0))];
            let outcome = cycle(ctx, start, at(start, 100.0, 50.0), &table);
            let first = SCENARIO.with(|s| s.borrow().decisions[0].clone());
            assert!(
                !matches!(first, Decision::Swap { .. }),
                "spare at {session}: {first:?}"
            );
            stayed_for_session_room(f, outcome);
        });
    }
}

/// A plan-room move off a used-up login still takes a target with session
/// room: live `work` at 100%, `spare` at 92%.
#[test]
fn a_plan_room_move_off_a_used_up_login_takes_a_target_with_room() {
    exercise(&[], |f, ctx, start| {
        let table = [("spare", at(start, 92.0, 20.0))];
        let outcome = cycle(ctx, start, at(start, 100.0, 50.0), &table);
        assert_eq!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("spare"));
    });
}

/// How many times `why`'s stay line is in the rotate log.
fn written(f: &Fleet, why: &NoMove) -> usize {
    let line = stay_note(why, &settings()).expect("a stay line");
    f.log().lines().filter(|l| l.contains(&line)).count()
}

/// (d) The no-room stay records the earliest session reset still ahead,
/// across the live login and the plan logins, and a second cycle of the same
/// stay writes no new line.
#[test]
fn the_no_room_stay_records_the_next_reset_and_is_written_once() {
    exercise(&["third"], |f, ctx, start| {
        let week = start + 86_400;
        let table = [
            ("spare", reading(94.0, 83.0, Some(start + 120), week)),
            ("third", reading(96.0, 42.0, Some(start + 600), week)),
        ];
        let live = reading(97.0, 12.0, Some(start + 1_800), week);
        let first = cycle(ctx, start, live.clone(), &table);
        assert_ne!(first, CycleOutcome::Swapped);
        let why = last_why().expect("a no-move reason");
        assert_eq!(
            why,
            NoMove::NoSessionRoom {
                next_reset: Some(start + 120),
                unknown: 0,
            }
        );
        assert_eq!(written(f, &why), 1);
        let again = cycle(ctx, start + INTERVAL, live, &table);
        assert_eq!(again, first);
        assert_eq!(last_why(), Some(why.clone()));
        assert_eq!(written(f, &why), 1);
        assert!(f.live_is("work"));
    });
}

/// (d) With no session reset known, the stay records none.
#[test]
fn the_no_room_stay_with_no_known_reset_records_none() {
    exercise(&[], |f, ctx, start| {
        let week = start + 86_400;
        let table = [("spare", reading(94.0, 83.0, None, week))];
        let outcome = cycle(ctx, start, reading(97.0, 12.0, None, week), &table);
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert_eq!(
            last_why(),
            Some(NoMove::NoSessionRoom {
                next_reset: None,
                unknown: 0
            })
        );
    });
}

/// The guard's target test at its edges: below `--session-at`, at or below
/// it less `--margin`, and below the live session; with a margin of 0,
/// strictly below the line.
#[test]
fn session_room_is_below_the_line_by_the_margin_and_below_the_live_login() {
    let target = |session: f64| Measured {
        name: ProfileName::parse("spare").unwrap(),
        reading: Reading::Measured {
            session,
            week: 10.0,
        },
        windows: Default::default(),
        spend_limit: false,
        unknown: false,
        live_elsewhere: false,
        model_unread: false,
        confirmed_first: false,
        short_session: false,
    };
    let s = settings();
    assert!(has_room(&s, 97.0, &target(92.0)));
    assert!(!has_room(&s, 97.0, &target(92.5)));
    assert!(!has_room(&s, 97.0, &target(93.0)));
    assert!(
        !has_room(&s, 92.0, &target(92.0)),
        "not below the live login"
    );
    assert!(has_room(&s, 92.0, &target(91.9)));
    let s0 = Settings { margin: 0, ..s };
    assert!(has_room(&s0, 97.0, &target(94.9)));
    assert!(!has_room(&s0, 97.0, &target(95.0)));
    let failed = Measured {
        reading: Reading::Failed,
        ..target(0.0)
    };
    assert!(
        has_room(&s, 97.0, &failed),
        "fit rules it out, not the guard"
    );
}
