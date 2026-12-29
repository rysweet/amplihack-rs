//! Issue #3965, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs`, with the helpers of `tests_issue_3962_walk.rs`
//! (the parent module).
//!
//! - Part 1: a live login whose sign-in ends within the margin is not kept by
//!   the stay for the age of its reading. It keeps the last-resort move.
//! - Part 2: the `stay:` line of that rule is written only in a cycle that
//!   ends with no move.
//! - Part 3: when a candidate's read answered in the cycle, no unconfirmed
//!   move is made onto a candidate whose read failed. With no credit login
//!   the cycle stays. With one named, the credit fallback is taken: by the
//!   maintainer's ruling on #3967, the refused candidate's read failed in the
//!   cycle, so its unknown room does not keep the fallback out. The control
//!   shows the same cycle taking the fallback when that candidate's read
//!   answers with no room. While the live login can run, #3867's rule
//!   stands and the fallback is not taken. The API key is never read, so it
//!   is no read that answered.
//! - Part 4: the home key does not keep a login whose sign-in ends within the
//!   margin on its near-the-line swap after a 429.
//!
//! The tests assert the outcome, which login is live, the read counts, the
//! swap reason, the room the ledger records and, in part 3, what the credit
//! fallback's rules decided (`Ctx::fallbacks`). Only parts 2 and 3 look at
//! the log: part 2 for whether a `stay:` line was written at all, and part 3
//! for the one swap line, onto the fallback with its reason.

use super::*;
use crate::commands::profile::rotate::fresh_msg::aged_stay;
use crate::commands::profile::rotate::settings::CreditFallback;
use crate::commands::profile::rotate::settings::credit_fallback_hook::Outcome;
use crate::commands::profile::sign_in_end::utc;
use crate::commands::profile::tests_sign_in_end::StandIn;

const DAY: i64 = 86_400;

/// How often a part 3 cycle reads `elm`, the credit fallback: once, as the
/// oldest kept reading (issue #4031), and not at all in a cycle with a limit
/// event on the live login (issue #4045). Its figures are full, so it is never
/// a target the gate reads. The fallback's rules take it whatever its reading
/// shows.
const ELM_READS: usize = 1;

thread_local! {
    /// The snapshot of the last measurement, to decide again on it.
    static SNAP: RefCell<Option<Snap>> = const { RefCell::new(None) };
}

/// The harness's measurement, with its snapshot kept in [`SNAP`].
fn measure_kept(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    SNAP.with(|s| *s.borrow_mut() = Some(snap.clone()));
    measure(ctx, snap)
}

/// The messages of the log lines written after the first `from` bytes of
/// the log, each without its time.
fn written_since(f: &Fleet, from: usize) -> Vec<String> {
    let log = f.log();
    let tail = log.get(from..).unwrap_or_default();
    let message = |l: &str| l.split_once(' ').map_or(l, |(_, m)| m).to_string();
    tail.lines().map(message).collect()
}

/// A stand-in `claude` that reports the live login's sign-in end at `end`
/// and every other login's twenty days after `t`.
fn sign_in_ends(c: &mut Ctx, end: i64, t: i64) -> StandIn {
    let s = StandIn::new();
    s.answer("live", &utc(Some(end)));
    for who in &LOGINS[1..] {
        s.answer(who, &utc(Some(t + 20 * DAY)));
    }
    c.sign_in_claude = s.claude();
    s
}

/// The fixture of `after_the_last_resort_move_twelve_cycles_of_429s_make_no_other`
/// with the live login's last good reading 400 seconds old at 20%, past the
/// age limit, and every candidate's older: `birch`'s, 500 seconds old, is
/// the most recent. Every read answers 429.
fn every_reading_older_than_the_live_logins(f: &Fleet) {
    f.history("work", 400, 20, 40);
    for (who, age, week) in [("alder", 900, 30), ("birch", 500, 50), ("spare", 600, 40)] {
        f.model_week(who, 10.0);
        f.history(who, age, 10, week);
    }
    LOGINS.into_iter().for_each(refuse);
}

// --- Part 1: a login whose sign-in is ending keeps the last resort ----------------

/// Part 1. With the live login's sign-in ending at `end` seconds from the
/// cycle, within the margin, the first cycle moves onto `birch`, the
/// candidate with the most recent good reading, unconfirmed. Each login is
/// read once.
fn an_ending_login_keeps_the_last_resort(end: i64) {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = sign_in_ends(&mut c, t + end, t);
        every_reading_older_than_the_live_logins(&f);
        let (outcome, got) = counted(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(f.live_room(), Some(false), "unconfirmed: {log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
    });
}

#[test]
fn a_login_whose_sign_in_ends_in_ten_minutes_is_not_kept_for_the_age_of_its_reading() {
    an_ending_login_keeps_the_last_resort(600);
}

#[test]
fn a_login_whose_sign_in_ended_ten_minutes_ago_is_not_kept_for_the_age_of_its_reading() {
    an_ending_login_keeps_the_last_resort(-600);
}

// --- Part 2: the stay line only in a cycle that ends with no move -----------------

/// Part 2. `work` read at 50%, then 400 seconds later its read answers 429:
/// it is left for the age of its reading. `alder`, ranked first on an older
/// last good reading, is refused, so it is held back. `birch` is read by
/// the walk with room, and the host moves onto it, confirmed. The cycle
/// writes no `stay:` line.
#[test]
fn a_cycle_that_moves_after_holding_a_candidate_back_writes_no_stay_line() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        c.settings.upgrade_margin = 100;
        f.model_week("alder", 10.0);
        f.history("alder", 600, 0, 10);
        refuse("alder");
        set("work", rd(t0, 50.0, 30.0));
        set("birch", rd(t0, 10.0, 40.0));
        set("spare", rd(t0, 10.0, 50.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        refuse("work");
        let t = t0 + 400;
        set("birch", rd(t, 10.0, 40.0));
        set("spare", rd(t, 10.0, 50.0));
        let from = f.log().len();
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(f.live_room(), Some(true), "confirmed: {log}");
        let written = written_since(&f, from);
        let stays: Vec<_> = written.iter().filter(|l| l.starts_with("stay:")).collect();
        assert!(stays.is_empty(), "{stays:?}: {log}");
    });
}

/// Part 2, the control. With no candidate's last good reading newer than
/// the live login's and every read refused, the cycle ends with no move and
/// writes the stay line.
#[test]
fn a_cycle_that_holds_every_candidate_back_and_stays_writes_the_stay_line() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        every_reading_older_than_the_live_logins(&f);
        let from = f.log().len();
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        let want = aged_stay(&name("work"), 400);
        assert!(written_since(&f, from).contains(&want), "{want}: {log}");
    });
}

// --- Part 3: no blind move when another candidate's read answered -----------------

/// The fixture of
/// `an_event_cycle_moves_onto_the_first_target_that_reads_with_room(true)`:
/// an event cycle off a live login with a spend limit event this cycle. `alder`'s kept
/// reading said 0% twenty minutes ago; its read now answers 429, or with
/// `alder_answers` it answers at 98%. `birch` and `spare` answer at 98%.
/// With `credit`, `elm` is a plan login whose kept and read figures are full,
/// named as the credit fallback. Runs the cycle at `t` and hands `check` the
/// fleet, the context (for [`Ctx::fallbacks`] and later cycles), `t`, the
/// outcome and the reads of [`LOGINS`]. At 708409265 the refused case moved onto `alder`, with or
/// without `elm`. At 82fcc209f, with `elm`, it stayed on `work`.
fn limited_event_cycle(
    credit: bool,
    alder_answers: bool,
    check: impl FnOnce(&Fleet, &mut Ctx, i64, CycleOutcome, [usize; 4]),
) {
    part3_cycle(credit, alder_answers, true, check);
}

/// [`limited_event_cycle`], with a spend limit event on `work` when
/// `limited`. When not, `work` can run, with no event and its read answering at 90% of its
/// session, past `--session-at` (85) with room left, and the cycle is an
/// interval cycle, which reads every plan login but `elm` once.
fn part3_cycle(
    credit: bool,
    alder_answers: bool,
    limited: bool,
    check: impl FnOnce(&Fleet, &mut Ctx, i64, CycleOutcome, [usize; 4]),
) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    let plan: &[&str] = if credit {
        &["alder", "birch", "elm"]
    } else {
        &["alder", "birch"]
    };
    let f = fleet(plan, &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        kept_twenty_minutes_ago(&mut c, t);
        f.model_week("alder", 10.0);
        if credit {
            c.settings.credit_fallback = CreditFallback::of("elm");
            keep(&mut c, "elm", rd(t - 1200, 100.0, 100.0), t - 1200);
            set("elm", rd(t, 100.0, 100.0));
        }
        if limited {
            f.limit("work", SPEND_LIMIT, t + 4 * 3600);
            set("work", rd(t, 20.0, 20.0));
        } else {
            set("work", rd(t, 90.0, 20.0));
        }
        if alder_answers {
            set("alder", rd(t, 98.0, 30.0));
        } else {
            refuse("alder");
        }
        set("birch", rd(t, 98.0, 40.0));
        set("spare", rd(t, 98.0, 50.0));
        c.event = limited;
        let (outcome, got) = counted(&mut c, t, Mode::Watch);
        check(&f, &mut c, t, outcome, got);
    });
}

/// What the credit fallback's rules gave on the cycle's last decision.
fn fallback_of(c: &Ctx) -> &Outcome {
    assert_eq!(c.fallbacks.len(), 1, "one decided cycle");
    &c.fallbacks[0]
}

/// Part 3. `birch`'s and `spare`'s reads answered, so no move is made onto
/// `alder` on its old reading, and with no credit fallback named the host
/// stays. Each login is read once.
#[test]
fn after_other_reads_answered_a_refused_candidate_is_not_moved_onto_and_the_host_stays() {
    limited_event_cycle(false, false, |f, c, _, outcome, got| {
        let log = f.log();
        assert!(!f.live_is("alder"), "no move onto alder: {log}");
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        let fb = fallback_of(c);
        assert_eq!(fb, &Outcome::default(), "no fallback named: {log}");
    });
}

/// The swap lines the cycle wrote, each without its time.
fn swap_lines(f: &Fleet) -> Vec<String> {
    let written = written_since(f, 0).into_iter();
    written.filter(|l| l.starts_with("swap ")).collect()
}

/// The reason a swap line gives, without any note after it.
fn reason_of(line: &str) -> Option<&str> {
    line.split(" reason=").nth(1)?.split(';').next()
}

/// Part 3 with `elm` named as the credit fallback. No move is made onto
/// `alder`, and the credit fallback is taken. `work` has a spend limit event,
/// so it cannot run. `birch`'s and `spare`'s reads answered with no room, and
/// `alder`, the only plan login whose room is unknown, is unknown because
/// its own read was refused in this cycle. By the maintainer's ruling on
/// #3967 a read that failed is no evidence of room, so it does not keep the
/// fallback out: the host moves onto `elm` on credits, and the one swap line
/// is the fallback's. Only `alder`'s refused read tells this cycle from
/// [`when_every_plan_read_answers_with_no_room_the_named_credit_fallback_is_taken`].
#[test]
fn after_other_reads_answered_a_refused_candidate_leaves_the_named_credit_fallback_to_be_taken() {
    limited_event_cycle(true, false, |f, c, _, outcome, got| {
        let log = f.log();
        assert!(!f.live_is("alder"), "no move onto alder: {log}");
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("elm"), "{log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        assert_eq!(reads("elm"), 0, "elm: {log}");
        let fb = fallback_of(c);
        let onto_elm = Decision::Swap {
            to: name("elm"),
            reason: Reason::CreditFallback,
        };
        assert_eq!(fb.decided, Some(onto_elm), "{fb:?}");
        assert!(fb.on_credit, "on credits: {fb:?}");
        let swaps = swap_lines(f);
        let onto = |l: &String| l.starts_with("swap work->elm ");
        // Issue #4151: after a limit event the line names the event.
        let event = Some("limit-event");
        let ok = swaps.len() == 1 && onto(&swaps[0]) && reason_of(&swaps[0]) == event;
        assert!(ok, "{swaps:?}: {log}");
    });
}

/// Part 3 with `elm` named and `work` able to run: past `--session-at` at
/// 90% of its session, with no limit event. `alder`'s read is refused and
/// `birch`'s and `spare`'s answer with no room, as in
/// [`after_other_reads_answered_a_refused_candidate_leaves_the_named_credit_fallback_to_be_taken`].
/// A read that failed in the cycle stops keeping the fallback out only while
/// the live login has no room now (the maintainer's rulings on #3967); while
/// it can run, #3867's rule stands. The fallback is not taken, no move is
/// made onto `alder`, and the host stays on `work`.
#[test]
fn while_the_live_login_can_run_a_refused_candidate_leaves_the_credit_fallback_untaken() {
    part3_cycle(true, false, false, |f, c, _, outcome, got| {
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        assert_eq!(reads("elm"), ELM_READS, "elm: {log}");
        let fb = fallback_of(c);
        assert!(!fb.on_credit, "not on credits: {fb:?}");
        let line = "credit fallback elm not taken: the live login still has room";
        assert_eq!(fb.line.as_deref(), Some(line), "{fb:?}: {log}");
        assert!(swap_lines(f).is_empty(), "no swap: {log}");
    });
}

/// Part 3, the control of the credit case: the same cycle with `alder`'s
/// read answering at 98%. Every read answered, so no move was noted, and
/// every plan login's room is known to be none, so the credit fallback's
/// rules take `elm` and the host moves onto it on credits.
#[test]
fn when_every_plan_read_answers_with_no_room_the_named_credit_fallback_is_taken() {
    limited_event_cycle(true, true, |f, c, _, outcome, got| {
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("elm"), "{log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        assert_eq!(reads("elm"), 0, "elm: {log}");
        let fb = fallback_of(c);
        let onto_elm = Decision::Swap {
            to: name("elm"),
            reason: Reason::CreditFallback,
        };
        assert_eq!(fb.decided, Some(onto_elm), "{fb:?}");
        assert!(fb.on_credit, "on credits: {fb:?}");
    });
}

/// Part 3 with the API-key profile: the fixture of
/// `with_every_read_refused_the_most_recent_good_reading_is_taken` with the
/// key added. The key is never read, so it is no read that answered, and
/// with every plan read refused the cycle still makes its last-resort move
/// onto `birch`, unconfirmed. No move onto the key is decided while the plan
/// logins' room is unknown (#3538).
#[test]
fn the_api_key_is_never_read_so_it_leaves_the_last_resort_in_place() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        api_key(&f, &mut c);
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
        assert_eq!(f.live_room(), Some(false), "unconfirmed: {log}");
        assert_eq!(got, [1; 4], "each read once: {log}");
        assert_eq!(reads(KEY), 0, "the key is never read: {log}");
        assert_eq!(key_moves(), 0, "no move onto the key: {log}");
    });
}

// --- Part 4: the home-key exception on the near-the-line swap ---------------------

/// Writes a `primaryApiKey` beside the live login's account in the private
/// home's `.claude.json`, mode 0600.
fn home_key(f: &Fleet) {
    use crate::commands::profile::rotate::tests_swap::private;
    let body = serde_json::json!({
        "oauthAccount": {"accountUuid": "u-work", "emailAddress": "work@example.com"},
        "primaryApiKey": "SECRET-KEY-HOME"
    });
    private(&f.e.home.join(".claude.json"), &body.to_string());
}

/// Part 4, on the fixture of `a_live_429_near_the_line_leaves_for_a_login_the_walk_read`
/// with a home key. The live login's sign-in ends at `end` seconds after
/// the cycle of its 429, with a margin of 600 seconds, so the first cycle is
/// outside it. Within the margin the swap goes ahead onto the login the walk
/// read; twenty days out the home key keeps the host on `work`. The
/// measurement decides the sign-in end move and the live step decides again
/// on its outlook (`reason=projected`), so the reason is read by deciding
/// again on the cycle's snapshot and outlook, as
/// `tests_issue_3702_target.rs` does.
fn near_the_line_with_a_home_key(end: i64) {
    for (label, settings) in BOTH {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f);
            c.measure = Some(measure_kept);
            c.settings = settings();
            c.settings.upgrade_margin = 100;
            c.settings.sign_in_end_margin = 600;
            home_key(&f);
            let t = t0 + 60;
            let _s = sign_in_ends(&mut c, t + end, t0);
            others_have_room(t0);
            set("work", rd(t0, f64::from(c.settings.session_at) - 2.0, 40.0));
            assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
            refuse("work");
            let (outcome, got) = counted(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(
                crate::commands::profile::rotate::key_check::reachable(&f.e.home).is_ok(),
                "{label}: the home key is there"
            );
            if end <= 600 {
                assert_eq!(outcome, CycleOutcome::Swapped, "{label}: {log}");
                assert!(!f.live_is("work"), "{label}: {log}");
                assert_eq!(f.live_room(), Some(true), "{label}: walk read: {log}");
                // The sign-in end move is not a due swap: the walk reads
                // up to the first login with room.
                assert_eq!(got, [1, 1, 0, 0], "{label}: {log}");
                let snap = SNAP.with(|s| s.borrow().clone()).expect("a measured cycle");
                let again = measure(&c, &snap).unwrap().decision;
                let projected = matches!(
                    again,
                    Decision::Swap {
                        reason: Reason::Projected,
                        ..
                    }
                );
                assert!(projected, "{label}: {again:?}: {log}");
            } else {
                assert_ne!(outcome, CycleOutcome::Swapped, "{label}: {log}");
                assert!(f.live_is("work"), "{label}: {log}");
            }
        });
    }
}

#[test]
fn the_home_key_exception_lets_an_ending_login_make_its_near_the_line_swap() {
    near_the_line_with_a_home_key(600);
}

#[test]
fn the_home_key_still_keeps_a_login_far_from_its_sign_in_end_near_the_line() {
    near_the_line_with_a_home_key(20 * DAY);
}
