//! Issue #3728: what a watch cycle's walk of the candidates reads, starts
//! and decides on, through the real watch cycle and the harness of
//! `tests_issue_3728_walk.rs` (its parent module).
//!
//! - A read the reader declined under the login's own saved retry deadline
//!   (`ProbeLabel::RetryHeld`) sent no request, so it does not end the walk:
//!   the login is unknown and the next candidate is read.
//! - A move onto the API key, which comes after every credit login, is not
//!   made before the walk has read the credit logins.
//! - Only a cycle woken by `--interval` reads the logins with no bound
//!   account; a cycle woken by an event does not.
//! - The walk starts no test call after a stop request or once the cycle's
//!   deadline has passed.
//!
//! The tests assert on read and call counts, the outcome, which login is
//! live and the login or label a log line names. None compares a whole
//! sentence.

use super::*;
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
/// deadline. The walk reads it, counts it unknown, reads the next candidate,
/// finds room there and moves to it; `spare`, after it, is not read.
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
        assert_eq!((reads("aspen"), reads("birch"), reads("spare")), (1, 1, 0));
        assert!(unknown().contains(&name("aspen")), "{:?}", unknown());
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(wake.iter().all(|l| !l.contains("HTTP 429")), "{log}");
        assert!(
            wake.iter()
                .any(|l| l.contains("after a confirmed candidate")),
            "{log}"
        );
    });
}

/// The live plan login is at its session threshold, `spare` has its week
/// spent, the API key's login check passes, and the watch has never read
/// the credit login `damson`. The decision the walk makes after the last
/// plan login, with no reading of `damson`, is not a move onto the API key,
/// which comes after every credit login: the walk reads `damson`, finds it
/// below the line and moves onto it.
#[test]
fn the_api_key_waits_for_the_credit_logins_the_walk_has_not_read() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        api_key(&f, &mut c);
        f.mark_overflow("damson");
        set("work", rd(t, 96.0, 20.0));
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
/// answers HTTP 429 and its kept reading shows room, so the decision moves
/// to it, a move that needs a test call. No call is started, by the walk or
/// by the freshness gate after it, and the cycle stops without a swap.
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

/// The time the walk may give a test call: what is left before the cycle's
/// deadline, the probe timeout at most; none once the deadline has passed
/// or a stop is requested.
#[test]
fn a_test_call_is_given_only_the_time_left_before_the_deadline() {
    let f = fleet(&[], &[]);
    private_run(&f, |_| {
        let mut c = watch(&f);
        let now = Instant::now();
        let quiet = crate::commands::profile::rotate::measure::timeout_quiet();
        let time = |c: &Ctx, deadline| super::super::call_time(c, deadline, now);
        assert_eq!(time(&c, now), None, "the deadline has passed");
        let soon = now + Duration::from_secs(5);
        assert_eq!(time(&c, soon), Some(Duration::from_secs(5)));
        assert_eq!(time(&c, now + quiet * 2), Some(quiet));
        c.stop = Some(Arc::new(AtomicBool::new(true)));
        assert_eq!(time(&c, soon), None, "a stop was requested");
    });
}
