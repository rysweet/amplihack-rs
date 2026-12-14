//! Issue #3848, after the kept-reading cache (#3859): a watch walk's read of
//! a candidate can be served a stored reading (passive or cached,
//! `Probed::passive`) up to five minutes old. Such a reading never confirms
//! a swap target: the freshness gate makes its one confirming read, and a
//! target whose read answers HTTP 429 is not moved to. Run through the real
//! watch cycle and the harness of `tests_issue_3728_walk.rs` (its parent
//! module).
//!
//! The tests assert on read counts, the outcome and which login is live.
//! None compares a sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::expired;

thread_local! {
    /// The gate's reads, by login.
    static GATE: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The gate's read: counted, and answered with HTTP 429, as from a login
/// another host has spent since the stored reading was taken.
fn refused_reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    GATE.with(|g| g.borrow_mut().push(who.to_string()));
    (unread(), Some(ProbeLabel::Http429))
}

/// `p` as a stored reading taken at `at`: passive, dated `observed_at`.
fn stored(mut p: Probed, at: i64) -> Probed {
    p.observed_at = Some(at);
    p.passive = true;
    p
}

/// Runs `cycles` watch cycles one minute apart, with `live` as the live
/// login's walk answer and `spare`'s walk answer a stored reading at 10%
/// taken `age` seconds before each cycle. Only the last cycle decides a
/// move. Asserts the gate read `spare` once, in that cycle, and the cycle
/// did not move to it.
fn a_stored_walk_reading_does_not_confirm(cycles: i64, age: i64, live: impl Fn(i64) -> Probed) {
    let f = fleet(&[], &[]);
    private_run(&f, |t0| {
        GATE.with(|g| g.borrow_mut().clear());
        let mut c = watch(&f);
        c.reread = Some(refused_reread);
        let mut outcome = CycleOutcome::Stayed;
        for i in 0..cycles {
            let t = t0 + 60 * i;
            set("work", live(t));
            set("spare", stored(rd(t - age, 10.0, 30.0), t - age));
            outcome = cycle(&mut c, t, Mode::Watch);
        }
        assert_eq!(swaps().len(), 1, "the last decision moves to spare");
        let gate = GATE.with(|g| g.borrow().clone());
        assert_eq!(gate, ["spare"], "one confirming read of the target");
        assert_ne!(outcome, CycleOutcome::Swapped);
        assert!(f.live_is("work"), "{outcome:?}");
    });
}

/// The live login's probe failed, so the gate has no live reading time to
/// find the stored target reading older than. The failed-probe swap is
/// decided on the third failure (`damp::FAILED_PROBE_LIMIT`), so the
/// previous measurement bounds the target's reading (#3181): the stored
/// reading here was taken 30 seconds ago, after that measurement, as a
/// status-line reading written between cycles is.
#[test]
fn a_stored_walk_reading_with_the_live_probe_failed_does_not_confirm_a_swap() {
    a_stored_walk_reading_does_not_confirm(3, 30, |_| expired());
}

/// The live login's reading is itself stored, at its threshold, and older
/// than the target's.
#[test]
fn a_stored_walk_reading_newer_than_a_stored_live_reading_does_not_confirm_a_swap() {
    a_stored_walk_reading_does_not_confirm(1, 120, |t| stored(rd(t - 240, 96.0, 20.0), t - 240));
}
