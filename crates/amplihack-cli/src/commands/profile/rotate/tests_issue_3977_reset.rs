//! Issue #3977 part 5: a plan login whose listed session reset has passed
//! is read afresh before the cycle concludes that no plan login has room.
//! The case of 10:01:14Z: a kept reading at session 100% whose reset was a
//! minute past at the cycle's time. A direct read a minute later showed
//! session 0%, week 14%. The harness is `tests_issue_3728_walk.rs`.
//!
//! The route of that case was the read itself: a stored status-line reading
//! in `usage.json`, within the passive age limit, stood in for the read with
//! its session reset passed, so the cycle saw session 100%. The passive step
//! now refuses such a reading (`usage_source::reset_since`), tested in
//! `tests_usage_source.rs`. These tests guard the cycle once the read answers.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;

/// A reading taken at `t` whose session window resets at `reset`.
fn reset_at(t: i64, reset: i64, session: f64, week: f64) -> Probed {
    let mut p = rd(t, session, week);
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(reset);
    }
    p
}

/// The live login and `birch` and `spare` are spent. `alder`'s kept reading
/// is at session 100% with its reset a minute past.
fn state_1001(c: &mut Ctx, t: i64) {
    c.settings = reporter_deployed();
    set("work", rd(t, 100.0, 60.0));
    keep(c, "alder", reset_at(t - 900, t - 60, 100.0, 14.0), t - 900);
    keep(c, "birch", rd(t - 900, 100.0, 40.0), t - 900);
    keep(c, "spare", rd(t - 900, 100.0, 50.0), t - 900);
}

/// The cycle reads `alder` and moves to it.
#[test]
fn a_kept_full_reading_whose_reset_has_passed_is_read_and_taken() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        state_1001(&mut c, t);
        set("alder", rd(t, 0.0, 14.0));
        set("birch", rd(t, 100.0, 40.0));
        set("spare", rd(t, 100.0, 50.0));
        assert_eq!(
            cycle(&mut c, t, Mode::Watch),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("alder"), "{}", f.log());
        assert!(reads("alder") >= 1);
    });
}

/// The same cycle with `alder`'s read refused (HTTP 429) and its last point
/// in the usage history at session 100%. That point was taken before the
/// session reset the watch's kept reading lists, so it is no evidence of
/// "no session room": `alder` is left unknown, never counted full.
#[test]
fn a_failed_read_does_not_stand_on_a_full_point_from_before_a_listed_reset() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        state_1001(&mut c, t);
        f.history("alder", 900, 100, 14);
        refuse("alder");
        set("birch", rd(t, 100.0, 40.0));
        set("spare", rd(t, 100.0, 50.0));
        cycle(&mut c, t, Mode::Watch);
        assert!(
            unknown().iter().any(|n| n.as_str() == "alder"),
            "{}",
            f.log()
        );
    });
}
