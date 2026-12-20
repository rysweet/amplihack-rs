//! Issue #3105 through whole cycles (the 23 November replay), at 85/90 and
//! at the hosts' 95/98. Stand-in logins (`held`, `other`) in temporary homes
//! through the `tests_issue_2910_fixture` fleet; no real login, rotator or
//! tmux session is touched.
//!
//! Cases:
//! - (a) a login with a limit event this cycle (issue #3997) and a roomy
//!   reading, fresh, stale or kept, is never chosen, and the cycle logs one
//!   `reject: <login> hit its <limit> this cycle` line for it, however many
//!   times the decision runs; a cycle that looks for no target writes none;
//! - (b) the 23 November replay: an old reading (0/33) held in the history
//!   while the watch keeps a newer one (100/44) does not lead to a swap,
//!   with a limit event on it this cycle and with none;
//! - (c) a confirming read older than one already held is rejected; on a
//!   due swap the next login read in this cycle is taken on that reading
//!   (issues #3691 and #3707); a passive reading older than the kept one is
//!   not ranked;
//! - (d) no swap is made onto a target whose probe failed and whose
//!   per-model weeks cannot be told (issue #3347), and no swap line then
//!   says `unconfirmed`;
//! - (e) a limit event counts for the cycle that reads it and no other.

use super::tests_issue_2910_fixture::{
    BOTH, Fleet, Labelled, clock, fleet, lines_with, run, run_full, run_tuned, stub, unread,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use std::cell::Cell;
use std::time::Duration;

const KINDS: [&str; 4] = ["spend_limit", "session_limit", "week_limit", "credit_limit"];

thread_local! {
    static CONFIRMATIONS: Cell<usize> = const { Cell::new(0) };
}

#[test]
fn a_login_with_a_limit_event_and_a_roomy_reading_is_not_chosen_and_is_logged_as_rejected() {
    for (label, s) in BOTH {
        for kind in KINDS {
            let f = fleet(&["held", "other"], &[]);
            f.limit("held", kind, clock() + 3600);
            let table = [("held", rd(0.0, 33.0, None)), ("other", exh(100.0, 50.0))];
            let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
            let log = f.log();
            assert_ne!(out, CycleOutcome::Swapped, "{label} {kind}: {log}");
            assert!(f.live_is("work"), "{label} {kind}: {log}");
            let rejects = lines_with(&log, "reject: held hit its ");
            assert_eq!(rejects.len(), 1, "{label} {kind}: one line:\n{log}");
        }
    }
}

#[test]
fn a_login_with_a_limit_event_is_passed_over_for_the_next_candidate() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        f.limit("held", "spend_limit", clock() + 3600);
        let table = [
            ("held", rd(0.0, 33.0, None)),
            ("other", rd(10.0, 50.0, None)),
        ];
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("other"), "{label}: {log}");
    }
}

// --- (b) The 23 November replay ----------------------------------------------------------
//
// 06:16:18Z: a cycle read `held` at s=100% w=44%, and the watch kept it.
// 06:18:21Z: `held`'s probe failed; the history's newest point for it was
// 0/33 from 05:44:55Z, 2006 seconds earlier. The live login was full and
// nothing else had room. Before #3105 that point stood in, ranked `held`
// first, and D7 took it unconfirmed eight seconds later.

/// Whether a step's limit on `held`, met at 06:00:21Z, reaches the replayed
/// cycle as a limit event.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Event {
    /// Handed to this cycle.
    Handed,
    /// None this cycle.
    Missing,
}

/// The watch keeps `p` as its reading of `held`, measured at `at`.
fn keep_held(ctx: &mut Ctx, p: Probed, at: i64) {
    let held = ProfileName::parse("held").unwrap();
    ctx.stored
        .keep(None, Some(&(unread(), vec![(held, p)])), at);
}

/// The kept 06:16:18Z reading: what the watch's `Stored::keep` held.
fn keep_1616(ctx: &mut Ctx) {
    let at = clock() - 123;
    keep_held(ctx, exh(100.0, 44.0), at);
    let held = ProfileName::parse("held").unwrap();
    assert!(
        ctx.stored.times(clock()).contains(&(held, at)),
        "the 06:16:18Z reading is held"
    );
}

fn replay_cycle(f: &Fleet, s: Labelled, keep: bool) -> CycleOutcome {
    let table = [("held", unread()), ("other", exh(100.0, 50.0))];
    let labels = [("held", ProbeLabel::Transport)];
    run_tuned(
        f,
        (s.1)(),
        exh(100.0, 44.0),
        &table,
        &labels,
        Mode::Watch,
        &|ctx| {
            ctx.measure = Some(stub);
            if keep {
                keep_1616(ctx);
            }
        },
    )
}

fn replay(event: Event, keep: bool) {
    for s in BOTH {
        let label = s.0;
        let f = fleet(&["held", "other"], &[]);
        f.history("held", 2006, 0, 33);
        if event == Event::Handed {
            f.limit("held", "spend_limit", clock() + 15_822);
        }
        let out = replay_cycle(&f, s, keep);
        let log = f.log();
        let what = format!("{label} {event:?} keep={keep}");
        assert_ne!(out, CycleOutcome::Swapped, "{what}: {log}");
        assert!(f.live_is("work"), "{what}: {log}");
        assert!(lines_with(&log, " swap ").is_empty(), "{what}: {log}");
        assert!(!log.contains("unconfirmed ("), "{what}: {log}");
        let rejects = lines_with(&log, "reject: held hit its ");
        let want = usize::from(event == Event::Handed);
        assert_eq!(rejects.len(), want, "{what}:\n{log}");
        if let Some(line) = rejects.first() {
            assert!(line.ends_with("spend limit this cycle"), "{what}: {line}");
        }
        if keep {
            // The old point is older than the kept reading: it never stands
            // in, so `held` is not even ranked on it.
            assert!(!log.contains("last s=0%,w=33%"), "{what}: {log}");
            assert!(
                !log.contains("reject: held reading unknown"),
                "{what}: {log}"
            );
        } else if event == Event::Missing {
            // Nothing newer is held: the old point ranks `held`, and the
            // confirmation, which fails closed, rejects it.
            assert!(
                log.contains("reject: held reading unknown (transport)"),
                "{what}: {log}"
            );
            assert!(
                log.contains("stay: no candidate confirmed by a fresh reading"),
                "{what}: {log}"
            );
        }
    }
}

#[test]
fn the_replay_does_not_swap_with_a_limit_event_this_cycle() {
    replay(Event::Handed, true);
    replay(Event::Handed, false);
}

#[test]
fn the_replay_does_not_swap_on_an_old_reading_with_no_limit_event() {
    replay(Event::Missing, true);
    replay(Event::Missing, false);
}

#[test]
fn a_target_with_no_room_for_a_confirming_read_is_not_taken_unconfirmed() {
    use crate::commands::profile::ProfileError;
    use crate::commands::profile::rotate::decide::Decision;
    use crate::commands::profile::rotate::observe::{Measurement, Snap};

    fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
        let measurement = stub(ctx, snap)?;
        assert!(
            matches!(&measurement.decision, Decision::Swap { to, .. } if to.as_str() == "held")
        );
        Ok(measurement)
    }

    fn unexpected_reread(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        panic!("a candidate whose probe already failed cannot be confirmed this cycle");
    }

    // The live login is full and the only candidate's probe failed with a
    // label, so its old figure ranks it. The failed probe rules out the
    // candidate at the confirmation step.
    for (label, s) in BOTH {
        let f = fleet(&["held"], &[]);
        f.history("held", 2000, 0, 33);
        let out = run_full(
            &f,
            s(),
            exh(100.0, 44.0),
            &[("held", unread())],
            &[("held", ProbeLabel::Http429)],
            Mode::Watch,
            Some(unexpected_reread),
            measure,
        );
        assert_ne!(out, CycleOutcome::Swapped, "{label}");
        assert!(f.live_is("work"), "{label}");
    }
}

#[test]
fn a_limit_event_counts_for_the_cycle_that_reads_it_and_no_other() {
    for (label, s) in BOTH {
        let f = fleet(&["held"], &[]);
        f.limit("held", "spend_limit", clock() + 3600);
        let table = [("held", rd(0.0, 33.0, None))];
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
        // The next cycle decides on its reading alone.
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("held"), "{label}: {log}");
    }
}

// --- (a) The limit line, once per cycle --------------------------------------------------

/// `top` ranks first on a stale reading, is read again and found full; the
/// decision runs again and, the live login being full, takes `next` on its
/// reading of this cycle with no second read (issues #3691 and #3707). Two
/// logins with a limit event and roomy readings are left out of every pass, and each
/// has exactly one line.
#[test]
fn each_login_with_a_limit_event_has_one_line_however_many_times_the_decision_runs() {
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        assert_eq!(
            who.as_str(),
            "top",
            "a login with a limit event is never read again"
        );
        CONFIRMATIONS.with(|count| count.set(count.get() + 1));
        (exh(100.0, 40.0), None)
    }
    for (label, s) in BOTH {
        let f = fleet(&["aheld", "zheld", "top", "next"], &[]);
        f.limit("aheld", "spend_limit", clock() + 3600);
        f.limit("zheld", "week_limit", clock() + 7200);
        let table = [
            ("aheld", rd(0.0, 5.0, None)),
            ("zheld", rd(0.0, 5.0, Some(clock() - 600))),
            ("top", rd(0.0, 10.0, Some(clock() - 60))),
            ("next", rd(20.0, 60.0, None)),
        ];
        CONFIRMATIONS.set(0);
        let out = run_full(
            &f,
            s(),
            exh(100.0, 44.0),
            &table,
            &[],
            Mode::Watch,
            Some(reread),
            stub,
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("next"), "{label}: {log}");
        assert_eq!(CONFIRMATIONS.get(), 1);
        assert!(
            log.contains("reject: top no room on a fresh reading"),
            "{label}: {log}"
        );
        let a = lines_with(&log, "reject: aheld hit its ");
        let z = lines_with(&log, "reject: zheld hit its ");
        assert_eq!((a.len(), z.len()), (1, 1), "{label}:\n{log}");
        assert!(
            a[0].ends_with("spend limit this cycle"),
            "{label}: {}",
            a[0]
        );
        assert!(z[0].ends_with("week limit this cycle"), "{label}: {}", z[0]);
    }
}

/// A kept reading, as an event cycle takes it (`carried`), is never a
/// reason to choose a login with a limit event either.
#[test]
fn a_login_with_a_limit_event_and_a_roomy_kept_reading_is_not_chosen() {
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        f.limit("held", "session_limit", clock() + 3600);
        let kept = Probed {
            carried: true,
            observed_at: Some(clock() - 30),
            ..rd(0.0, 33.0, None)
        };
        let table = [("held", kept), ("other", rd(10.0, 50.0, None))];
        let out = run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("other"), "{label}: {log}");
        let rejects = lines_with(&log, "reject: held hit its ");
        assert_eq!(rejects.len(), 1, "{label}:\n{log}");
        assert!(
            rejects[0].ends_with("session limit this cycle"),
            "{label}: {}",
            rejects[0]
        );
    }
}

/// A cycle whose live login is below both thresholds and has no better
/// login to move to looks for no target: it writes no reject line.
#[test]
fn a_cycle_that_looks_for_no_target_writes_no_reject_line() {
    for (label, s) in BOTH {
        let f = fleet(&["held"], &[]);
        f.limit("held", "spend_limit", clock() + 3600);
        let out = run(
            &f,
            s(),
            rd(10.0, 10.0, None),
            &[("held", rd(0.0, 5.0, None))],
            &[],
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Stayed, "{label}: {log}");
        assert!(lines_with(&log, "reject: ").is_empty(), "{label}: {log}");
    }
}

// --- (c) A reading older than one already held -------------------------------------------

/// `held` ranks first on a passive reading taken at the time the watch kept
/// it; its confirming read comes back dated 140 seconds before that. It is
/// rejected. The live login is full, so the swap is due, and `other`, read
/// in this cycle with room and no per-model week, is taken on that reading
/// with no second read (issues #3691 and #3707).
#[test]
fn a_confirming_read_older_than_the_kept_reading_is_rejected_and_the_next_login_is_taken() {
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        assert_eq!(who.as_str(), "held");
        CONFIRMATIONS.with(|count| count.set(count.get() + 1));
        (rd(0.0, 30.0, Some(clock() - 200)), None)
    }
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        let table = [
            ("held", rd(0.0, 30.0, Some(clock() - 60))),
            ("other", rd(10.0, 50.0, None)),
        ];
        CONFIRMATIONS.set(0);
        let out = run_tuned(
            &f,
            s(),
            exh(100.0, 44.0),
            &table,
            &[],
            Mode::Watch,
            &|ctx| {
                ctx.reread = Some(reread);
                ctx.measure = Some(stub);
                keep_held(ctx, rd(0.0, 30.0, Some(clock() - 60)), clock() - 60);
            },
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("other"), "{label}: {log}");
        assert_eq!(CONFIRMATIONS.get(), 1);
        assert!(
            log.contains("reject: held reading 140s older than one already held"),
            "{label}: {log}"
        );
    }
}

/// With nothing else to try, a superseded confirming read leaves the stay
/// note, as an unknown one does, whatever room the live login has.
#[test]
fn a_superseded_confirming_read_with_nothing_else_leaves_the_stay_note() {
    fn reread(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        (rd(0.0, 30.0, Some(clock() - 200)), None)
    }
    for (label, s) in BOTH {
        let f = fleet(&["held"], &[]);
        let table = [("held", rd(0.0, 30.0, Some(clock() - 60)))];
        let out = run_tuned(
            &f,
            s(),
            exh(100.0, 44.0),
            &table,
            &[],
            Mode::Watch,
            &|ctx| {
                ctx.reread = Some(reread);
                ctx.measure = Some(stub);
                keep_held(ctx, rd(0.0, 30.0, Some(clock() - 60)), clock() - 60);
            },
        );
        let log = f.log();
        assert_eq!(out, CycleOutcome::Alerted, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
        assert!(
            log.contains("stay: no candidate confirmed by a fresh reading"),
            "{label}: {log}"
        );
    }
}

/// A passive reading older than the one the watch kept is superseded: its
/// roomy figures are not ranked, and the cycle reads nothing again for it.
#[test]
fn a_passive_reading_older_than_the_kept_one_is_not_ranked() {
    fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
        panic!("{who} must not be read again: it was never a target");
    }
    for (label, s) in BOTH {
        let f = fleet(&["held", "other"], &[]);
        let table = [
            ("held", rd(0.0, 33.0, Some(clock() - 200))),
            ("other", exh(100.0, 50.0)),
        ];
        let out = run_tuned(
            &f,
            s(),
            exh(100.0, 44.0),
            &table,
            &[],
            Mode::Watch,
            &|ctx| {
                ctx.reread = Some(reread);
                ctx.measure = Some(stub);
                keep_1616(ctx);
            },
        );
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
        assert!(lines_with(&log, " swap ").is_empty(), "{label}: {log}");
    }
}
