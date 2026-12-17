//! Issues #3962 and #3943, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs` (its parent module): a live plan login whose
//! usage read answers HTTP 429.
//!
//! - Its last good session figure, carried to the cycle's clock at the rate
//!   of its readings, is within `--margin` of `--session-at`, or that reading
//!   is older than the passive-reading age limit: the host leaves.
//! - Neither: the host stays, the 429 is not counted as a failed read, and
//!   the cycle reads no plan login after the first.
//! - The host leaves onto a target read in the cycle, reading each candidate
//!   once until one has room. Only when no candidate's read answers does it
//!   take the most recent good reading, unconfirmed.
//!
//! The tests assert on read counts, the outcome, which login is live, the
//! room the ledger records and the failed live read count. None compares a
//! sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, reporter_deployed,
};

const LOGINS: [&str; 4] = ["work", "alder", "birch", "spare"];

/// Runs one cycle and gives its outcome with how often it read each of
/// [`LOGINS`].
fn counted(c: &mut Ctx, t: i64, mode: Mode) -> (CycleOutcome, [usize; 4]) {
    let before = LOGINS.map(reads);
    let outcome = cycle(c, t, mode);
    let mut got = LOGINS.map(reads);
    got.iter_mut().zip(before).for_each(|(g, b)| *g -= b);
    (outcome, got)
}

/// Every login but the live one has room, on readings taken at `t`.
fn others_have_room(t: i64) {
    for who in &LOGINS[1..] {
        set(who, rd(t, 10.0, 30.0));
    }
}

/// The live login read two points under `--session-at`, then its read
/// answers 429. The walk reads each plan login once, the target it read is
/// confirmed by that read, and the ledger records its room.
#[test]
fn a_live_429_near_the_line_leaves_for_a_login_the_walk_read() {
    for (label, settings) in BOTH {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            c.settings = settings();
            // No upgrade moves the live login while it reads.
            c.settings.upgrade_margin = 100;
            others_have_room(t0);
            set("work", rd(t0, f64::from(c.settings.session_at) - 2.0, 40.0));
            assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
            refuse("work");
            let (outcome, got) = counted(&mut c, t0 + 60, Mode::Watch);
            let log = f.log();
            assert_eq!(outcome, CycleOutcome::Swapped, "{label}: {log}");
            assert!(!f.live_is("work"), "{label}: {log}");
            assert_eq!(got, [1; 4], "{label}: each read once: {log}");
            assert_eq!(f.live_room(), Some(true), "{label}: {log}");
        });
    }
}

/// The run #3962 reports, at the hosts' flags (95, margin 3, interval 30).
/// The live login rises 0.6 points a cycle to 87%, then every read of it
/// answers 429. Carried to the clock, its figure is 91.8% on the eighth 429
/// and 92.4% on the ninth, the first within the margin: the host leaves
/// then. The stays before it read the live login and one plan login.
#[test]
fn a_run_of_live_429s_is_left_when_the_projected_figure_nears_the_line() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.settings.interval = 30;
        c.settings.upgrade_margin = 100;
        others_have_room(t0);
        let mut t = t0;
        for session in [85.2, 85.8, 86.4, 87.0] {
            set("work", rd(t0, session, 40.0));
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            t += 30;
        }
        refuse("work");
        let mut left = None;
        for k in 1..=30 {
            let (outcome, got) = counted(&mut c, t, Mode::Watch);
            t += 30;
            if outcome == CycleOutcome::Swapped {
                left = Some((k, got));
                break;
            }
            assert!(f.live_is("work"), "429 number {k}: {}", f.log());
            assert_eq!(got.iter().sum::<usize>(), 2, "429 number {k}: {got:?}");
        }
        assert_eq!(left, Some((9, [1; 4])), "{}", f.log());
        assert_eq!(f.live_room(), Some(true));
        assert_eq!(c.failed_live, 0, "a 429 is not counted");
    });
}

/// A rotator started while the live login answers 429 holds one reading of
/// it, 40% from the usage history, and no rate. A stay rests on that reading
/// up to and at 300 seconds, the default age limit; one second later the
/// host leaves.
#[test]
fn a_rotator_restarted_into_429s_stays_only_while_the_one_reading_is_recent() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        f.history("work", 270, 40, 40);
        others_have_room(t0);
        refuse("work");
        for age in [270, 300] {
            let (outcome, got) = counted(&mut c, t0 + age - 270, Mode::Watch);
            assert_ne!(outcome, CycleOutcome::Swapped, "{age}: {}", f.log());
            assert!(f.live_is("work"), "{age}: {}", f.log());
            assert_eq!(got.iter().sum::<usize>(), 2, "{age}: {got:?}");
        }
        let (outcome, got) = counted(&mut c, t0 + 31, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
        assert_eq!(got, [1; 4], "each read once");
        assert_eq!(f.live_room(), Some(true));
    });
}

/// The live login read at 20%, then 429. The cycle reads `alder` with the
/// live login and finds it at 96%, above `--session-at`. No plan login's
/// reading can change the stay, so `birch` and `spare` are not read, and the
/// swap does not count as due.
#[test]
fn a_live_429_well_below_the_line_stays_and_reads_no_further_login() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        set("work", rd(t0, 20.0, 20.0));
        others_have_room(t0);
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        let failed = c.failed_live;
        refuse("work");
        set("alder", rd(t0 + 60, 96.0, 30.0));
        let (outcome, got) = counted(&mut c, t0 + 60, Mode::Watch);
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(c.failed_live, failed, "a 429 is not counted");
        assert_eq!(got, [1, 1, 0, 0], "{log}");
        assert_eq!(judged().last().map(|j| j.1), Some(false), "not due");
    });
}

/// The live login last read well below the line, under a recorded limit
/// block, then 429: it cannot run, so the walk reads every plan login and
/// the host leaves.
#[test]
fn a_live_429_under_a_recorded_block_is_left() {
    use crate::commands::profile::rotate::ledger::SPEND_LIMIT;
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        set("work", rd(t0, 20.0, 20.0));
        others_have_room(t0);
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        f.block("work", SPEND_LIMIT, t0 + 4 * 3600);
        refuse("work");
        let (outcome, got) = counted(&mut c, t0 + 60, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert_eq!(got, [1; 4], "{}", f.log());
    });
}

/// A one-shot cycle reads every login once before it decides. With the live
/// login's last reading near the line and its read answering 429, the target
/// is confirmed by that read: none is made again, and its room is recorded.
#[test]
fn a_one_shot_leave_takes_the_target_it_read_as_confirmed() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        f.history("work", 60, 84, 40);
        others_have_room(t0);
        refuse("work");
        let (outcome, got) = counted(&mut c, t0, Mode::OneShot);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert_eq!(got, [1; 4], "each read once: {}", f.log());
        assert_eq!(f.live_room(), Some(true), "{}", f.log());
    });
}

/// A low, flat rate says nothing about the minutes since: a login read at
/// 20% twice, then answering 429, stays while that reading is within the 300
/// second age limit and is left one second past it.
#[test]
fn a_flat_rate_does_not_keep_a_live_429_past_the_age_limit() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        others_have_room(t0);
        set("work", rd(t0, 20.0, 20.0));
        for t in [t0, t0 + 60] {
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        }
        refuse("work");
        let last = t0 + 60;
        assert_ne!(
            cycle(&mut c, last + 300, Mode::Watch),
            CycleOutcome::Swapped
        );
        assert!(f.live_is("work"), "{}", f.log());
        let outcome = cycle(&mut c, last + 301, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
    });
}

/// The kept readings of the three plan logins, in the order the decision
/// ranks them (the lower week first): `alder` at 0% read 20 minutes before
/// `t`, then `birch` and `spare`. With `--interval` 1800 an event cycle
/// decides on them without a read.
fn kept_twenty_minutes_ago(c: &mut Ctx, t: i64) {
    c.settings.interval = 1800;
    for (who, session, week) in [
        ("alder", 0.0, 30.0),
        ("birch", 10.0, 40.0),
        ("spare", 10.0, 50.0),
    ] {
        keep(c, who, rd(t - 1200, session, week), t - 1200);
    }
}

/// An event cycle, the live login near the line on its last reading and
/// answering 429, or under a recorded block. `alder`'s kept reading said 0%,
/// but another host has used it since: the read before the move says 98%, so
/// the next candidate is read too, and the host moves onto that read.
fn an_event_cycle_moves_onto_the_first_target_that_reads_with_room(blocked: bool) {
    use crate::commands::profile::rotate::ledger::SPEND_LIMIT;
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.call_check = Some(end::call_blocked_live);
        kept_twenty_minutes_ago(&mut c, t);
        if blocked {
            f.block("work", SPEND_LIMIT, t + 4 * 3600);
            set("work", rd(t, 20.0, 20.0));
        } else {
            f.history("work", 60, 84, 40);
            refuse("work");
        }
        set("alder", rd(t, 98.0, 30.0));
        set("birch", rd(t, 10.0, 40.0));
        set("spare", rd(t, 10.0, 50.0));
        c.event = true;
        let (outcome, got) = counted(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(got, [1, 1, 1, 0], "{log}");
        assert_eq!(f.live_room(), Some(true), "{log}");
    });
}

#[test]
fn an_event_cycle_off_a_live_429_reads_its_targets_until_one_has_room() {
    an_event_cycle_moves_onto_the_first_target_that_reads_with_room(false);
}

#[test]
fn an_event_cycle_off_a_blocked_login_reads_its_targets_until_one_has_room() {
    an_event_cycle_moves_onto_the_first_target_that_reads_with_room(true);
}

/// Every candidate's read answers 429. As the last resort the host moves,
/// unconfirmed, onto the candidate with the most recent good reading, not
/// the one the decision ranks first.
#[test]
fn with_every_read_refused_the_most_recent_good_reading_is_taken() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        f.history("work", 60, 84, 40);
        for (who, age, week) in [("alder", 900, 30), ("birch", 200, 50), ("spare", 600, 40)] {
            f.model_week(who, 10.0);
            f.history(who, age, 10, week);
        }
        LOGINS.into_iter().for_each(refuse);
        let (outcome, got) = counted(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        assert_eq!(f.live_room(), Some(false), "unconfirmed: {log}");
    });
}
