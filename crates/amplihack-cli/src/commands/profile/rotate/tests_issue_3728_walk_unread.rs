//! Issue #3728: what a watch cycle's walk of the candidates reads, starts
//! and decides on, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs` (its parent module).
//!
//! - A read the reader declined under the login's own saved retry deadline
//!   (`ProbeLabel::RetryHeld`) sent no request, so it does not end the walk:
//!   the login is unknown and the next candidate is read.
//! - A move onto the API key, which comes after every credit login, is not
//!   made before the walk has read the credit logins, and with the API key
//!   live the walk reads them before it stays on the key.
//! - Only a cycle woken by `--interval` reads the logins with no bound
//!   account; a cycle woken by an event does not.
//! - The walk starts no test call after a stop request or once the cycle's
//!   deadline has passed, and gives one it starts only the time left before
//!   that deadline.
//!
//! The tests assert on read and call counts, the outcome, which login is
//! live and the login or label a log line names. None compares a whole
//! sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;
use crate::commands::profile::rotate::identify::Skip;

/// `who` answers every read as the reader does under the login's own saved
/// retry deadline: no request sent, HTTP 429.
fn held(who: &str) {
    let p = unread();
    TABLE.with(|t| {
        t.borrow_mut()
            .insert(who.into(), (p, Some(ProbeLabel::RetryHeld)))
    });
}

/// The first login in candidate order is under its own saved retry
/// deadline. The walk reads it, counts it unknown, and reads on. Issue
/// #1906: the swap is due, so it reads `spare` too before it chooses, then
/// moves to `birch`, first by name at equal room.
#[test]
fn a_read_declined_under_its_own_saved_retry_deadline_does_not_end_the_walk() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        set("work", rd(t, 96.0, 20.0));
        held("aspen");
        set("birch", rd(t, 10.0, 30.0));
        set("spare", rd(t, 10.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("birch"));
        assert_eq!((reads("aspen"), reads("birch"), reads("spare")), (1, 1, 1));
        assert!(unknown().contains(&name("aspen")), "{:?}", unknown());
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(wake.iter().all(|l| !l.contains("HTTP 429")), "{log}");
        assert_eq!(lines_with(&log, "wake: swap due").len(), 1, "{log}");
    });
}

/// The live plan login's week is at 96%, at `--week-at` and above
/// `--target-week-max`, so it is no eligible plan login and the #3538 rule
/// for one at or above `--session-at` does not keep the API key unused.
/// Issue #3860: its session is at 90%, at `--session-at`, so it is not
/// weekly room above the ceiling, which would keep it off credits.
/// `spare` has its week spent, the API key's login check passes, and the
/// watch has never read the credit login `damson`. The decision after the
/// last plan login, with no reading of `damson`, is a move onto the API
/// key, whose synthetic reading needs no read. That move comes after every
/// credit login, so the walk reads on: it reads `damson`, finds it below
/// the line and moves onto it.
#[test]
fn the_api_key_waits_for_the_credit_logins_the_walk_has_not_read() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        api_key(&f, &mut c);
        f.mark_overflow("damson");
        set("work", rd(t, 90.0, 96.0));
        set("spare", rd(t, 50.0, 100.0));
        set("damson", rd(t, 20.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(key_moves(), 0, "the walk did not settle on the API key");
        assert_eq!(swaps(), [Reason::OverflowIn]);
        assert_eq!((reads("work"), reads("spare"), reads("damson")), (1, 1, 1));
    });
}

/// The first cycle of the two tests below: the live plan login's week is
/// at 96% and its session at `live_session` percent (issue #3860: not weekly
/// room), `spare` has its week spent and the credit login `damson` answers
/// HTTP 429, the first read of the cycle to do so. The watch keeps no reading
/// of `damson`, and calls on it are declined. Returns the outcome.
fn first_refusal(f: &Fleet, c: &mut Ctx, t0: i64, live_session: f64) -> CycleOutcome {
    api_key(f, c);
    f.mark_overflow("damson");
    set("work", rd(t0, live_session, 96.0));
    set("spare", rd(t0, 50.0, 100.0));
    refuse("damson");
    ACCEPT.with(|a| *a.borrow_mut() = false);
    let outcome = cycle(c, t0, Mode::Watch);
    ACCEPT.with(|a| *a.borrow_mut() = true);
    assert_eq!(reads("damson"), 1, "read once, and refused");
    outcome
}

/// Issue #3734: with `work` at 90% of its session it can still run, so after
/// `damson`'s own refused read the cycle enters no unread credit login: it
/// stays on `work` with no call. The next cycle reads `damson` again, finds
/// it below the line and moves onto it on its accepted call.
#[test]
fn a_credit_login_whose_own_read_is_refused_first_is_not_entered_while_the_live_login_can_run() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        let outcome = first_refusal(&f, &mut c, t0, 90.0);
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
        assert!(calls().is_empty(), "no entry call: {}", f.log());
        let t1 = t0 + 60;
        set("damson", rd(t1, 20.0, 30.0));
        assert_eq!(cycle(&mut c, t1, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(reads("damson"), 2, "read again by the next cycle");
    });
}

/// [`first_refusal`] with `work` at 100% of its session, so it cannot still
/// run. Issue #3778: the unread `damson` stays a target, its entry call is
/// declined, and the cycle moves onto the API key.
fn onto_the_key(f: &Fleet, c: &mut Ctx, t0: i64) {
    assert_eq!(first_refusal(f, c, t0, 100.0), CycleOutcome::Swapped);
    // `spare` is spent, so a swap that leaves `work` and `damson` is onto
    // the API key.
    assert!(!f.live_is("work") && !f.live_is("damson"), "{}", f.log());
    assert_eq!(calls(), ["damson"], "its entry call was made and declined");
}

/// With the API key live, the next cycle reads one plan login (issue #4031),
/// each kept as spent, and its decision on that is a stay on the key. Off the API key a
/// credit login comes first (#1700), so the walk reads `damson` before it
/// stays, finds it below the line and moves onto it.
#[test]
fn with_the_api_key_live_the_walk_reads_the_credit_logins_before_it_stays() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        onto_the_key(&f, &mut c, t0);
        let t1 = t0 + 60;
        set("damson", rd(t1, 20.0, 30.0));
        let outcome = cycle(&mut c, t1, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(reads("damson"), 2, "read again before a stay on the key");
        assert_eq!((reads("work"), reads("spare")), (1, 2), "kept as spent");
    });
}

/// With the API key live, three days on, every plan window has reset and
/// both plan logins read 90%, at or above `--session-at` with room in the
/// week. Off the API key a credit login below `--session-at` comes before
/// such a plan login, so the walk reads `damson` before it moves to `work`
/// or `spare`, finds it below the line and moves onto it.
#[test]
fn with_the_api_key_live_a_credit_login_comes_before_a_plan_login_at_the_line() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        onto_the_key(&f, &mut c, t0);
        let t1 = t0 + 3 * DAY + 60;
        for who in ["work", "spare"] {
            set(who, rd(t1, 90.0, 30.0));
        }
        set("damson", rd(t1, 20.0, 30.0));
        let outcome = cycle(&mut c, t1, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(reads("damson"), 2, "read before a move to a plan login");
        assert_eq!(
            (reads("work"), reads("spare")),
            (2, 2),
            "read after the reset"
        );
    });
}

/// The snapshot names `nobind` as a login with no bound account. The real
/// measure step, as a cycle woken by `--interval`, gives it to the walk's
/// first read only, for the token refresh the read may make; as a cycle
/// woken by an event it gives it to no read.
#[test]
fn only_a_cycle_woken_by_the_interval_reads_the_logins_with_no_bound_account() {
    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.watch = true;
        set_clock(t);
        set("work", rd(t, 10.0, 20.0));
        set("aspen", rd(t, 10.0, 30.0));
        set("spare", rd(t, 10.0, 30.0));
        let mut snap = snapshot(&c, &State::new(c.store.root()).unwrap()).unwrap();
        snap.skips.push((name("nobind"), Skip::NoAccount));
        for event in [false, true] {
            c.event = event;
            measure(&c, &snap).expect("the measure step runs");
            let given = UNBOUND.with(|u| u.take());
            assert!(!given.is_empty(), "the live login is read");
            let want = (!event).then(|| vec!["nobind".to_string()]);
            assert_eq!(given[0], want.unwrap_or_default(), "event={event}");
            assert!(given[1..].iter().all(Vec::is_empty), "{given:?}");
        }
    });
}

/// A stop requested during the walk's first read: the read of `alder`
/// answers HTTP 429 and its kept reading shows room. No test call is
/// started, by the walk or by the freshness gate after it (issue #3848: the
/// walk makes none on a candidate whose read failed), and the cycle stops
/// without a swap.
#[test]
fn no_test_call_is_started_after_a_stop_request() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        second_event(&f, &mut c, t);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        assert!(f.live_is("work"));
        assert!(calls().is_empty(), "{:?}", calls());
        assert_eq!((reads("work"), reads("alder")), (1, 1));
    });
}

/// Issue #3848: with `--interval 5` the walk, which once gave its test call
/// on `alder` the time left before the cycle's deadline, makes no call at
/// all: `alder`'s read answered HTTP 429, so no answer could let the cycle
/// move onto it. No call is given any time.
#[test]
fn the_walk_gives_no_time_to_a_call_on_a_candidate_whose_read_failed() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.interval = 5;
        second_event(&f, &mut c, t);
        assert_ne!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("work"));
        assert!(calls().is_empty(), "{:?}", calls());
        assert!(GIVEN.with(|g| g.borrow().is_empty()));
    });
}

/// Issue #3778, second case: a swap is due and no plan login has room. The
/// live plan login `work` is at `live_session` percent of its session,
/// `spare`'s kept reading shows its week spent, as its read of issue #4031
/// does again (none is made after a limit event on `work`, issue #4045), and
/// the usage history shows `aspen`'s week spent. The walk's first
/// candidate read, of `aspen`, answers HTTP 429. Issue #3962: the walk reads
/// on, and the read of the credit login `damson` answers 429 as well, so the
/// cycle decides an `overflow-in` move onto `damson` with nothing read of it
/// in the cycle: with a kept reading when `kept`, else with none.
fn unread_credit(kept: bool, live_session: f64) -> (Fleet, CycleOutcome, String) {
    unread_credit_with(kept, |_, _, t| set("work", rd(t, live_session, 20.0)))
}

/// [`unread_credit`] with the live plan login `work` set up by `live`, which
/// gets the fleet, the watch and the time of the cycle.
pub(super) fn unread_credit_with(
    kept: bool,
    live: impl FnOnce(&Fleet, &mut Ctx, i64),
) -> (Fleet, CycleOutcome, String) {
    let f = fleet(&["aspen", "damson"], &[]);
    let mut out = (CycleOutcome::Stayed, String::new());
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        f.mark_overflow("damson");
        live(&f, &mut c, t);
        keep(&mut c, "spare", rd(t - 60, 50.0, 100.0), t - 60);
        set("spare", rd(t, 50.0, 100.0));
        refuse("aspen");
        f.history("aspen", 240, 50, 100);
        refuse("damson");
        if kept {
            keep(&mut c, "damson", rd(t - 120, 20.0, 30.0), t - 120);
        }
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(swaps(), [Reason::OverflowIn], "kept={kept}");
        let more = usize::from(c.limited.is_empty());
        assert_eq!((reads("aspen"), reads("spare")), (1, more), "kept={kept}");
        assert_eq!(
            reads("damson"),
            1,
            "kept={kept}: #3962, read on after the 429"
        );
        out = (outcome, f.log());
    });
    (f, out.0, out.1)
}

/// Issue #3734: `work` is at 96% and can still run, so after the 429s the
/// cycle enters no credit login it could not read, with a kept reading or
/// none. It stays with no call, and records no overflow tag: the live login
/// is a plan login. A later cycle reads `damson` again.
#[test]
fn after_a_refused_plan_read_no_unread_credit_login_is_entered_while_the_live_login_can_run() {
    for kept in [false, true] {
        let (f, outcome, log) = unread_credit(kept, 96.0);
        assert_ne!(outcome, CycleOutcome::Swapped, "kept={kept}: {log}");
        assert!(f.live_is("work"), "kept={kept}: {log}");
        assert!(calls().is_empty(), "kept={kept}: no entry call");
        assert_eq!(recorded_tag(&f), None, "kept={kept}: no overflow move");
    }
}

/// Issue #3778's rule stands when the live login cannot still run: `work`
/// reads 100% of its session, so after the 429 the unread `damson` is a
/// target, its accepted entry call decides and the cycle moves onto it, with
/// a kept reading or none.
#[test]
fn with_the_live_plan_login_exhausted_an_unread_credit_login_is_entered_on_its_call() {
    for kept in [false, true] {
        let (f, outcome, log) = unread_credit(kept, 100.0);
        assert_eq!(outcome, CycleOutcome::Swapped, "kept={kept}: {log}");
        assert!(f.live_is("damson"), "kept={kept}: {log}");
        assert_eq!(calls(), ["damson"], "kept={kept}: one entry call");
    }
}
