//! Issue #3799: a live plan login spent only on a per-model week. With the
//! model named by `--overflow-ignores-model-week`, that week makes no swap
//! due. Without it, a swap made for the week never moves onto a login whose
//! same model week is at or above `--week-at`. A live login at its session
//! line swaps as before, with or without the flag.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module): stand-in readers, a
//! private HOME and a stand-in ledger. They assert on the outcome, which
//! login is live, the reads made and the ledger.

use super::*;
use crate::commands::profile::rotate::settings::{ModelSet, Settings};
use crate::commands::profile::usage_parse::UsageWindow;

/// A watch with the flags of the issue and no hold or margin; `named` sets
/// `--overflow-ignores-model-week fable`.
fn watch_3799(f: &Fleet, named: bool) -> Ctx {
    let mut c = watch(f);
    c.settings = Settings {
        session_at: 95,
        week_at: 98,
        target_week_max: 99,
        overflow_wait: 0,
        hold: 0,
        margin: 0,
        ..reporter()
    };
    if named {
        c.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
    }
    c
}

/// [`rd`] with a Fable week at `fable` percent.
pub(super) fn fable(t: i64, session: f64, week: f64, fable: f64) -> Probed {
    let mut p = rd(t, session, week);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: fable,
        resets_at: Some(t + 2 * DAY),
        resets_text: None,
        observed_at: None,
    }];
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
}

/// The stand-in ledger records no swap.
fn no_swap_entry(f: &Fleet) -> bool {
    f.e.rs.load_ledger().unwrap().unwrap().swapped_at.is_none()
}

/// The live login of the issue, at session 8% with its Fable week spent, and
/// `aspen`, read first, with room for Fable but less session room than the
/// live login. With the flag no swap is due, so the walk stops at `aspen`
/// and reads none of the logins whose Fable week is spent.
#[test]
fn a_named_model_week_alone_makes_no_swap_due() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch_3799(&f, true);
        set("work", fable(t, 8.0, 23.0, 100.0));
        set("aspen", fable(t, 60.0, 20.0, 40.0));
        set("birch", fable(t, 0.0, 20.0, 100.0));
        set("spare", fable(t, 0.0, 20.0, 100.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
        assert!(no_swap_entry(&f));
        assert_eq!(reads("aspen"), 1);
        assert_eq!((reads("birch"), reads("spare")), (0, 0), "{}", f.log());
        assert!(calls().is_empty());
        // The decision judged the live plan login, and so did the walk.
        assert_eq!(judged(), vec![(true, false)], "{}", f.log());
    });
}

/// Without the flag the Fable week still makes the swap due, but no login
/// whose Fable week is at or above `--week-at` is a target for it, even one
/// below `--target-week-max`.
#[test]
fn without_the_flag_a_model_week_swap_never_moves_onto_the_same_spent_week() {
    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        let mut c = watch_3799(&f, false);
        set("work", fable(t, 8.0, 23.0, 100.0));
        set("aspen", fable(t, 0.0, 20.0, 98.5));
        set("spare", fable(t, 0.0, 20.0, 100.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
        assert!(no_swap_entry(&f));
    });
}

/// A live login at its session or all-models week line swaps as before,
/// with or without the flag.
#[test]
fn a_live_login_at_its_session_or_week_line_swaps_as_before() {
    for (named, session, week) in [(false, 100.0, 23.0), (true, 100.0, 23.0), (true, 8.0, 98.0)] {
        let f = fleet(&["aspen"], &[]);
        private_run(&f, |t| {
            let mut c = watch_3799(&f, named);
            set("work", fable(t, session, week, 100.0));
            set("aspen", fable(t, 0.0, 20.0, 40.0));
            set("spare", fable(t, 0.0, 20.0, 100.0));
            let outcome = cycle(&mut c, t, Mode::Watch);
            assert_eq!(outcome, CycleOutcome::Swapped, "named {named}: {}", f.log());
            assert!(f.live_is("aspen"));
            assert!(!no_swap_entry(&f));
        });
    }
}

/// A live login no profile owns is decided on with no profile's name
/// (`Snap::measured_live` is `None`), so the decision does not judge its
/// per-model weeks away: its named Fable week still needs a swap. The walk's
/// due test takes the decision's own answer (`Seen::live_judged`) rather
/// than a copy of the rule, so it counts that swap due too, even where the
/// decision is a stay; a copy that judged every live login with no credit
/// login or limit event would count it not due and stop reading.
///
/// Here the decision moves at once (a week-due swap gives no rule-2 bound,
/// so `aspen` has session room), and the walk reads every plan login, as
/// due swaps do (#1906). An excluded live login is never read, so it has no
/// per-model week to judge.
#[test]
fn an_unowned_live_login_with_a_named_model_week_is_judged_as_the_decision_judges_it() {
    use crate::commands::profile::rotate::identify::LiveId;
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut l = f.e.rs.load_ledger().unwrap().unwrap();
        l.live = None;
        f.e.rs.save_ledger(&l).unwrap();
        let stranger =
            r#"{"oauthAccount":{"accountUuid":"u-new","emailAddress":"new@example.com"}}"#;
        std::fs::write(f.e.home.join(".claude.json"), stranger).unwrap();
        let mut c = watch_3799(&f, true);
        let snap = snapshot(&c, &State::new(c.store.root()).unwrap()).unwrap();
        assert_eq!(snap.live, LiveId::Adopt, "no profile owns the live login");
        set(UNOWNED, fable(t, 8.0, 23.0, 98.5));
        set("aspen", fable(t, 60.0, 20.0, 40.0));
        set("birch", fable(t, 0.0, 20.0, 40.0));
        set("spare", fable(t, 0.0, 20.0, 100.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert_eq!(judged(), vec![(false, true)], "{log}");
        assert_eq!(reads(UNOWNED), 1, "{log}");
        assert_eq!((reads("aspen"), reads("birch")), (1, 1), "{log}");
        assert!(f.live_is("birch"), "{log}");
    });
}
