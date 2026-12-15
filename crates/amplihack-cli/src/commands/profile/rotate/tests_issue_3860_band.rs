//! Issue #3860, the Fable review at b42e0e764 on PR #3864: the band in which
//! the live plan login is past `--session-at` but not spent. There the move
//! onto a login above `--target-week-max` is made only when that login holds
//! a usable per-token tier, so with no credit login or API key the live
//! login keeps its own room as before. The login under the ceiling that
//! comes first is judged by the gate's own test (`overflow_near::plan_room`).
//! A login above the ceiling in another organisation holds credits as one
//! under the ceiling there does, and is taken once the live login is spent.
//!
//! The fleet is the issue #2910 cycle fixture, as in
//! `tests_issue_3860_cycle.rs`. Settings are the reporter's:
//! `--session-at 85 --week-at 90 --margin 3`, ceiling 95. Each test asserts
//! the outcome, the live login and the login recorded as above the ceiling.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target::Unfit;
use crate::commands::profile::rotate::decide::target_confirm::Why;
use crate::commands::profile::rotate::decide::target_msg::reject;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, reporter, run_full, set_clock, stub, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed, Win};
use crate::commands::profile::rotate::fresh;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::usage_parse::UsageWindow;
use std::cell::RefCell;
use std::time::Duration;

thread_local! {
    /// The login the cycle's measurement recorded as taken above the ceiling.
    static ABOVE: RefCell<Option<ProfileName>> = const { RefCell::new(None) };
    /// Whether the cycle's first decision was a due swap (`fresh::due`).
    static DUE: RefCell<Option<bool>> = const { RefCell::new(None) };
    /// The cycle's first decision, before the freshness gate.
    static FIRST: RefCell<Option<Decision>> = const { RefCell::new(None) };
}

fn recording(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    ABOVE.with(|a| *a.borrow_mut() = m.seen.above_ceiling.clone());
    DUE.with(|d| {
        d.borrow_mut().get_or_insert(fresh::due(&m));
    });
    FIRST.with(|d| {
        d.borrow_mut().get_or_insert(m.decision.clone());
    });
    Ok(m)
}

fn due() -> Option<bool> {
    DUE.with(|d| *d.borrow())
}

fn above() -> Option<ProfileName> {
    ABOVE.with(|a| a.borrow().clone())
}

fn run_with(f: &Fleet, s: Settings, live: Probed, table: &[(&str, Probed)]) -> CycleOutcome {
    run_labelled(f, s, live, table, &[])
}

fn run_labelled(
    f: &Fleet,
    s: Settings,
    live: Probed,
    table: &[(&str, Probed)],
    labels: &[(&str, ProbeLabel)],
) -> CycleOutcome {
    ABOVE.with(|a| *a.borrow_mut() = None);
    DUE.with(|d| *d.borrow_mut() = None);
    FIRST.with(|d| *d.borrow_mut() = None);
    run_full(f, s, live, table, labels, Mode::Watch, None, recording)
}

/// The reporter's settings with an unknown plan reset counted as far, so a
/// move onto credits is not held for the `--overflow-wait` gate.
fn credit_settings() -> Settings {
    Settings {
        overflow_unknown_reset: true,
        ..reporter()
    }
}

/// `p` with a Fable week at `used`.
fn with_model_week(mut p: Probed, used: f64) -> Probed {
    p.windows.week_models.push(UsageWindow {
        label: "Fable".into(),
        used_percentage: used,
        resets_at: None,
        resets_text: None,
        observed_at: None,
    });
    p
}

/// Finding 1: no credit login and no API key, so nothing holds a per-token
/// move. The live login at 86% keeps its 14 points; the cycle does not move
/// onto a login at 99.5% of its week.
#[test]
fn a_live_login_past_session_at_with_no_per_token_tier_keeps_its_room() {
    let f = fleet(&[], &[]);
    let out = run_with(
        &f,
        reporter(),
        rd(86.0, 50.0, None),
        &[("spare", rd(10.0, 99.5, None))],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// The same fleet once the live login is spent: the move is made, credits
/// or not.
#[test]
fn the_same_live_login_once_spent_takes_the_login_above_the_ceiling() {
    let f = fleet(&[], &[]);
    let out = run_with(
        &f,
        reporter(),
        exh(100.0, 50.0),
        &[("spare", rd(10.0, 99.5, None))],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
}

/// A spend-limit reading alone on a live plan login with session room does
/// not move the decision, under the ceiling or above it: the cycle stays on
/// both fleets, so the pass adds no move of its own. A recorded block on
/// the live login does move it (`tests_issue_3860_cycle.rs`).
#[test]
fn a_spend_limit_reading_alone_moves_neither_under_nor_above_the_ceiling() {
    for spare in [rd(45.0, 20.0, None), rd(10.0, 97.0, None)] {
        let f = fleet(&[], &[]);
        let live = Probed {
            spend_limit: true,
            ..rd(40.0, 50.0, None)
        };
        let out = run_with(&f, reporter(), live, &[("spare", spare)]);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(above(), None, "{log}");
    }
}

/// Minor finding 3: a login under the ceiling whose Fable week is past
/// `--week-at` and whose room (10) is short of the relief floor (14 plus
/// the margin) is not room for the overflow gate, so it does not keep the
/// band move off the login above the ceiling that holds the credit tier.
#[test]
fn a_login_under_the_ceiling_with_a_spent_model_week_does_not_block_the_move() {
    let f = fleet(&["third", "credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        credit_settings(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("third", with_model_week(rd(10.0, 90.0, None), 93.0)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
}

/// The fleet of the organisation cases: `work` and `credits` in one
/// organisation, `spare` in another.
fn crossing_fleet() -> Fleet {
    let f = fleet(
        &["credits"],
        &[("work", "org-a"), ("spare", "org-b"), ("credits", "org-a")],
    );
    f.mark_overflow("credits");
    f
}

/// Major finding 2: in the band crossing is not allowed (the live login has
/// room and its week is below `--week-at`). A login under the ceiling in
/// another organisation holds the credit move and is not taken, so the
/// live login keeps working. This is the rule before #3860.
#[test]
fn in_the_band_a_login_under_the_ceiling_elsewhere_keeps_the_live_login() {
    let f = crossing_fleet();
    let out = run_with(
        &f,
        credit_settings(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(10.0, 50.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// A login above the ceiling in another organisation is weekly capacity in
/// the same way: in the band the live login keeps working, not credits.
#[test]
fn in_the_band_a_login_above_the_ceiling_elsewhere_keeps_the_live_login() {
    let f = crossing_fleet();
    let out = run_with(
        &f,
        credit_settings(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// Once the live login is spent, crossing is allowed and the cycle takes
/// the login above the ceiling in the other organisation, not credits.
#[test]
fn once_spent_the_login_above_the_ceiling_elsewhere_is_taken() {
    let f = crossing_fleet();
    let out = run_with(
        &f,
        credit_settings(),
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 97.0, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
}

/// Fable review at b013a4527, major finding 1: in the band the move is made
/// only when the overflow gate would have moved onto credits but for the
/// login above the ceiling. With the reporter's settings an unknown plan
/// reset is not far (`--overflow-unknown-reset` off), so the gate makes no
/// credit move, and the live login at 86% keeps its 14 points as before.
#[test]
fn in_the_band_a_credit_move_the_wait_gate_holds_keeps_the_live_login() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        reporter(),
        rd(86.0, 50.0, None),
        &[
            ("spare", rd(10.0, 99.5, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// The same fleet once the live login is spent: the wait gate does not
/// matter, and the login above the ceiling is taken.
#[test]
fn a_spent_live_login_takes_the_login_above_the_ceiling_whatever_the_wait_gate() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        reporter(),
        exh(100.0, 50.0),
        &[
            ("spare", rd(10.0, 99.5, None)),
            ("credits", rd(10.0, 10.0, None)),
        ],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
}

/// Fable review at b013a4527, major finding 2: the move off a spent live
/// login onto a login above the ceiling is a due swap (issue #3691), as a
/// move onto a login under the ceiling is.
#[test]
fn the_move_off_a_spent_live_login_above_the_ceiling_is_due() {
    let f = fleet(&[], &[]);
    let out = run_with(
        &f,
        reporter(),
        exh(100.0, 50.0),
        &[("spare", rd(10.0, 97.0, None))],
    );
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
    assert_eq!(due(), Some(true), "{log}");
}

/// Major finding 2: the target above the ceiling is known only from a
/// recent stored reading and its confirming read is HTTP 429. The swap is
/// due, so the gate takes it on that reading (issue #3691) and does not
/// leave the spent live login in place.
#[test]
fn a_due_move_above_the_ceiling_whose_confirming_read_fails_still_moves() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        f.history("aa", 1800, 30, 97);
        f.model_week("aa", 10.0);
        let out = run_labelled(
            &f,
            s(),
            exh(100.0, 75.0),
            &[("aa", unread())],
            &[("aa", ProbeLabel::Http429)],
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
    }
}

// --- Review round 6 at b013a4527 (comment 7717127984) --------------------------

/// The cycle's first decision.
fn first() -> Option<Decision> {
    FIRST.with(|d| d.borrow().clone())
}

/// A usable credit login beside the plan logins of `table`.
fn with_credits<'a>(table: &[(&'a str, Probed)]) -> Vec<(&'a str, Probed)> {
    let mut t = table.to_vec();
    t.push(("credits", rd(10.0, 10.0, None)));
    t
}

/// Item 1: the live login is at session 100%. A plan login was last read at
/// session 10% and week 97%, its week resetting days ahead, and its read
/// fails with HTTP 429. A credit login is usable and no plan reset falls
/// within `--overflow-wait`. That login was weekly room above the ceiling
/// at its last reading and is unread now, so it is not counted full: it
/// holds the credit move as any unread plan login does.
#[test]
fn a_failed_read_above_the_ceiling_holds_the_credit_login() {
    let f = fleet(&["aa", "credits"], &[]);
    f.mark_overflow("credits");
    f.history("aa", 1800, 10, 97);
    f.model_week("aa", 10.0);
    let table = with_credits(&[("aa", unread())]);
    let labels = [("aa", ProbeLabel::Http429)];
    run_labelled(&f, credit_settings(), exh(100.0, 50.0), &table, &labels);
    let log = f.log();
    assert!(!f.live_is("credits"), "{log}");
}

/// [`recording`] as a watch cycle's walk leaves it (`event_decide::on`):
/// each candidate read in the walk counts as confirmed, so the freshness
/// gate does not read it again.
fn walked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let mut m = recording(ctx, snap)?;
    let read: Vec<ProfileName> = m.others.iter().map(|(n, _)| n.clone()).collect();
    m.seen.extra.confirmed.extend(read);
    Ok(m)
}

/// Item 2, two watch cycles. `work` reads session 10%, week 50% and a Fable
/// week of 91%, past `--week-at`; `spare` reads session 10% and week 97%.
/// The first cycle moves to `spare`, which holds the credit login. On
/// `spare` the hold is the live login's own room, so the second cycle keeps
/// it and does not move back onto `work`'s spent model week, which the walk
/// read and the gate therefore does not read again.
#[test]
fn a_live_login_that_is_its_own_room_is_not_swapped_back_onto_a_spent_model_week() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let fable = || with_model_week(rd(10.0, 50.0, None), 91.0);
    let table = with_credits(&[("spare", rd(10.0, 97.0, None))]);
    let out = run_with(&f, credit_settings(), fable(), &table);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    set_clock(clock() + 60);
    let table = with_credits(&[("work", fable())]);
    let live = rd(10.0, 97.0, None);
    let out = run_full(
        &f,
        credit_settings(),
        live,
        &table,
        &[],
        Mode::Watch,
        None,
        walked,
    );
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
}

/// Item 3: the live login is at session 86% and week 50%. `spare` is at
/// session 10% and week 99.5%. `third` is at session 100%, its session
/// resetting in 20 minutes, within `--overflow-wait`. A credit login is
/// usable. The wait gate makes no credit move this cycle, so the live login
/// keeps its 14 points and the cycle does not move onto `spare`.
#[test]
fn in_the_band_a_plan_reset_within_the_wait_keeps_the_live_login() {
    let f = fleet(&["third", "credits"], &[]);
    f.mark_overflow("credits");
    let mut third = exh(100.0, 20.0);
    third.windows.session = Some(Win {
        used: 100.0,
        resets_at: Some(clock() + 1200),
    });
    let table = with_credits(&[("spare", rd(10.0, 99.5, None)), ("third", third)]);
    let out = run_with(&f, credit_settings(), rd(86.0, 50.0, None), &table);
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// Item 4: the move off a spent live login onto a login above the ceiling
/// has a reason that counts as needed by the live login
/// (`Reason::live_needs_it`), so the identity read budget is waived and a
/// second candidate is tried after a confirming read.
#[test]
fn the_move_off_a_spent_live_login_above_the_ceiling_is_needed_by_the_live_login() {
    let f = fleet(&["third"], &[]);
    let table = [
        ("spare", rd(10.0, 97.0, None)),
        ("third", rd(10.0, 98.0, None)),
    ];
    let out = run_with(&f, reporter(), exh(100.0, 50.0), &table);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    let Some(Decision::Swap { to, reason }) = first() else {
        panic!("a swap: {log}");
    };
    assert_eq!(to, name("spare"), "{log}");
    assert!(reason.live_needs_it(), "{reason:?}: {log}");
}

/// Item 5, with a credit login: `spare` is above the ceiling but its Fable
/// week is past `--week-at`, so it is not weekly room and holds nothing.
/// The spent live login moves onto the credit login.
#[test]
fn a_login_above_the_ceiling_with_a_spent_model_week_does_not_hold_credits() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let spare = with_model_week(rd(10.0, 97.0, None), 93.0);
    let table = with_credits(&[("spare", spare)]);
    let out = run_with(&f, credit_settings(), exh(100.0, 50.0), &table);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credits"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// Item 5, with no credit login: the move applies the hold's model week
/// test too, so the same `spare` is not taken off the spent live login.
#[test]
fn a_login_above_the_ceiling_with_a_spent_model_week_is_not_taken() {
    let f = fleet(&[], &[]);
    let spare = with_model_week(rd(10.0, 97.0, None), 93.0);
    let out = run_with(&f, reporter(), exh(100.0, 50.0), &[("spare", spare)]);
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// Item 6: the confirming read of the login above the ceiling shows its
/// session past `--session-at`, so the decision made again moves off it.
/// The ceiling was not the cause, so no line gives it as one.
#[test]
fn a_target_above_the_ceiling_that_loses_its_session_room_is_not_rejected_for_the_ceiling() {
    fn reread(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        (rd(90.0, 97.0, None), None)
    }
    let f = fleet(&[], &[]);
    ABOVE.with(|a| *a.borrow_mut() = None);
    let table = [("spare", rd(10.0, 97.0, None))];
    let live = exh(100.0, 50.0);
    run_full(
        &f,
        reporter(),
        live,
        &table,
        &[],
        Mode::Watch,
        Some(reread),
        recording,
    );
    let log = f.log();
    assert!(f.live_is("work"), "{log}");
    assert_eq!(
        above(),
        Some(name("spare")),
        "chosen above the ceiling: {log}"
    );
    let ceiling = reject(&name("spare"), &Why::Unfit(Unfit::AboveCeiling), 95);
    assert!(!log.contains(&ceiling), "{log}");
}
