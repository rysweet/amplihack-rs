//! Issues #3962 and #3943, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs` (its parent module): a live plan login whose
//! usage read answers HTTP 429.
//!
//! - Its last good session figure, carried to the cycle's clock at the rate
//!   of its readings, is within `--margin` of `--session-at`, or its readings
//!   give no rate and the last is older than the passive-reading age limit:
//!   the host leaves.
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

/// Issue #3965: an ending login keeps the last resort, the stay line only
/// in a cycle with no move, no blind move after reads that answered, and
/// the home-key exception near the line.
#[path = "tests_issue_3965_walk.rs"]
mod issue_3965;
/// Issue #4036: the figures carried through a run of 429s, and the room a
/// target needs when there is no rate to carry them by.
#[path = "tests_issue_4036_walk.rs"]
mod issue_4036;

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

/// Keep the same login live so the second cycle records the failed read,
/// even when a limit event would otherwise send it to another login.
fn check_live_room_after_429(limited: bool, expected: Option<serde_json::Value>) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        set("work", rd(t, 50.0, 30.0));
        set("spare", rd(t, 100.0, 100.0));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(f.live_room(), Some(true));

        refuse("work");
        if limited {
            f.limit("work", SPEND_LIMIT, t + 3600);
        }
        cycle(&mut c, t + 60, Mode::Watch);
        assert!(f.live_is("work"), "{}", f.log());
        let raw = std::fs::read(&f.e.rs.ledger).unwrap();
        let ledger: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        let last = ledger["last_cycle"].as_object().unwrap();
        assert_eq!(last.get("live_room"), expected.as_ref());
    });
}

#[test]
fn a_live_429_after_half_a_session_omits_live_room() {
    check_live_room_after_429(false, None);
}

#[test]
fn a_live_429_after_half_a_session_with_a_limit_records_no_room() {
    check_live_room_after_429(true, Some(serde_json::Value::Bool(false)));
}

#[test]
fn a_limit_overrides_a_live_reading_at_half_a_session() {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        set("work", rd(t, 50.0, 30.0));
        set("spare", rd(t, 100.0, 100.0));
        f.limit("work", SPEND_LIMIT, t + 3600);

        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Alerted);
        assert!(f.live_is("work"), "{}", f.log());
        assert_eq!(f.live_room(), Some(false));
    });
}

/// The live login last read well below the line, then a spend limit event
/// on it and a read answering 429. The first confirmed plan login has
/// room, so the cycle moves without reading the others.
#[test]
fn a_live_429_with_a_limit_event_is_left() {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        set("work", rd(t0, 20.0, 20.0));
        others_have_room(t0);
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        f.limit("work", SPEND_LIMIT, t0 + 4 * 3600);
        refuse("work");
        // The held order puts birch first. Its answer still qualifies,
        // even though the unread spare now looks better on its held figures.
        keep(&mut c, "birch", rd(t0, 5.0, 20.0), t0);
        keep(&mut c, "spare", rd(t0, 10.0, 25.0), t0);
        set("birch", rd(t0, 50.0, 30.0));
        let (outcome, got) = counted(&mut c, t0 + 60, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert_eq!(got, [1, 0, 1, 0]);
        assert!(f.live_is("birch"), "{}", f.log());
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
/// 40% twice, then answering 429, stays while that reading is within the 300
/// second age limit and is left one second past it, for a login with more
/// room than it was last seen to have (issue #4036).
#[test]
fn a_flat_rate_does_not_keep_a_live_429_past_the_age_limit() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        others_have_room(t0);
        set("work", rd(t0, 40.0, 40.0));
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
        let mut kept = rd(t - 1200, session, week);
        // The fresh read at t sees the same week end, even across a half hour.
        kept.windows.week.as_mut().unwrap().resets_at = Some(t + 3 * DAY);
        keep(c, who, kept, t - 1200);
    }
}

/// An event cycle, the live login near the line on its last reading and
/// answering 429, or with a spend limit event this cycle. `alder`'s kept reading said 0%,
/// but another host has used it since: the read before the move says 98%, so
/// the next candidate is read too, and the host moves onto that read.
fn an_event_cycle_moves_onto_the_first_target_that_reads_with_room(limited: bool) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        kept_twenty_minutes_ago(&mut c, t);
        if limited {
            f.limit("work", SPEND_LIMIT, t + 4 * 3600);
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
fn an_event_cycle_off_a_limited_login_reads_its_targets_until_one_has_room() {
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
        assert_eq!(f.live_room(), None, "unconfirmed: {log}");
    });
}

// --- Requirement C: the look-ahead and the rate ---------------------------------

/// The flags of the hosts that reported the rising cases: `--interval 30
/// --session-at 95 --week-at 98 --margin 3 --upgrade-margin 30 --hold 3600`.
fn rising_flags(c: &mut Ctx) {
    c.settings = reporter_deployed();
    c.settings.interval = 30;
    c.settings.margin = 3;
    c.settings.upgrade_margin = 30;
    c.settings.hold = 3600;
}

/// Every plan login reads `session`% at `t`.
fn others_at(t: i64, session: f64) {
    for who in &LOGINS[1..] {
        set(who, rd(t, session, 40.0));
    }
}

/// Cycles 55 seconds apart at `--interval 30`: the live login reads 60, 70,
/// 79 and 88%. The next read comes one interval plus a cycle on, 55 seconds,
/// at about 97%, so the host leaves at 88%. On 30 seconds it would reach
/// only 93%.
#[test]
fn a_rise_read_55_seconds_apart_is_left_at_88() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        rising_flags(&mut c);
        let mut t = t0;
        for session in [60.0, 70.0, 79.0] {
            others_at(t, 60.0);
            set("work", rd(t, session, 36.0));
            let outcome = cycle(&mut c, t, Mode::Watch);
            assert_eq!(outcome, CycleOutcome::Stayed, "{session}: {}", f.log());
            t += 55;
        }
        others_at(t, 60.0);
        set("work", rd(t, 88.0, 36.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
        assert_eq!(f.live_room(), Some(true), "{}", f.log());
    });
}

/// The rotator's log of the fault (cycles 56 to 61 seconds apart): the live
/// login read 59%, its reads answered 429 for about eleven minutes, then it
/// read 75%, 82% 116 seconds later and 93% 118 seconds after that. From the
/// oldest point the rate is 2.19 points a minute, 94.1% one interval ahead:
/// the host stayed. Between the two newest points it is 5.6 points a
/// minute: the host leaves at 93%. The plan logins read 70%, too little more
/// room for an upgrade at `--upgrade-margin 30`. Until the 75% read their
/// reads answer 429 too, and none has a reading that can stand for a move,
/// so there is nowhere to go; the 429s add no point.
#[test]
fn a_fast_rise_after_a_run_of_429s_is_left_at_93() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        rising_flags(&mut c);
        for who in LOGINS {
            refuse(who);
        }
        set("work", rd(t0, 59.0, 36.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        let stays = |c: &mut Ctx, t: i64, k: &str| {
            let outcome = cycle(c, t, Mode::Watch);
            assert_ne!(outcome, CycleOutcome::Swapped, "{k}: {}", f.log());
            assert!(f.live_is("work"), "{k}: {}", f.log());
        };
        refuse("work");
        let mut t = t0;
        for k in 1..=11 {
            t += if k % 2 == 0 { 61 } else { 56 };
            stays(&mut c, t, &format!("429 number {k}"));
        }
        let at75 = t0 + 697;
        let at82 = at75 + 116;
        let at93 = at82 + 118;
        for (at, session) in [(at75, 75.0), (at82, 82.0)] {
            others_at(at, 70.0);
            set("work", rd(at, session, 36.0));
            stays(&mut c, at, &format!("{session}%"));
            refuse("work");
            others_at(at + 58, 70.0);
            stays(&mut c, at + 58, &format!("the 429 after {session}%"));
        }
        others_at(at93, 70.0);
        set("work", rd(at93, 93.0, 36.0));
        let outcome = cycle(&mut c, at93, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
        assert_eq!(f.live_room(), Some(true), "{}", f.log());
    });
}

/// An idle login at 88%, read at the same figure cycle after cycle, has a
/// flat rate: the projection adds nothing, and the host stays.
#[test]
fn an_idle_login_at_88_stays() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        rising_flags(&mut c);
        for k in 0..6 {
            let t = t0 + 58 * k;
            others_at(t, 60.0);
            set("work", rd(t, 88.0, 36.0));
            let outcome = cycle(&mut c, t, Mode::Watch);
            assert_eq!(outcome, CycleOutcome::Stayed, "{k}: {}", f.log());
        }
        assert!(f.live_is("work"));
    });
}

// --- Delta review of 755d4650: findings 1 to 4 --------------------------------

/// The swaps of `outcomes`.
fn moves(outcomes: &[CycleOutcome]) -> usize {
    outcomes
        .iter()
        .filter(|o| **o == CycleOutcome::Swapped)
        .count()
}

/// Finding 1: a one-shot cycle reads all four logins with room, the live one
/// at 20%. Then every read answers 429, in cycles 60 seconds apart at
/// `--hold 3600`. Past the age limit the live login is left for the age of
/// its reading alone, and no target's reading is newer than its own: ten
/// cycles make at most one move.
#[test]
fn ten_cycles_of_429s_on_every_login_make_at_most_one_move() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        c.settings.upgrade_margin = 100;
        others_have_room(t0);
        set("work", rd(t0, 20.0, 30.0));
        assert_eq!(cycle(&mut c, t0, Mode::OneShot), CycleOutcome::Stayed);
        LOGINS.into_iter().for_each(refuse);
        let got: Vec<_> = (1..=10)
            .map(|k| cycle(&mut c, t0 + 60 * k, Mode::Watch))
            .collect();
        assert!(moves(&got) <= 1, "{got:?}: {}", f.log());
    });
}

/// Finding 1, on the fixture of
/// [`with_every_read_refused_the_most_recent_good_reading_is_taken`]: after
/// its one move, twelve more cycles 30 seconds apart with every read
/// answering 429 make no other.
#[test]
fn after_the_last_resort_move_twelve_cycles_of_429s_make_no_other() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        f.history("work", 60, 84, 40);
        for (who, age, week) in [("alder", 900, 30), ("birch", 200, 50), ("spare", 600, 40)] {
            f.model_week(who, 10.0);
            f.history(who, age, 10, week);
        }
        LOGINS.into_iter().for_each(refuse);
        let got: Vec<_> = (0..=12)
            .map(|k| cycle(&mut c, t + 30 * k, Mode::Watch))
            .collect();
        assert_eq!(moves(&got), 1, "{got:?}: {}", f.log());
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// Finding 2: at the default `--interval` of 600 seconds the last good
/// reading is a cycle old when the next read answers 429. The age limit is
/// never shorter than one cycle, so the login stays.
#[test]
fn at_the_default_interval_a_429_one_cycle_on_stays() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        c.settings.interval = 600;
        c.settings.upgrade_margin = 100;
        others_have_room(t0);
        set("work", rd(t0, 20.0, 30.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        refuse("work");
        let outcome = cycle(&mut c, t0 + 600, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

/// Finding 2: with `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS=0` the age
/// limit is one cycle: a 429 one interval on stays, and one more second
/// past the next cycle leaves.
#[test]
fn with_the_age_limit_at_0_a_429_stays_for_one_cycle() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let _g = EnvGuard::set([("AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS", "0")]);
        let mut c = watch(&f);
        c.settings.upgrade_margin = 100;
        others_have_room(t0);
        set("work", rd(t0, 40.0, 40.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        refuse("work");
        let interval = i64::try_from(c.settings.interval).unwrap();
        let outcome = cycle(&mut c, t0 + interval, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        let outcome = cycle(&mut c, t0 + 2 * interval + 1, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
    });
}

/// Finding 3: a live login the rotator has never read, whose read answers
/// 429, has no reading for a stay to rest on: it is left for a login that
/// reads with room.
#[test]
fn a_live_login_never_read_is_left_on_its_429() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        others_have_room(t0);
        refuse("work");
        let outcome = cycle(&mut c, t0, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
        assert_eq!(f.live_room(), Some(true), "{}", f.log());
    });
}

/// Finding 3: the live login read 60% in a session window that resets 200
/// seconds later, then its reads answer 429. Inside that window it stays;
/// once the window has closed its reading says nothing, and it is left.
#[test]
fn a_429_after_the_live_logins_window_closed_is_left() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        c.settings.upgrade_margin = 100;
        others_have_room(t0);
        let mut p = rd(t0, 60.0, 30.0);
        if let Some(w) = p.windows.session.as_mut() {
            w.resets_at = Some(t0 + 200);
        }
        set("work", p);
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        refuse("work");
        let outcome = cycle(&mut c, t0 + 60, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        others_have_room(t0 + 400);
        let outcome = cycle(&mut c, t0 + 400, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(!f.live_is("work"), "{}", f.log());
    });
}

/// The harness's measurement, then the clock five seconds on, as a slow walk
/// leaves it for the live step.
fn measure_then_five_seconds(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = measure(ctx, snap);
    set_clock(clock() + 5);
    m
}

/// Finding 4: after a restart the live login's one reading, 20%, is 300
/// seconds old when the cycle starts, and its read answers 429. The walk
/// reads `alder`, which has no room, and stops: the stay holds. The clock
/// then moves on five seconds before the live step. Both judge the stay at
/// the measurement's time, so the cycle stays and reads no other login.
#[test]
fn the_walk_and_the_live_step_judge_the_stay_at_the_same_instant() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.upgrade_margin = 100;
        c.measure = Some(measure_then_five_seconds);
        f.history("work", 300, 20, 40);
        for (who, week) in [("alder", 30), ("birch", 40), ("spare", 50)] {
            f.model_week(who, 10.0);
            f.history(who, 600, 10, week);
        }
        set("alder", rd(t, 98.0, 30.0));
        set("birch", rd(t, 10.0, 40.0));
        set("spare", rd(t, 10.0, 50.0));
        refuse("work");
        let (outcome, got) = counted(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(got, [1, 1, 0, 0], "{log}");
    });
}
