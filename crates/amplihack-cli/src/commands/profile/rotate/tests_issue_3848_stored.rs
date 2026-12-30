//! Issue #3848, after the kept-reading cache (#3859): a watch walk's read of
//! a candidate can be served a stored reading (passive or cached,
//! `Probed::passive`) up to five minutes old. Such a reading never confirms
//! a swap target: the freshness gate reads that candidate again, and a
//! target whose read answers HTTP 429 is not moved to. A move onto a credit
//! login is read first in the same way (`fresh_credit.rs`): a stored walk
//! reading of it does not end the walk and is read again before the move,
//! and a stored answer to that read is a failed read. Run through the real
//! watch cycle and the harness of `tests_issue_3728_walk.rs` (its parent
//! module).
//!
//! The tests assert on read counts, the outcome, which login is live and
//! the figures of the swap record. None compares a sentence.

use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::expired;
use crate::commands::profile::rotate::fresh::RereadFn;
use amplihack_utils::rotator_status::swap_record::SwapRecord;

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

#[test]
fn a_due_walk_reports_an_unconfirmed_stay_when_a_login_still_has_room() {
    use crate::commands::profile::rotate::log::wake_msg::Won;

    let f = fleet(&["alder"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.session_at = 95;
        c.settings.week_at = 95;
        set("work", rd(t, 94., 96.));
        for who in ["alder", "spare"] {
            set(who, stored(rd(t, 10., 30.), t));
        }
        GATE.with(|g| g.borrow_mut().clear());
        c.reread = Some(|_, who, _| {
            GATE.with(|g| g.borrow_mut().push(who.to_string()));
            (rd(clock(), 100., 30.), None)
        });
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(gate_reads(), ["alder"]);
        let log = f.log();
        let due = lines_with(&log, "wake: swap due");
        assert!(
            due.iter()
                .any(|line| line.ends_with(Won::Unconfirmed.words())),
            "{log}"
        );
    });
}

// --- A credit login (`fresh_credit.rs`) ---------------------------------------------

/// The gate's read before a move onto a credit login: counted, and a read
/// made, with the session at 25% and the week at 35%.
fn made_reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    GATE.with(|g| g.borrow_mut().push(who.to_string()));
    (rd(clock(), 25.0, 35.0), None)
}

/// The gate's read before a move onto a credit login: counted, and
/// answered with a stored reading taken 30 seconds ago, with the session at
/// 20% and the week at 30%.
fn stored_reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    GATE.with(|g| g.borrow_mut().push(who.to_string()));
    let at = clock() - 30;
    (stored(rd(at, 20.0, 30.0), at), None)
}

/// The gate's reads, by login.
fn gate_reads() -> Vec<String> {
    GATE.with(|g| g.borrow().clone())
}

/// Marks each of `logins` as a credit login of its tier.
fn credit_tiers(f: &Fleet, logins: &[(&str, u8)]) {
    use crate::commands::profile::auto_switch::config::{self, ReadMode};
    use crate::commands::profile::overflow::OverflowEntry;
    config::update(&f.e.root, ReadMode::Editable, |c| {
        for (who, tier) in logins {
            c.overflow.push(OverflowEntry::new(name(who), *tier));
        }
        Ok(())
    })
    .unwrap();
}

/// The session and week figures of the swap record the cycle wrote.
fn recorded(f: &Fleet) -> (u8, u8) {
    let raw = std::fs::read(f.e.rs.dir.join("swap.json")).expect("a swap record");
    let r: SwapRecord = serde_json::from_slice(&raw).expect("a swap record");
    (r.reading.session, r.reading.week)
}

/// The live login `work`, a credit login of tier 1, at its session
/// threshold, and the plan login `spare` read above `--session-at`, so the
/// cycle moves onto another credit login. The gate's read is `reread`.
fn credit_move(f: &Fleet, c: &mut Ctx, t: i64, reread: RereadFn) {
    GATE.with(|g| g.borrow_mut().clear());
    f.mark_overflow("work");
    c.reread = Some(reread);
    set("work", rd(t, 90.0, 20.0));
    set("spare", rd(t, 96.0, 30.0));
}

/// Ruling 9 (`fresh_credit::carried`): the walk's read of the credit login
/// `damson` is served a stored reading with room. That is no read made, so
/// the gate reads `damson` once before the move, and the move stands on
/// that read: the swap record carries its figures, not the stored ones.
#[test]
fn a_stored_walk_reading_of_a_credit_login_is_read_again_before_the_move() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit_move(&f, &mut c, t, made_reread);
        credit_tiers(&f, &[("damson", 2)]);
        set("damson", stored(rd(t - 30, 20.0, 30.0), t - 30));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(reads("damson"), 1, "one read in the walk");
        assert_eq!(gate_reads(), ["damson"], "one read before the move");
        assert_eq!(recorded(&f), (25, 35), "the figures of the read made");
    });
}

/// Ruling 9 (`walk_read::read_now`): the watch kept a reading of `damson`,
/// the first credit login by tier, with room. So the decision after the
/// plan login is a move onto it, which is not a due swap, and the walk
/// reads `damson` before it ends. That read is served a stored reading
/// with room, and `elder`, read next, is confirmed by a read made. The
/// decision there moves onto `damson`, which no read made has read, so the
/// walk does not end on it: it reads `fig`, the last credit login. The gate
/// then reads `damson` before the move.
#[test]
fn a_stored_walk_reading_of_a_credit_login_does_not_end_the_walk() {
    let f = fleet(&["damson", "elder", "fig"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit_move(&f, &mut c, t, made_reread);
        credit_tiers(&f, &[("damson", 2), ("elder", 3), ("fig", 4)]);
        keep(&mut c, "damson", rd(t - 120, 20.0, 30.0), t - 120);
        set("damson", stored(rd(t - 30, 20.0, 30.0), t - 30));
        set("elder", rd(t, 20.0, 30.0));
        set("fig", rd(t, 20.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        let walk = (reads("damson"), reads("elder"), reads("fig"));
        assert_eq!(walk, (1, 1, 1), "the walk reads on past the stored reading");
        assert_eq!(gate_reads(), ["damson"], "one read before the move");
    });
}

/// Finding 4, on a cycle with no 429: the walk's read of the credit login
/// `damson` is served a stored reading, and the gate's read of it before
/// the move is answered with a stored reading too. That is no read made,
/// so it is a failed read, and `damson` keeps no reading for the rest of the
/// cycle. It stays a target and its accepted entry call decides (#3778), so
/// the move is made, but not on the stored figures: the swap record shows
/// both figures unknown (100), not the stored reading's room.
#[test]
fn a_stored_answer_to_the_read_before_a_credit_move_is_a_failed_read() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit_move(&f, &mut c, t, stored_reread);
        credit_tiers(&f, &[("damson", 2)]);
        set("damson", stored(rd(t - 30, 20.0, 30.0), t - 30));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(gate_reads(), ["damson"], "one read before the move");
        assert_eq!(calls(), ["damson"], "the entry call decides");
        assert_eq!(recorded(&f), (100, 100), "no figure from the stored answer");
    });
}

/// Finding 4, with a 429 earlier in the cycle: `spare`'s read answers 429.
/// Issue #3962: that 429 is `spare`'s own, so the walk reads on and reads the
/// credit login `damson`, which has room. The move onto `damson` stands on
/// that read: the gate does not read it again, and the entry call decides.
#[test]
fn after_a_429_in_the_walk_the_credit_login_is_still_read_and_the_move_is_made() {
    let f = fleet(&["damson"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        credit_move(&f, &mut c, t, stored_reread);
        credit_tiers(&f, &[("damson", 2)]);
        refuse("spare");
        keep(&mut c, "damson", rd(t - 120, 20.0, 30.0), t - 120);
        set("damson", rd(t, 20.0, 30.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("damson"), "{}", f.log());
        assert_eq!(reads("damson"), 1, "read in the walk after the 429");
        assert!(gate_reads().is_empty(), "no second read in the gate");
        assert_eq!(calls(), ["damson"], "the entry call decides");
    });
}
