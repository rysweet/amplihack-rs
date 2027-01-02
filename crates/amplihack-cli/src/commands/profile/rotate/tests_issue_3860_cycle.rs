//! Issue #3860 in a real cycle: off a spent live plan login, or one past
//! `--session-at` that is not itself room for the overflow rule, with no plan
//! login under `--target-week-max` that can take the work, the cycle takes
//! the login above the ceiling with session room and the most room, before
//! a credit login. Off a credit login it leaves for such a login, and a live
//! plan login of that kind is not moved onto credits. Wired from
//! `above_ceiling.rs`.
//!
//! The fleet is the issue #2910 cycle fixture (`tests_issue_2910_fixture`):
//! the real swap, ledger and log under a temporary HOME and profile root, a
//! stubbed probe, a synthetic decision clock, and no `claude`, network or
//! inherited profile root. `work` is live. Settings are the reporter's:
//! `--session-at 85 --week-at 90 --margin 3`, ceiling 95.
//!
//! Each test asserts the outcome, the decision and the live login. The swap
//! line's suffix is counted by calling `target_msg::ceiling::suffix`, so no
//! test pins the wording of a message.

use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_msg::ceiling;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, run_full, stub,
};
use crate::commands::profile::rotate::decide::{Decision, Probed};
use crate::commands::profile::rotate::fresh::live::{Basis, Outlook, projected};
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_with, snapshot};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;

thread_local! {
    /// The decision of the cycle's measurement and the login it recorded as
    /// taken above the ceiling.
    static DECIDED: RefCell<Option<(Decision, Option<ProfileName>)>> =
        const { RefCell::new(None) };
}

/// The fixture's stub measurement, recording what it decided.
fn recording(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    let seen = (m.decision.clone(), m.seen.above_ceiling.clone());
    DECIDED.with(|d| *d.borrow_mut() = Some(seen));
    Ok(m)
}

fn decided() -> (Decision, Option<ProfileName>) {
    DECIDED
        .with(|d| d.borrow().clone())
        .expect("the cycle measured")
}

/// One cycle in `mode` with the reporter's settings.
fn cycle_in(f: &Fleet, live: Probed, table: &[(&str, Probed)], mode: Mode) -> CycleOutcome {
    run_with(f, reporter(), live, table, mode)
}

fn run_with(
    f: &Fleet,
    s: Settings,
    live: Probed,
    table: &[(&str, Probed)],
    mode: Mode,
) -> CycleOutcome {
    DECIDED.with(|d| *d.borrow_mut() = None);
    run_full(f, s, live, table, &[], mode, None, recording)
}

fn cycle(f: &Fleet, live: Probed, table: &[(&str, Probed)]) -> CycleOutcome {
    cycle_in(f, live, table, Mode::Watch)
}

/// The decision's target, if it is a swap.
fn target(d: &Decision) -> Option<&str> {
    match d {
        Decision::Swap { to, .. } => Some(to.as_str()),
        _ => None,
    }
}

/// How many times the log carries the suffix for a move onto `to`.
fn suffixes(f: &Fleet, to: &str) -> usize {
    let s = ceiling::suffix(Some(&name(to)), &name(to));
    assert!(!s.is_empty());
    f.log().matches(&s).count()
}

/// A plan login with the spend limit reported.
fn spend_limited(session: f64, week: f64) -> Probed {
    Probed {
        spend_limit: true,
        ..rd(session, week, None)
    }
}

/// Case A: both other plan logins are above the ceiling with some room. The
/// cycle moves to the one with the most room, and its one swap line says so.
#[test]
fn a_spent_live_login_takes_the_above_ceiling_login_with_the_most_room() {
    let f = fleet(&["third"], &[]);
    let out = cycle(
        &f,
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 98.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    let (d, recorded) = decided();
    assert_eq!(target(&d), Some("spare"), "{log}");
    assert_eq!(recorded, Some(name("spare")));
    assert_eq!(suffixes(&f, "spare"), 1, "{log}");
}

/// A move onto a login under the ceiling is not the last resort: no suffix.
#[test]
fn a_move_under_the_ceiling_has_no_suffix() {
    let f = fleet(&["third"], &[]);
    let out = cycle(
        &f,
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 20.0, None)),
            ("third", rd(10.0, 98.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, None);
    assert_eq!(suffixes(&f, "spare"), 0, "{log}");
}

/// A login above the ceiling with more room than `spare` is passed over when
/// it is blocked, spend-limited, at 100% or without session room by the
/// margin (rule 1 of #1906: 84% is above 85 minus 3).
#[test]
fn above_ceiling_logins_that_cannot_take_work_are_never_chosen() {
    let cases: [(&str, Probed); 4] = [
        ("blocked", rd(10.0, 96.0, None)),
        ("spend limit", spend_limited(10.0, 96.0)),
        ("at 100%", exh(100.0, 96.0)),
        ("no session room", rd(84.0, 96.0, None)),
    ];
    for (what, third) in cases {
        let f = fleet(&["third"], &[]);
        if what == "blocked" {
            f.limit("third", "week_limit", clock() + 3600);
        }
        let out = cycle(
            &f,
            exh(100.0, 50.0),
            &[("spare", rd(10.0, 98.0, None)), ("third", third)],
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{what}: {log}");
        assert!(f.live_is("spare"), "{what}: {log}");
        assert_eq!(target(&decided().0), Some("spare"), "{what}: {log}");
    }
}

/// With nothing above the ceiling that can take work, the cycle stays.
#[test]
fn with_no_usable_login_above_the_ceiling_the_cycle_stays() {
    let f = fleet(&[], &[]);
    let out = cycle(&f, exh(100.0, 50.0), &[("spare", rd(84.0, 97.0, None))]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(decided(), (Decision::Alert, None));
}

/// The reporter's settings with an unknown plan reset counted as far, so a
/// move onto credits is not held for the `--overflow-wait` gate.
fn credit_settings() -> Settings {
    Settings {
        overflow_unknown_reset: true,
        ..reporter()
    }
}

/// The maintainer's order: a usable credit login waits while a plan login
/// above the ceiling has session room. The cycle takes the plan login with
/// the most room, and its swap line says it is above the ceiling.
#[test]
fn a_usable_credit_login_waits_for_a_plan_login_above_the_ceiling() {
    let f = fleet(&["third", "credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 98.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, Some(name("spare")), "{log}");
    assert_eq!(suffixes(&f, "spare"), 1, "{log}");
}

/// With no plan login above the ceiling that has session room (84% is
/// above 85 minus 3), the credit login is taken, as before.
#[test]
fn with_no_session_room_above_the_ceiling_the_credit_login_is_taken() {
    let f = fleet(&["third", "credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        exh(100.0, 50.0),
        &[
            ("spare", rd(84.0, 97.0, None)),
            ("third", rd(84.0, 98.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credits"), "{log}");
    assert_eq!(decided().1, None, "{log}");
}

/// A live plan login above the ceiling with session room is weekly capacity
/// too: its week past `--week-at` does not move it onto a usable credit
/// login. Without this hold the cycle would leave it for credits and the
/// next cycle would leave credits for it again.
#[test]
fn a_live_plan_login_above_the_ceiling_with_room_is_not_moved_onto_credits() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        rd(10.0, 97.0, None),
        &[
            ("spare", rd(84.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(target(&decided().0), None, "{log}");
}

/// Crusty round 4 on PR #3864: the live plan login is under the ceiling and
/// between `--session-at` and 100% (86%), so it is due to move but not
/// spent. The only plan capacity is a login above the ceiling with session
/// room, and a credit login is usable. The gate holds the credit move for
/// that login, so the cycle takes it this cycle, before the work meets a
/// limit, and does not end in the ALERT (issue #3765).
#[test]
fn a_live_login_past_session_at_takes_the_above_ceiling_login_before_credits() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, Some(name("spare")), "{log}");
    assert_eq!(suffixes(&f, "spare"), 1, "{log}");
}

/// The same band with no plan login above the ceiling that has session room
/// (84% is above 85 minus 3): nothing holds the credit move, and the cycle
/// takes the credit login at the threshold, as before #3860.
#[test]
fn a_live_login_past_session_at_takes_credits_with_no_session_room_above_the_ceiling() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(84.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credits"), "{log}");
    assert_eq!(decided().1, None, "{log}");
}

/// A live plan login above the ceiling and past `--session-at` is not room
/// for the overflow rule either: with a login above the ceiling that has
/// session room, the cycle takes it rather than credits.
#[test]
fn a_live_login_above_the_ceiling_past_session_at_takes_the_login_with_room() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        rd(90.0, 96.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, Some(name("spare")), "{log}");
}

/// The plan logins of the maintainer's host case besides `spare`.
const HOST: [&str; 9] = [
    "alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india",
];

/// One cycle on the maintainer's host case: the live login at session 100%,
/// ten plan logins with weeks from 95.1% to 99.5% (all above the 95%
/// ceiling, none under it) read as `plan`, and a usable credit login.
fn host_cycle(f: &Fleet, plan: [(&str, Probed); 10]) -> CycleOutcome {
    f.mark_overflow("credits");
    let mut table: Vec<(&str, Probed)> = plan.to_vec();
    table.push(("credits", rd(10.0, 10.0, None)));
    run_with(f, credit_settings(), exh(100.0, 50.0), &table, Mode::Watch)
}

fn host_fleet() -> Fleet {
    let names: Vec<&str> = HOST.iter().copied().chain(["credits"]).collect();
    fleet(&names, &[])
}

/// The maintainer's host case (issue comment 7713129220): steps waited
/// while the ceiling kept the rotator off accounts that still had room.
/// The live login is spent, about ten plan logins are above the ceiling,
/// some with session room and some without, and a credit login is usable.
/// The cycle takes the login above the ceiling with session room and the
/// most room (`foxtrot`, 95.6%), not the first by name with session room
/// (`charlie`). It neither stays on the spent live login nor moves onto
/// credits, and logins with more week room but no session room (84% and
/// above, past 85 minus 3) are passed over.
#[test]
fn a_host_of_logins_above_the_ceiling_takes_the_one_with_session_room_and_most_room() {
    let f = host_fleet();
    let out = host_cycle(
        &f,
        [
            ("spare", rd(84.0, 95.1, None)),
            ("alpha", exh(100.0, 96.0)),
            ("bravo", rd(90.0, 95.2, None)),
            ("charlie", rd(30.0, 98.0, None)),
            ("delta", rd(10.0, 96.5, None)),
            ("echo", rd(50.0, 97.0, None)),
            ("foxtrot", rd(20.0, 95.6, None)),
            ("golf", rd(70.0, 99.0, None)),
            ("hotel", rd(83.0, 96.0, None)),
            ("india", rd(10.0, 99.5, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("foxtrot"), "{log}");
    assert!(!f.live_is("credits") && !f.live_is("work"), "{log}");
    assert_eq!(decided().1, Some(name("foxtrot")), "{log}");
    assert_eq!(suffixes(&f, "foxtrot"), 1, "{log}");
}

/// The same host with no login above the ceiling that has session room:
/// all weekly plan capacity is used, so the credit login is taken.
#[test]
fn a_host_of_logins_above_the_ceiling_without_session_room_takes_credits() {
    let f = host_fleet();
    let out = host_cycle(
        &f,
        [
            ("spare", rd(84.0, 95.1, None)),
            ("alpha", exh(100.0, 96.0)),
            ("bravo", rd(90.0, 95.2, None)),
            ("charlie", rd(84.0, 95.6, None)),
            ("delta", rd(86.0, 96.5, None)),
            ("echo", rd(99.0, 97.0, None)),
            ("foxtrot", rd(88.0, 98.0, None)),
            ("golf", exh(100.0, 99.0)),
            ("hotel", rd(83.0, 96.0, None)),
            ("india", rd(95.0, 99.5, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credits"), "{log}");
    assert_eq!(decided().1, None, "{log}");
}

/// Off a working credit login the cycle leaves for a plan login above the
/// ceiling with session room, and its swap line says so.
#[test]
fn off_a_credit_login_the_cycle_takes_a_plan_login_above_the_ceiling() {
    let f = fleet(&["third"], &[]);
    f.mark_overflow("work");
    let out = cycle(
        &f,
        rd(10.0, 10.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 98.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, Some(name("spare")), "{log}");
    assert_eq!(suffixes(&f, "spare"), 1, "{log}");
}

/// Off a credit login, a plan login under the ceiling in another
/// organisation beats one above the ceiling in the live login's own.
#[test]
fn off_a_credit_login_a_login_under_the_ceiling_elsewhere_beats_one_above_it() {
    let f = fleet(
        &["third"],
        &[("work", "org-a"), ("spare", "org-a"), ("third", "org-b")],
    );
    f.mark_overflow("work");
    let out = cycle(
        &f,
        rd(10.0, 10.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 20.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("third"), "{log}");
    assert_eq!(decided().1, None, "{log}");
}

/// A login under the ceiling without session room comes after a login
/// above it with session room: the cycle takes the one above the ceiling.
#[test]
fn a_login_above_the_ceiling_with_session_room_beats_one_under_it_without() {
    let f = fleet(&["third"], &[]);
    let out = cycle(
        &f,
        exh(100.0, 50.0),
        &[
            ("spare", rd(84.0, 20.0, None)),
            ("third", rd(10.0, 97.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("third"), "{log}");
    assert_eq!(decided().1, Some(name("third")), "{log}");
}

/// A limit event on the live login this cycle leaves it no room, whatever
/// its probe reads, so the last resort applies.
#[test]
fn a_limit_event_on_the_live_login_triggers_the_last_resort() {
    let f = fleet(&[], &[]);
    f.limit("work", "session_limit", clock() + 3600);
    let out = cycle(&f, rd(40.0, 40.0, None), &[("spare", rd(10.0, 97.0, None))]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, Some(name("spare")));
}

/// A live login whose week is above the ceiling but that still has room is
/// not spent: the cycle does as before and stays.
#[test]
fn a_live_login_with_room_keeps_the_existing_outcome() {
    let f = fleet(&[], &[]);
    let out = cycle(&f, rd(10.0, 96.0, None), &[("spare", rd(10.0, 97.0, None))]);
    let log = f.log();
    assert!(f.live_is("work"), "{out:?}\n{log}");
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert_eq!(decided().1, None);
    assert_eq!(suffixes(&f, "spare"), 0, "{log}");
}

/// A dry run decides the same target and moves nothing.
#[test]
fn a_dry_run_reports_the_same_target_without_moving() {
    let f = fleet(&["third"], &[]);
    let before = f.log();
    let out = cycle_in(
        &f,
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 98.0, None)),
        ],
        Mode::DryRun,
    );
    assert_eq!(out, CycleOutcome::Swapped);
    assert!(f.live_is("work"), "nothing moved");
    assert_eq!(f.log(), before, "a dry run writes no log");
    let (d, recorded) = decided();
    assert_eq!(target(&d), Some("spare"));
    assert_eq!(recorded, Some(name("spare")));
}

/// The affinity guard: a login under the ceiling in another organisation
/// beats one above the ceiling in the live login's organisation.
#[test]
fn a_login_under_the_ceiling_in_another_organisation_beats_one_above_it() {
    let f = fleet(
        &["third"],
        &[("work", "org-a"), ("spare", "org-a"), ("third", "org-b")],
    );
    let out = cycle(
        &f,
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", rd(10.0, 20.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("third"), "{log}");
    assert_eq!(decided().1, None);
}

/// A lower ceiling: the login under it is taken although the one above it
/// has more room.
#[test]
fn a_login_under_the_ceiling_beats_one_above_it_with_more_room() {
    let f = fleet(&["third"], &[]);
    let s = Settings {
        target_week_max: 60,
        ..reporter()
    };
    let out = run_with(
        &f,
        s,
        exh(100.0, 50.0),
        &[
            ("spare", rd(75.0, 20.0, None)),
            ("third", rd(10.0, 65.0, None)),
        ],
        Mode::Watch,
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(decided().1, None);
}

/// The decision on `live` and `table` with the live login's outlook set to a
/// projected session of 100% and a week of 30%, made by the real
/// `decide_with` under the fleet's guarded HOME and profile root.
fn decide_on_projection(f: &Fleet, live: Probed, table: &[(&str, Probed)]) -> Measurement {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
    ]);
    g.clear("CLAUDE_CONFIG_DIR");
    g.clear("AMPLIHACK_HOME");
    g.clear("CODEX_HOME");
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    let mut ctx = ctx_with(&f.e, stub);
    ctx.settings = reporter();
    ctx.now = clock;
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    ctx.live_outlook = Some(Outlook {
        name: name("work"),
        session: projected(82.0, 1.0, 60),
        week: 30.0,
        basis: Basis::Projected,
        floor: 0,
        quiet: false,
        evidence: None,
        held: None,
    });
    let probes = table.iter().map(|(n, p)| (name(n), p.clone())).collect();
    decide_with(&ctx, &snap, live, probes, clock(), &Extra::default()).unwrap()
}

/// Crusty round 2 on PR #3864: a projected session clamped to 100% is not a
/// spent live login. `work` is measured at 82% session and 30% week, rising
/// fast, and the only other plan login is at 97% of its week. The outlook
/// gives the no-capacity ALERT as before #3860, and never a move onto the
/// login above the ceiling while `work` still has room.
#[test]
fn a_projected_session_at_100_on_a_live_login_with_room_never_takes_the_last_resort() {
    let f = fleet(&[], &[]);
    assert_eq!(projected(82.0, 1.0, 60), 100.0, "the projection is clamped");
    let m = decide_on_projection(&f, rd(82.0, 30.0, None), &[("spare", rd(10.0, 97.0, None))]);
    assert_eq!(m.decision, Decision::Alert);
    assert_eq!(m.seen.above_ceiling, None);
    assert!(f.live_is("work"));
}

/// The control for the case above: the same outlook over a live login that
/// is spent as measured still takes the last resort, so the outlook keeps
/// the move the real reading makes and does not hide it.
#[test]
fn the_same_outlook_over_a_spent_live_login_keeps_the_last_resort() {
    let f = fleet(&[], &[]);
    let m = decide_on_projection(&f, exh(100.0, 30.0), &[("spare", rd(10.0, 97.0, None))]);
    assert_eq!(target(&m.decision), Some("spare"));
    assert_eq!(m.seen.above_ceiling, Some(name("spare")));
}

#[path = "tests_issue_4237.rs"]
mod tests_issue_4237;
