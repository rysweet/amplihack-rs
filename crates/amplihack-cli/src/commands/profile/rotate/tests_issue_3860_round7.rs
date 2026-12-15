//! Issue #3860, review round 7 at 64fd5bafa (PR #3864), as ruled by the
//! maintainer:
//!
//! 1. Off a live login with room, a login above `--target-week-max` holds
//!    the credit move only when that move could be made in this cycle. A
//!    credit login the live login may not cross to is no such move, so the
//!    live login keeps its room.
//! 2. The stay of a live login that is itself weekly room above the ceiling
//!    (`overflow_near::keep_live`) has its own cause, not the room figures
//!    of the target rule.
//!
//! The fleet is the issue #2910 cycle fixture, as in
//! `tests_issue_3860_band.rs`, with the reporter's settings. The tests
//! assert the outcome, the live login, the login recorded as above the
//! ceiling and the kind of no-move reason. None reads wording.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target::NoMove;
use crate::commands::profile::rotate::decide::target_msg::stay_note;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, run_full, set_clock, stub,
};
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_parse::UsageWindow;
use std::cell::RefCell;

thread_local! {
    /// The login the cycle's measurement recorded as taken above the ceiling.
    static ABOVE: RefCell<Option<ProfileName>> = const { RefCell::new(None) };
    /// Why the cycle's measurement made no move.
    static WHY: RefCell<Option<NoMove>> = const { RefCell::new(None) };
}

fn recording(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = stub(ctx, snap)?;
    ABOVE.with(|a| *a.borrow_mut() = m.seen.above_ceiling.clone());
    WHY.with(|w| *w.borrow_mut() = m.seen.why.clone());
    Ok(m)
}

/// [`recording`] as a watch cycle's walk leaves it: each candidate read in
/// the walk counts as confirmed, so the freshness gate does not read it again.
fn walked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let mut m = recording(ctx, snap)?;
    let read: Vec<ProfileName> = m.others.iter().map(|(n, _)| n.clone()).collect();
    m.seen.extra.confirmed.extend(read);
    Ok(m)
}

fn above() -> Option<ProfileName> {
    ABOVE.with(|a| a.borrow().clone())
}

fn why() -> Option<NoMove> {
    WHY.with(|w| w.borrow().clone())
}

fn run_with(f: &Fleet, s: Settings, live: Probed, table: &[(&str, Probed)]) -> CycleOutcome {
    ABOVE.with(|a| *a.borrow_mut() = None);
    WHY.with(|w| *w.borrow_mut() = None);
    run_full(f, s, live, table, &[], Mode::Watch, None, recording)
}

/// The reporter's settings with an unknown plan reset counted as far, so a
/// move onto credits is not held for the `--overflow-wait` gate.
fn credit_settings() -> Settings {
    Settings {
        overflow_unknown_reset: true,
        ..reporter()
    }
}

/// `work` and `spare` in one organisation, `credits`, the only credit
/// login, in `credit_org`.
fn org_fleet(credit_org: &'static str) -> Fleet {
    let f = fleet(
        &["credits"],
        &[
            ("work", "org-a"),
            ("spare", "org-a"),
            ("credits", credit_org),
        ],
    );
    f.mark_overflow("credits");
    f
}

/// The review's readings: the live login at session 86% and week 50%,
/// `spare` at session 10% and week 99.5%, and a usable credit login.
fn band_table() -> Vec<(&'static str, Probed)> {
    vec![
        ("spare", rd(10.0, 99.5, None)),
        ("credits", rd(10.0, 10.0, None)),
    ]
}

/// Finding 1: the only credit login is in another organisation, and a live
/// login with room may not cross to it, so no credit move could be made this
/// cycle. The login above the ceiling holds nothing, and the live login keeps
/// its 14 points of session.
#[test]
fn a_credit_login_the_live_login_may_not_cross_to_holds_no_band_move() {
    let f = org_fleet("org-b");
    let out = run_with(&f, credit_settings(), rd(86.0, 50.0, None), &band_table());
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(above(), None, "{log}");
}

/// The same readings with the credit login in the live login's organisation:
/// the credit move could be made, so the login above the ceiling takes the
/// work before credits.
#[test]
fn a_credit_login_in_the_live_logins_organisation_lets_the_band_move_be_made() {
    let f = org_fleet("org-a");
    let out = run_with(&f, credit_settings(), rd(86.0, 50.0, None), &band_table());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(above(), Some(name("spare")), "{log}");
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

/// Finding 2, with the readings of the round 6 item 2 test. The first cycle
/// moves from `work`, whose Fable week is past `--week-at`, onto `spare`
/// (session 10%, week 97%). In the second, `spare` is live and weekly room
/// above the ceiling, and `work` is the only other plan login. The cycle
/// keeps `spare`. Its no-move reason is the live login's own room above the
/// ceiling, not the room figures of the target rule, and it has a stay note.
#[test]
fn the_stay_on_a_live_login_that_is_its_own_room_gives_its_cause() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let fable = || with_model_week(rd(10.0, 50.0, None), 91.0);
    let credits = || ("credits", rd(10.0, 10.0, None));
    let table = [("spare", rd(10.0, 97.0, None)), credits()];
    let out = run_with(&f, credit_settings(), fable(), &table);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    set_clock(clock() + 60);
    WHY.with(|w| *w.borrow_mut() = None);
    let table = [("work", fable()), credits()];
    let live = rd(10.0, 97.0, None);
    let s = credit_settings();
    let out = run_full(&f, s, live, &table, &[], Mode::Watch, None, walked);
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    let why = why().unwrap_or_else(|| panic!("a no-move reason: {log}"));
    assert!(
        !matches!(why, NoMove::LessRoom { .. } | NoMove::NoTarget),
        "{why:?}: {log}"
    );
    assert!(stay_note(&why, &credit_settings()).is_some(), "{why:?}");
}
