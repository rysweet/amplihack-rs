//! Issue #3736: a live login that can still run never moves to a plan login
//! at or above `--session-at`.
//!
//! - A live credit login whose all-models week, or one per-model week, is
//!   spent stays on credits while the only plan logins are at or above the
//!   line. It moves only to a credit login below the line (#3728).
//! - A live plan login that can still run is not moved by a plan-room move
//!   onto a login at or above the line with less session room than it has.
//!
//! Each cycle test runs the real `run_cycle` of a watch on the
//! `tests_issue_3670` harness, with stand-in readings, stand-in login names
//! and a synthetic clock. The tests assert on the outcome, the decisions,
//! the overflow tag and which login is live; none reads a log line.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::target::NoMove;
use super::super::decide::target_seen::tests_issue_2910_fixture::{Fleet, reporter};
use super::super::decide::{Decision, Measured, Probed, Reason};
use super::super::overflow::{OverflowInput, Tag, Verdict, decide_overflow};
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER};
use std::collections::BTreeMap;

/// The reasons of the swaps the cycles decided, in order.
fn swaps() -> Vec<Reason> {
    SCENARIO.with(|s| {
        s.borrow()
            .decisions
            .iter()
            .filter_map(|(_, d, _)| match d {
                Decision::Swap { reason, .. } => Some(*reason),
                _ => None,
            })
            .collect()
    })
}

/// The last decision's overflow tag, whether it marked the live login as
/// one that cannot still run, and whether a move off it is due.
fn last_tag() -> (Option<Tag>, bool, bool) {
    SCENARIO.with(|s| *s.borrow().tags.last().expect("a decision"))
}

/// The last decision, and why it made no move.
fn last_no_move() -> (Decision, Option<NoMove>) {
    SCENARIO.with(|s| {
        let s = s.borrow();
        let decision = s.decisions.last().expect("a decision").1.clone();
        (decision, s.whys.last().cloned().flatten())
    })
}

/// The plan logins of the issue: `plan-a` at 98% session and 93% week,
/// `plan-b` at 99% and 74%, both at or above `--session-at` (95).
fn plans(t: i64) -> [(&'static str, Probed); 3] {
    [
        ("work", reading(t, 100.0, 40.0, &[])),
        ("plan-a", reading(t, 98.0, 93.0, &[])),
        ("plan-b", reading(t, 99.0, 74.0, &[])),
    ]
}

/// Moves the host onto `credit-1` from `work`, which is at its session
/// limit: the plan logins are at or above the line, so the move takes the
/// credit login.
fn onto_credit(f: &Fleet, ctx: &mut Ctx, start: i64) {
    f.mark_overflow("credit-1");
    let [_, a, b] = plans(start);
    let table = [a, b, ("credit-1", reading(start, 0.0, 50.0, &[]))];
    let live = reading(start, 100.0, 40.0, &[]);
    assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
    assert!(f.live_is("credit-1"));
    assert_eq!(swaps(), vec![Reason::OverflowIn]);
}

/// A cycle on the live `credit-1` reading `live`, with the issue's plan
/// logins. A confirming read of a target returns `plan-a`'s reading.
fn on_credit(ctx: &mut Ctx, t: i64, live: Probed) -> CycleOutcome {
    let confirmation = Some(reading(t, 98.0, 93.0, &[]));
    SCENARIO.with(|s| s.borrow_mut().confirmation = confirmation);
    cycle(ctx, t, live, &plans(t))
}

/// Asserts that the last cycle stayed on `credit-1` with the overflow tag
/// `On`, having decided no move after the first. The login can still run
/// (not `live_spent`), and `due` says whether a move off it was due.
fn stayed_on_credit(f: &Fleet, outcome: CycleOutcome, due: bool) {
    assert_eq!(outcome, CycleOutcome::Stayed);
    assert!(f.live_is("credit-1"));
    assert_eq!(swaps(), vec![Reason::OverflowIn]);
    assert_eq!(last_tag(), (Some(Tag::On), false, due));
}

/// (a) The issue's first move: a live credit login at session 0% and
/// all-models week 100% stays, though both plan logins have more room by
/// week. Before the fix it moved `overflow-out` to `plan-a` at 98%.
#[test]
fn a_live_credit_login_with_a_spent_week_stays_off_plan_logins_at_the_session_line() {
    exercise(&["credit-1", "plan-a", "plan-b"], |f, ctx, start| {
        onto_credit(f, ctx, start);
        let t = start + 60;
        let outcome = on_credit(ctx, t, reading(t, 0.0, 100.0, &[]));
        stayed_on_credit(f, outcome, true);
    });
}

/// (a') As (a), with one per-model week spent on the live credit login
/// instead of its all-models week.
#[test]
fn a_live_credit_login_with_a_spent_model_week_stays_off_plan_logins_at_the_session_line() {
    exercise(&["credit-1", "plan-a", "plan-b"], |f, ctx, start| {
        onto_credit(f, ctx, start);
        let t = start + 60;
        let live = reading(t, 0.0, 50.0, &[(100.0, t + 600)]);
        let outcome = on_credit(ctx, t, live);
        stayed_on_credit(f, outcome, true);
    });
}

/// (b') The issue's sequence: the credit cycle, and a cycle one minute
/// later, both stay on `credit-1`.
#[test]
fn the_issues_two_cycles_both_stay_on_the_credit_login() {
    exercise(&["credit-1", "plan-a", "plan-b"], |f, ctx, start| {
        onto_credit(f, ctx, start);
        for i in 1..=2 {
            let t = start + 60 * i;
            let outcome = on_credit(ctx, t, reading(t, 0.0, 100.0, &[]));
            stayed_on_credit(f, outcome, true);
        }
    });
}

/// The plan logins the last decision held back by the session line.
fn last_session_line() -> Vec<ProfileName> {
    SCENARIO.with(|s| s.borrow().session_lines.last().cloned().unwrap_or_default())
}

/// Makes `who` an API-key profile (a `{}` login file and no
/// `oauthAccount`) and marks it, so it is the `PLATFORM_TIER` tier.
fn mark_api_key(f: &Fleet, who: &str) {
    use super::super::tests_swap::private;
    let dir = f.e.root.join(who);
    private(&dir.join(".claude.json"), r#"{"numStartups":3}"#);
    private(&dir.join(".credentials.json"), "{}");
    f.mark_overflow(who);
}

/// The issue's second move: the host moves from the full `work` onto
/// `plan-a`, and one minute later `plan-a` reads 98% session and 93% week
/// with a per-model week spent, `credit-1` has a spent model week, and
/// `plan-b` reads 99/74. `extra` is added to the second cycle's readings.
/// The second cycle's outcome.
fn plan_room_cycles(
    f: &Fleet,
    ctx: &mut Ctx,
    start: i64,
    extra: &[(&'static str, Probed)],
) -> CycleOutcome {
    f.mark_overflow("credit-1");
    let spent_model = |t: i64| reading(t, 0.0, 50.0, &[(100.0, t + 600)]);
    // `work` is full; `plan-a` has room, so the move takes it.
    let table = [
        ("plan-a", reading(start, 50.0, 50.0, &[])),
        ("plan-b", reading(start, 99.0, 74.0, &[])),
        ("credit-1", spent_model(start)),
    ];
    let confirmation = Some(reading(start, 50.0, 50.0, &[]));
    SCENARIO.with(|s| s.borrow_mut().confirmation = confirmation);
    let live = reading(start, 100.0, 40.0, &[]);
    assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
    assert!(f.live_is("plan-a"));
    assert_eq!(swaps(), vec![Reason::Threshold]);
    let t = start + 60;
    let mut table = vec![
        ("work", reading(t, 100.0, 40.0, &[])),
        ("plan-b", reading(t, 99.0, 74.0, &[])),
        ("credit-1", spent_model(t)),
    ];
    table.extend(extra.iter().cloned());
    let confirmation = Some(reading(t, 99.0, 74.0, &[]));
    SCENARIO.with(|s| s.borrow_mut().confirmation = confirmation);
    let live = reading(t, 98.0, 93.0, &[(100.0, t + 600)]);
    cycle(ctx, t, live, &table)
}

/// (b) The issue's second move: a live plan login at 98% session with a
/// per-model week spent, no usable credit login, and `plan-b` at 99%. No
/// plan-room move takes `plan-b`, which has less session room than the
/// live login, and the cycle alerts with its no-move reason (since #1906,
/// no session room), and names `plan-b` as held back by the session line
/// (`Seen::session_line`).
/// Before the fix it moved `plan-room` to `plan-b`.
#[test]
fn a_plan_room_move_never_takes_a_login_with_less_session_room_at_the_line() {
    exercise(&["credit-1", "plan-a", "plan-b"], |f, ctx, start| {
        // No other login has room: the cycle alerts with its no-move reason.
        assert_eq!(plan_room_cycles(f, ctx, start, &[]), CycleOutcome::Alerted);
        let (decision, why) = last_no_move();
        assert_eq!(decision, Decision::Alert);
        // Issue #1906: `plan-b` at 99% has no session room under
        // `--session-at` by `--margin`, so the stay is for session room.
        assert!(matches!(why, Some(NoMove::NoSessionRoom { .. })), "{why:?}");
        assert_eq!(last_session_line(), vec![name("plan-b")]);
        assert!(f.live_is("plan-a"));
        assert_eq!(swaps(), vec![Reason::Threshold]);
    });
}

/// (b) With an API key configured and the overflow-wait gate off, the
/// guarded `plan-b` still holds the API key (#1804, #3538): the live
/// `plan-a`, which can still run, is not moved `overflow-in` onto it.
#[test]
fn a_plan_login_the_session_line_holds_back_still_holds_the_api_key() {
    exercise(
        &["credit-1", "plan-a", "plan-b", "api-key"],
        |f, ctx, start| {
            mark_api_key(f, "api-key");
            let key = [("api-key", Probed::platform())];
            assert_eq!(plan_room_cycles(f, ctx, start, &key), CycleOutcome::Alerted);
            assert_eq!(last_no_move().0, Decision::Alert);
            assert_eq!(last_session_line(), vec![name("plan-b")]);
            assert!(f.live_is("plan-a"));
            assert_eq!(swaps(), vec![Reason::Threshold]);
        },
    );
}

/// (c) A live credit login whose session rises towards `--session-at` is
/// projected to reach it; with plan logins only at or above the line it
/// stays. The projection comes from the live step's re-decision, after the
/// first decision the harness records, so the test reads the outcome, the
/// swaps and the live login, and the recorded tag only as `On`.
#[test]
fn a_live_credit_login_projected_to_the_line_stays_off_plan_logins_at_it() {
    exercise(&["credit-1", "plan-a", "plan-b"], |f, ctx, start| {
        onto_credit(f, ctx, start);
        for (i, session) in [(1, 60.0), (2, 75.0), (3, 90.0)] {
            let t = start + 60 * i;
            let outcome = on_credit(ctx, t, reading(t, session, 30.0, &[]));
            assert_eq!(outcome, CycleOutcome::Stayed);
            assert!(f.live_is("credit-1"));
            assert_eq!(swaps(), vec![Reason::OverflowIn]);
            assert_eq!(last_tag().0, Some(Tag::On));
        }
    });
}

/// (c) At the rule: a live credit login projected to reach `--session-at`
/// has a move due, and with only plan logins at or above the line and no
/// other credit login it stays, taking neither a plan login nor the API key.
#[test]
fn a_projected_live_credit_login_stays_when_only_plan_logins_at_the_line_remain() {
    let live = reading(1_000_000, 90.0, 30.0, &[]);
    let v = on_credit_verdict(&live, None, Some(100.0));
    assert_eq!((v.decision, v.tag), (Decision::Stay, Some(Tag::On)));
    assert!(v.move_due && !v.live_spent);
}

/// (d) #3728 still holds: a live credit login with its week spent moves to
/// a credit login below the line.
#[test]
fn a_live_credit_login_with_a_spent_week_moves_to_a_credit_login_below_the_line() {
    exercise(
        &["credit-1", "credit-2", "plan-a", "plan-b"],
        |f, ctx, start| {
            f.mark_overflow("credit-2");
            onto_credit(f, ctx, start);
            let t = start + 60;
            let mut table = plans(t).to_vec();
            table.push(("credit-2", reading(t, 10.0, 30.0, &[])));
            let live = reading(t, 0.0, 100.0, &[]);
            assert_eq!(cycle(ctx, t, live, &table), CycleOutcome::Swapped);
            assert!(f.live_is("credit-2"));
            assert_eq!(swaps(), vec![Reason::OverflowIn, Reason::OverflowIn]);
        },
    );
}

fn name(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// The rule's verdict for a live `credit-1` reading `live`, with the issue's
/// plan logins, the API key, and `credit-2` reading `credit_2` when given.
fn on_credit_rule(live: &Probed, credit_2: Option<Probed>) -> (Decision, Option<Tag>) {
    let v = on_credit_verdict(live, credit_2, None);
    (v.decision, v.tag)
}

/// As [`on_credit_rule`], with the live login's projected session
/// `projected`, and the whole verdict.
fn on_credit_verdict(live: &Probed, credit_2: Option<Probed>, projected: Option<f64>) -> Verdict {
    let t = 1_000_000;
    let mut overflow = vec![
        OverflowEntry::new(name("credit-1"), 1),
        OverflowEntry::new(name("api-key"), PLATFORM_TIER),
    ];
    let mut candidates: Vec<Measured> = plans(t)
        .iter()
        .map(|(n, p)| Measured::new(name(n), p))
        .collect();
    candidates.push(Measured::new(name("api-key"), &reading(t, 0.0, 0.0, &[])));
    if let Some(p) = credit_2 {
        overflow.push(OverflowEntry::new(name("credit-2"), 1));
        candidates.push(Measured::new(name("credit-2"), &p));
    }
    let settings = super::super::settings::Settings {
        session_at: 95,
        week_at: 98,
        target_week_max: 99,
        overflow_wait: 0,
        hold: 0,
        margin: 0,
        overflow_unknown_reset: true,
        ..reporter()
    };
    let live_name = name("credit-1");
    decide_overflow(&OverflowInput {
        settings: &settings,
        live_name: Some(&live_name),
        live,
        candidates: &candidates,
        unmeasured_plan: &[],
        refused: &[],
        overflow: &overflow,
        blocks: &BTreeMap::new(),
        platform_block: None,
        live_projected: projected,
        regains_first: None,
        live_counted: false,
        swapped_at: None,
        now: t,
    })
}

/// (d) The API key comes after every credit login: a live credit login with
/// its week spent moves to a credit login below the line, and with none it
/// stays, taking neither the API key nor a plan login at the line.
#[test]
fn the_api_key_comes_after_every_credit_login_off_a_live_credit_login() {
    let t = 1_000_000;
    let live = reading(t, 0.0, 100.0, &[]);
    let (d, tag) = on_credit_rule(&live, Some(reading(t, 10.0, 30.0, &[])));
    let to_credit = Decision::Swap {
        to: name("credit-2"),
        reason: Reason::OverflowIn,
    };
    assert_eq!((d, tag), (to_credit, Some(Tag::In)));
    let (d, tag) = on_credit_rule(&live, None);
    assert_eq!((d, tag), (Decision::Stay, Some(Tag::On)));
}

/// (b) The ALERT line gains a suffix only when the session line held a login
/// back. The issue asks for no wording tests, so only presence is checked;
/// which logins were held back is pinned through `Seen::session_line`.
#[test]
fn the_session_line_suffix_appears_only_when_a_login_is_held_back() {
    use super::super::log::msg::session_line_held;
    assert!(session_line_held(&[]).is_empty());
    assert!(!session_line_held(&[name("plan-b")]).is_empty());
}
