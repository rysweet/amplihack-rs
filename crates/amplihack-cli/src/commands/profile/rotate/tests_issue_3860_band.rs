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
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, fleet, name, reporter, run_full, stub, unread,
};
use crate::commands::profile::rotate::fresh;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::usage_parse::UsageWindow;
use std::cell::RefCell;

thread_local! {
    /// The login the cycle's measurement recorded as taken above the ceiling.
    static ABOVE: RefCell<Option<ProfileName>> = const { RefCell::new(None) };
    /// Whether the cycle's first decision was a due swap (`fresh::due`).
    static DUE: RefCell<Option<bool>> = const { RefCell::new(None) };
}

fn recording(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    ABOVE.with(|a| *a.borrow_mut() = m.seen.above_ceiling.clone());
    DUE.with(|d| {
        d.borrow_mut().get_or_insert(fresh::due(&m));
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
