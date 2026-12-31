//! Issue #3977, the walk-order cases of 10:23:50Z, 11:22:06Z and 11:31:36Z, through
//! the real watch cycle and the harness of `tests_issue_3728_walk.rs` (its
//! parent module).
//!
//! The live login is a credit login with its plan week spent. Plan logins
//! whose kept reading states a window that has reset since are read first,
//! by renewal hour, then lower week and name. The walk may stop at the first one
//! its read confirms, but the decision still ranks the kept readings of the
//! logins it did not read, so the login with the most room is taken. What
//! chose the login near its session end at 10:23:50Z was the sign-in
//! lifetime preference (#3808): it kept only the login with the latest
//! known sign-in end, weeks away. A known end beyond
//! `--sign-in-end-alert-days` now ranks the same as any other such end, and
//! room decides.
//!
//! The 11:31:36Z cause is not reproduced from that cycle's logs. Its
//! replay assumes the lifetime preference, the one rule in the code that
//! fits its wake line and move; the test without sign-in ends is a guard.
//!
//! The tests assert on which login is live, the swap reason and read counts.
//! None compares a sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;
use crate::commands::profile::sign_in_end::utc;
use crate::commands::profile::tests_sign_in_end::StandIn;

/// A reading taken at `t` whose session window reset at `reset`, with the
/// week resetting in three days.
fn reset_at(t: i64, reset: i64, session: f64, week: f64) -> Probed {
    let mut p = rd(t, session, week);
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(reset);
    }
    p
}

/// The 10:23:50Z state: `alder` and `birch` had session resets listed
/// before the cycle, and their reads show 99% (passed over) and 88% (room
/// 12). `spare`'s kept reading, two minutes old, stands at session 0%, week
/// 68% (room 32).
fn state_1023(c: &mut Ctx, f: &Fleet, t: i64) {
    c.settings = reporter_deployed();
    f.mark_overflow("work");
    set("work", rd(t, 0.0, 100.0));
    keep(c, "alder", reset_at(t - 900, t - 60, 97.0, 40.0), t - 900);
    keep(c, "birch", reset_at(t - 900, t - 60, 97.0, 45.0), t - 900);
    keep(c, "spare", rd(t - 120, 0.0, 68.0), t - 120);
    set("alder", rd(t, 99.0, 40.0));
    set("birch", rd(t, 88.0, 45.0));
    set("spare", rd(t, 0.0, 68.0));
}

/// Sign-in ends for the 10:23:50Z state, `spare`'s at `spare_days`.
fn ends_1023(c: &mut Ctx, t: i64, spare_days: i64) -> StandIn {
    let s = StandIn::new();
    s.answer("live", &utc(Some(t + 30 * DAY)));
    s.answer("alder", &utc(Some(t + 20 * DAY)));
    s.answer("birch", &utc(Some(t + 20 * DAY)));
    s.answer("spare", &utc(Some(t + spare_days * DAY)));
    c.sign_in_claude = s.claude();
    s
}

/// With no sign-in ends known, the move goes to `spare`, the login with the
/// room that lasts, though the walk reads the reset logins first.
#[test]
fn a_reset_login_with_little_room_is_not_taken_over_one_with_more() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        state_1023(&mut c, &f, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("spare"), "{}", f.log());
        assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
    });
}

/// The 10:23:50Z cycle as it ran, with sign-in ends known: `birch`'s ends
/// in 20 days, `spare`'s in 5. Both are beyond the alert days, so neither
/// is a concern yet and room decides: the move goes to `spare`. Before the
/// fix the lifetime preference kept only `birch` and moved there.
#[test]
fn a_sign_in_end_weeks_away_does_not_outrank_room() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = ends_1023(&mut c, t, 5);
        state_1023(&mut c, &f, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("spare"), "{}", f.log());
    });
}

/// The preference still holds inside the alert days: with `spare`'s sign-in
/// ending in one day, the move goes to `birch`, whose sign-in lasts.
#[test]
fn a_sign_in_end_inside_the_alert_days_still_ranks_lower() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = ends_1023(&mut c, t, 1);
        state_1023(&mut c, &f, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The 11:31:36Z state, off the credit fallback: `alder` has just reset and
/// reads session 0%, week 86% (room 14). `birch`'s kept reading, 14 minutes
/// old, stands at session 23%, week 0% (room 77), and its read confirms it.
fn state_1131(c: &mut Ctx, f: &Fleet, t: i64) {
    c.settings = reporter_deployed();
    f.mark_overflow("work");
    set("work", rd(t, 0.0, 100.0));
    keep(c, "alder", reset_at(t - 3000, t - 30, 96.0, 86.0), t - 3000);
    keep(c, "birch", rd(t - 840, 23.0, 0.0), t - 840);
    keep(c, "spare", rd(t - 840, 96.0, 50.0), t - 840);
    set("alder", rd(t, 0.0, 86.0));
    set("birch", rd(t, 25.0, 0.0));
    set("spare", rd(t, 96.0, 50.0));
}

/// A guard only, not a replay: with no sign-in ends known, the 11:31:36Z
/// state already moves to `birch` on main, because the decision ranks the
/// kept readings of logins the walk did not read. The walk order alone did
/// not choose `alder` at 11:31:36Z.
#[test]
fn a_kept_reading_with_more_room_wins_over_a_reset_login_that_confirms() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        state_1131(&mut c, &f, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The 11:31:36Z replay, failing first. The cause at 11:31:36Z is not
/// reproduced from that cycle's logs: they hold no sign-in end times, and
/// the wake line said only "a rule other than the room ranking". This
/// fixture takes the one cause in the code that fits that line and the
/// move: the sign-in lifetime preference (#3808), with `alder`'s sign-in
/// ending in 20 days and `birch`'s in 5, both beyond the alert days. Before
/// the fix it kept only `alder` (room 14) and moved there; now room
/// decides and the move goes to `birch` (room 77).
#[test]
fn the_1131_cycle_takes_room_over_a_sign_in_end_weeks_away() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let s = StandIn::new();
        s.answer("live", &utc(Some(t + 30 * DAY)));
        s.answer("alder", &utc(Some(t + 20 * DAY)));
        s.answer("birch", &utc(Some(t + 5 * DAY)));
        s.answer("spare", &utc(Some(t + 20 * DAY)));
        c.sign_in_claude = s.claude();
        state_1131(&mut c, &f, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// `--sign-in-end-alert-days 0` turns off only the ALERT: the lifetime
/// preference ranks as it did before the alert-days cap, later known end
/// first. In the 10:23:50Z state with `spare`'s sign-in ending in one day
/// and `birch`'s in 20, the move goes to `birch`. Capping every end at
/// `now` made all known ends tie and sent it to `spare` by room.
#[test]
fn alert_days_zero_keeps_the_lifetime_ranking() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = ends_1023(&mut c, t, 1);
        state_1023(&mut c, &f, t);
        c.settings.sign_in_end_alert_days = 0;
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The 10:23:50Z cycle with `work` as the named credit fallback, its plan
/// week spent, so the swap is due and the cycle writes its `wake: swap due`
/// line. `spare`'s sign-in ends in one day, so the lifetime preference
/// takes `birch` (room 12) over `spare` (room 32). The line names that rule
/// instead of "a rule other than the room ranking".
#[test]
fn the_wake_line_names_the_lifetime_rule_when_it_chose() {
    use crate::commands::profile::rotate::log::wake_msg::Won;
    use crate::commands::profile::rotate::settings::CreditFallback;
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = ends_1023(&mut c, t, 1);
        c.settings = reporter_deployed();
        c.settings.credit_fallback = CreditFallback::of("work");
        set("work", rd(t, 0.0, 100.0));
        keep(
            &mut c,
            "alder",
            reset_at(t - 900, t - 60, 97.0, 40.0),
            t - 900,
        );
        keep(
            &mut c,
            "birch",
            reset_at(t - 900, t - 60, 97.0, 45.0),
            t - 900,
        );
        keep(&mut c, "spare", rd(t - 120, 0.0, 68.0), t - 120);
        set("alder", rd(t, 99.0, 40.0));
        set("birch", rd(t, 88.0, 45.0));
        set("spare", rd(t, 0.0, 68.0));
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
        let log = f.log();
        assert!(log.contains("wake: swap due"), "{log}");
        assert!(log.contains(Won::Lifetime.words()), "{log}");
        assert!(!log.contains(Won::Other.words()), "{log}");
    });
}

/// The 11:22:06Z state: `work` is live at session 90% and the swap is due.
/// `alder`'s kept reading, 164 seconds old, stands at session 39%, week
/// 61%, and its read shows 49% (room 39). `birch`'s, 274 seconds old,
/// stands at session 23%, week 0% (room 77), and its read confirms it.
fn state_1122(c: &mut Ctx, t: i64) {
    set("work", rd(t, 90.0, 20.0));
    keep(c, "alder", rd(t - 164, 39.0, 61.0), t - 164);
    keep(c, "birch", rd(t - 274, 23.0, 0.0), t - 274);
    keep(c, "spare", rd(t - 274, 96.0, 50.0), t - 274);
    set("alder", rd(t, 49.0, 61.0));
    set("birch", rd(t, 25.0, 0.0));
    set("spare", rd(t, 96.0, 50.0));
}

/// The 11:22:06Z cycle with no sign-in ends known: the move goes to
/// `birch`, the login with the most room, though its kept reading is older.
#[test]
fn the_1122_cycle_moves_to_the_login_with_the_most_room() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        state_1122(&mut c, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The 11:22:06Z cycle as it ran, with sign-in ends known: `alder`'s in 20
/// days and `birch`'s in 5, both beyond the alert days. The walk reads
/// `alder` first by its later sign-in end; room decides between them, and
/// the move goes to `birch`. Before the fix of the 10:23:50Z case the
/// lifetime preference kept only `alder` and moved there.
#[test]
fn the_1122_cycle_takes_room_over_a_sign_in_end_weeks_away() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let s = StandIn::new();
        s.answer("live", &utc(Some(t + 30 * DAY)));
        s.answer("alder", &utc(Some(t + 20 * DAY)));
        s.answer("birch", &utc(Some(t + 5 * DAY)));
        s.answer("spare", &utc(Some(t + 20 * DAY)));
        c.sign_in_claude = s.claude();
        state_1122(&mut c, t);
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The maintainer's fix for group (1) of the walk (`walk_order.rs`): plan
/// logins with a reset window and equal renewal hours are read lower week
/// first, then in name order. `alder` and `birch` both reset a
/// minute before the cycle; `alder`'s kept week is 60%, `birch`'s 10%. In
/// name order the walk read `alder` first, its read confirmed room 40, and
/// the move went there. Lower week first, `birch` is read first, its read
/// confirms room 90, and the move goes to `birch` with `alder` unread.
#[test]
fn reset_logins_are_read_lower_week_first() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        f.mark_overflow("work");
        set("work", rd(t, 0.0, 100.0));
        keep(
            &mut c,
            "alder",
            reset_at(t - 900, t - 60, 97.0, 60.0),
            t - 900,
        );
        keep(
            &mut c,
            "birch",
            reset_at(t - 900, t - 60, 97.0, 10.0),
            t - 900,
        );
        keep(&mut c, "spare", rd(t - 120, 96.0, 50.0), t - 120);
        set("alder", rd(t, 0.0, 60.0));
        set("birch", rd(t, 0.0, 10.0));
        set("spare", rd(t, 96.0, 50.0));
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("birch"), "{}", f.log());
        assert_eq!(reads("birch"), 1, "{}", f.log());
        assert_eq!(reads("alder"), 0, "read after the confirmed lower week");
    });
}

/// The first plan login falls short of the session margin. That stay
/// makes the walk due, even though the eventual move is overflow-out.
#[test]
fn a_working_credit_login_with_a_full_week_keeps_the_due_walk() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        f.mark_overflow("work");
        set("work", rd(t, 20.0, 100.0));
        set("aspen", rd(t, 93.0, 30.0));
        set("birch", rd(t, 50.0, 30.0));
        set("spare", rd(t, 10.0, 10.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(
            (reads("aspen"), reads("birch"), reads("spare")),
            (1, 1, 1),
            "{}",
            f.log()
        );
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("spare"), "{}", f.log());
        assert_eq!(swaps(), vec![Reason::OverflowOut]);
    });
}
