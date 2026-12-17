//! Issue #3962, items 2 and 3, through the real watch cycle and the harness
//! of `tests_issue_3728_walk.rs` (its parent module).
//!
//! A live plan login whose last good reading is well below its swap point,
//! and whose next read answers HTTP 429, stays: the 429 is not counted as a
//! failed live read. The finding on #3962 shows a per-login limit and no
//! limit on the client as a whole, so the 429 does not end the cycle's
//! reads of the other logins (Rule B): the walk reads them as it would
//! after a live read that answered.
//!
//! The tests assert on read counts, the outcome, which login is live and
//! the failed live read count. None compares a sentence.

use super::*;

/// The live login read at 20% of its session, then its read answers 429.
/// In that cycle the walk reads `alder` with the live login, finds it now
/// at 96%, above `--session-at`, and reads on to a candidate with room. The
/// host stays on `work` and the failed live count is unchanged. On main the
/// 429 ended the walk after `alder`.
#[test]
fn a_live_429_well_below_the_swap_point_stays_and_the_walk_reads_on() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        set("work", rd(t0, 20.0, 20.0));
        for who in ["alder", "birch", "spare"] {
            set(who, rd(t0, 10.0, 30.0));
        }
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        let failed = c.failed_live;
        let t1 = t0 + 60;
        refuse("work");
        set("alder", rd(t1, 96.0, 30.0));
        for who in ["birch", "spare"] {
            set(who, rd(t1, 10.0, 30.0));
        }
        let before: Vec<usize> = ["work", "alder", "birch", "spare"].map(reads).to_vec();
        let outcome = cycle(&mut c, t1, Mode::Watch);
        let after: Vec<usize> = ["work", "alder", "birch", "spare"].map(reads).to_vec();
        let got: Vec<usize> = after.iter().zip(&before).map(|(a, b)| a - b).collect();
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert_eq!(c.failed_live, failed, "a 429 is not counted");
        assert_eq!(got[..2], [1, 1], "work and alder once: {got:?} {log}");
        assert!(
            got[2] + got[3] >= 1,
            "Rule B: the walk reads on: {got:?} {log}"
        );
        assert!(got.iter().all(|n| *n <= 1), "once a cycle: {got:?}");
    });
}
