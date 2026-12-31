//! A due swap reads all candidates while the live login can run. After a
//! limit it takes the first confirmed plan login with enough session room.
//!
//! The tests run the real watch cycle through the harness of
//! `tests_issue_3728_walk.rs` (the parent module), with the flags of the
//! issue's comment: `--session-at 95 --week-at 98 --margin 3`. They assert on
//! the outcome, which login is live, read counts and the number of `wake:`
//! lines for a due swap. None compares a sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;
use crate::commands::profile::rotate::log::wake_msg::Won;

/// The `wake:` lines a due swap's walk wrote.
fn due_lines(f: &Fleet) -> usize {
    lines_with(&f.log(), "wake: swap due").len()
}

/// A limit overrides the live reading. The last candidate has the most
/// room in the swap cases but need never be read.
fn limited_walk(sessions: [f64; 3], expected: (usize, usize, usize), live: &str) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;

    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.event = true;
        f.limit("work", SPEND_LIMIT, t + 3600);
        set("work", rd(t, 20.0, 20.0));
        for (who, session) in ["aspen", "birch", "spare"].into_iter().zip(sessions) {
            set(who, rd(t, session, 30.0));
        }
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(plan_reads(), expected);
        let log = f.log();
        let lines = lines_with(&log, "wake: swap due");
        let read = expected.0 + expected.1 + expected.2;
        assert_eq!(lines.len(), 1, "{log}");
        assert!(lines[0].contains(&format!("read {read} of 3")), "{log}");
        assert_eq!(
            lines[0].contains(Won::LiveBlocked.words()),
            read < 3,
            "{log}"
        );
        assert_eq!(reads("work"), 1);
        assert!(f.live_is(live), "{}", f.log());
        if live == "work" {
            assert_eq!(outcome, CycleOutcome::Alerted, "{}", f.log());
        } else {
            assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        }
    });
}

#[test]
fn a_limit_takes_the_first_confirmed_target_at_the_margin() {
    limited_walk([92.0, 50.0, 10.0], (1, 0, 0), "aspen");
}

#[test]
fn a_limit_passes_a_confirmed_target_short_of_the_margin() {
    limited_walk([93.0, 50.0, 10.0], (1, 1, 0), "birch");
}

#[test]
fn a_limit_with_no_session_room_reads_every_candidate() {
    limited_walk([93.0, 94.0, 93.5], (1, 1, 1), "work");
}

/// No event. The live reading itself, or the evidence behind a failed
/// read, shows that work cannot continue on this login.
fn blocked_interval(set_live: impl FnOnce(&Fleet, i64)) {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set_live(&f, t);
        for who in ["aspen", "birch", "spare"] {
            set(who, rd(t, 50.0, 30.0));
        }
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert_eq!(plan_reads(), (1, 0, 0), "{}", f.log());
        assert!(f.live_is("aspen"), "{}", f.log());
        let log = f.log();
        let lines = lines_with(&log, "wake: swap due");
        assert_eq!(lines.len(), 1, "{log}");
        assert!(lines[0].contains(Won::LiveBlocked.words()), "{log}");
    });
}

#[test]
fn a_full_live_session_stops_at_the_first_confirmed_target() {
    blocked_interval(|_, t| set("work", rd(t, 100.0, 20.0)));
}

#[test]
fn a_full_live_week_stops_at_the_first_confirmed_target() {
    blocked_interval(|_, t| set("work", rd(t, 20.0, 100.0)));
}

fn failed_after_full_week(f: &Fleet, _: i64) {
    f.history("work", 60, 20, 100);
    refuse("work");
}

#[test]
fn a_failed_read_after_a_full_week_stops_at_the_first_confirmed_target() {
    blocked_interval(failed_after_full_week);
}

fn recheck_walk(first: impl FnOnce(i64)) {
    let f = fleet(&["aspen", "birch", "cedar"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        failed_after_full_week(&f, t);
        keep(&mut c, "aspen", rd(t - 60, 93.5, 30.0), t - 60);
        set("aspen", rd(t, 10.0, 30.0));
        first(t);
        set("cedar", rd(t, 50.0, 30.0));
        set("spare", rd(t, 50.0, 30.0));
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert_eq!(
            ["aspen", "birch", "cedar", "spare"].map(reads),
            [1, 1, 0, 0],
            "{}",
            f.log()
        );
        assert!(f.live_is("aspen"), "{}", f.log());
    });
}

#[test]
fn a_recheck_that_regained_room_can_settle_the_first_batch() {
    recheck_walk(|t| set("birch", rd(t, 50.0, 30.0)));
}

#[test]
fn a_recheck_can_settle_the_first_batch_even_when_the_other_read_failed() {
    recheck_walk(|_| refuse("birch"));
}

#[test]
fn a_recheck_alone_does_not_end_a_walk_while_the_live_login_can_run() {
    let f = fleet(&["aspen", "birch", "cedar"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.settings.upgrade_margin = 100;
        set("work", rd(t, 20.0, 20.0));
        keep(&mut c, "aspen", rd(t - 60, 93.5, 30.0), t - 60);
        set("aspen", rd(t, 10.0, 30.0));
        refuse("birch");
        set("cedar", rd(t, 50.0, 30.0));
        set("spare", rd(t, 50.0, 30.0));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(
            ["aspen", "birch", "cedar", "spare"].map(reads),
            [1, 1, 1, 0],
            "{}",
            f.log()
        );
    });
}

/// `aspen` refuses its read, so it gives no answer and is not counted.
fn walk_past_a_failed_read(work: f64, reads: (usize, usize, usize), counted: &str) {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, work, 20.0));
        refuse("aspen");
        set("birch", rd(t, 50.0, 30.0));
        set("spare", rd(t, 10.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert_eq!(plan_reads(), reads, "{log}");
        assert!(log.contains(&format!("wake: swap due, {counted}")), "{log}");
    });
}

#[test]
fn a_full_walk_counts_only_the_plan_reads_with_an_answer() {
    walk_past_a_failed_read(97.0, (1, 1, 1), "read 2 of 3");
}

#[test]
fn an_early_stop_counts_only_the_plan_reads_with_an_answer() {
    walk_past_a_failed_read(100.0, (1, 1, 0), "read 1 of 3");
}

#[test]
fn a_failed_gate_read_of_a_carried_login_counts_only_toward_the_plan_total() {
    refused::carried_gate_read(|_| refuse("birch"), 3);
}

/// A week at 100% for one model alone reads as `Exhausted`, yet the live
/// login can still run other models. The swap is due, and the walk reads
/// every plan login.
#[test]
fn a_full_live_model_week_alone_reads_every_candidate() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        let live = super::model_week::fable(t, 20.0, 20.0, 100.0);
        assert!(matches!(live.reading, Reading::Exhausted { .. }));
        set("work", live);
        for who in ["aspen", "birch", "spare"] {
            set(who, rd(t, 50.0, 30.0));
        }
        cycle(&mut c, t, Mode::Watch);
        assert_eq!(plan_reads(), (1, 1, 1), "{}", f.log());
        let log = f.log();
        let lines = lines_with(&log, "wake: swap due");
        assert_eq!(lines.len(), 1, "{log}");
        assert!(!lines[0].contains(Won::LiveBlocked.words()), "{log}");
    });
}

/// `aspen`, first in name order, reads 91%: below `--session-at`, so the
/// walk confirms it, and within the margin, so it has session room. `birch`
/// reads 10%. The live login is at 97%, so the swap is due. The walk reads
/// `birch` and `spare` too, each once, and the ranking takes `birch`, which
/// has the most room.
#[test]
fn a_session_threshold_alone_reads_all_and_takes_a_later_login_with_more_room() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 97.0, 20.0));
        set("aspen", rd(t, 91.0, 30.0));
        set("birch", rd(t, 10.0, 30.0));
        set("spare", rd(t, 50.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("birch"), "{}", f.log());
        assert_eq!(swaps(), vec![Reason::Threshold]);
        let each = (reads("aspen"), reads("birch"), reads("spare"));
        assert_eq!(each, (1, 1, 1), "each plan login read once");
        assert_eq!(reads("work"), 1);
        assert_eq!(due_lines(&f), 1, "{}", f.log());
    });
}

/// Every plan login is confirmed below `--session-at` but none is within
/// the margin, so none has session room. The walk reads each once, makes no
/// swap and writes the due swap's line once.
#[test]
fn a_due_swap_with_no_login_with_session_room_reads_each_once_and_stays() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 97.0, 20.0));
        set("aspen", rd(t, 93.0, 30.0));
        set("birch", rd(t, 94.0, 30.0));
        set("spare", rd(t, 93.5, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
        let each = (reads("aspen"), reads("birch"), reads("spare"));
        assert_eq!(each, (1, 1, 1), "each plan login read once");
        assert_eq!(due_lines(&f), 1, "{}", f.log());
    });
}

/// The reads each plan login has had, in name order.
fn plan_reads() -> (usize, usize, usize) {
    (reads("aspen"), reads("birch"), reads("spare"))
}

/// The second cycle of a stay with no session room does not read again a
/// plan login whose kept reading, in the session window still open, shows
/// it without room, but for one (issue #4031). The first in the walk's order
/// is read with the live login, as on every cycle, and so is the oldest kept
/// reading of the other two; the last is not read. Once the session windows
/// reset, each is read again.
#[test]
fn a_no_room_stay_does_not_reread_logins_its_kept_readings_show_without_room() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        let table = |t| {
            set("work", rd(t, 97.0, 20.0));
            set("aspen", rd(t, 93.0, 30.0));
            set("birch", rd(t, 94.0, 30.0));
            set("spare", rd(t, 93.5, 30.0));
        };
        table(t);
        assert_ne!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert_eq!(plan_reads(), (1, 1, 1), "{}", f.log());

        let before = total_reads();
        assert_ne!(cycle(&mut c, t + 30, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
        assert_eq!(reads("work"), 2, "the live login is read each cycle");
        let second = total_reads() - before;
        assert_eq!(
            second,
            3,
            "the live login, the first in order and the oldest kept: {}",
            f.log()
        );
        let log = f.log();
        assert!(log.contains("1 kept without session room"), "{log}");

        // Past the session resets the kept readings no longer stand.
        let later = t + 3601;
        table(later);
        let before = plan_reads();
        assert_ne!(cycle(&mut c, later, Mode::Watch), CycleOutcome::Swapped);
        let after = plan_reads();
        let each = (after.0 - before.0, after.1 - before.1, after.2 - before.2);
        assert_eq!(each, (1, 1, 1), "each plan login read once: {}", f.log());
    });
}

/// A stay with no session room on a swap the week alone makes due: the live
/// login is at 40% of its session and 99% of its week, so rule 2 does not
/// apply, and every plan login is at 93% or more, so rule 1 leaves none.
/// The second cycle still reads no plan login whose kept reading shows it
/// at 93% or more in the open session window, but for the oldest (issue
/// #4031): rule 1 alone bounds the walk.
#[test]
fn a_week_only_no_room_stay_does_not_reread_logins_kept_without_room() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 40.0, 99.0));
        set("aspen", rd(t, 93.0, 30.0));
        set("birch", rd(t, 94.0, 30.0));
        set("spare", rd(t, 93.5, 30.0));
        assert_ne!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert_eq!(plan_reads(), (1, 1, 1), "{}", f.log());
        assert_eq!(due_lines(&f), 1, "{}", f.log());

        let before = total_reads();
        assert_ne!(cycle(&mut c, t + 30, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(swaps().is_empty());
        let second = total_reads() - before;
        assert_eq!(
            second,
            3,
            "the live login, the first in order and the oldest kept: {}",
            f.log()
        );
        let log = f.log();
        assert!(log.contains("1 kept without session room"), "{log}");
    });
}

/// A kept reading at or above the live login's session in the open window
/// is not read again, but one below it is: the live login's session rose
/// from 60% to 97%, so `birch`, kept at 70%, may now have room, and the
/// cycle reads it and moves to it.
#[test]
fn a_kept_reading_below_the_risen_live_session_is_read_again() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        // Issue #4031: `aspen`, the oldest kept reading, is read in its turn.
        keep(&mut c, "aspen", rd(t, 93.0, 30.0), t - 30);
        keep(&mut c, "birch", rd(t, 70.0, 30.0), t);
        keep(&mut c, "spare", rd(t, 93.5, 30.0), t);
        set("work", rd(t, 97.0, 20.0));
        set("aspen", rd(t, 93.0, 30.0));
        set("birch", rd(t, 70.0, 30.0));
        set("spare", rd(t, 93.5, 30.0));
        let outcome = cycle(&mut c, t + 30, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("birch"), "{}", f.log());
        assert_eq!(reads("spare"), 0, "kept at 93.5%, no room: {}", f.log());
        assert!(reads("birch") >= 1, "{}", f.log());
    });
}

#[path = "tests_issue_4183_refused.rs"]
mod refused;
