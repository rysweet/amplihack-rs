//! Issue #4034: the credit fallback is the last plan login the rotator
//! takes. Wired from `tests_issue_3157.rs`, whose fixture it uses: the real
//! `run_cycle` with the watch walk, over readings from the test's table.
//!
//! `spare` is the fallback where the live login is `work`; `work` is where
//! the host starts on it. The thresholds are 85 and 90, the upgrade margin
//! 30 and the hold an hour.

use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;

/// One watch cycle of `f` with `fallback` named, `later` seconds on.
fn cycle_with(
    f: &Fleet,
    shared: Option<&Path>,
    fallback: &'static str,
    later: i64,
) -> CycleOutcome {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(f, shared);
    c.settings.credit_fallback = CreditFallback::of(fallback);
    set_clock(clock() + later);
    run_cycle(&mut c, Mode::Watch).expect("the cycle runs")
}

fn full() -> Probed {
    rd(100.0, 100.0, None)
}

/// The readings of a test: the live login `work`, then `aa`, `bb`, `spare`.
fn given(work: Probed, aa: Probed, bb: Probed, spare: Probed) {
    table(work);
    set("aa", aa);
    set("bb", bb);
    set("spare", spare);
}

/// The fallback has the most room, and `aa` has some: `aa` is taken.
#[test]
fn a_login_with_less_room_is_taken_before_the_fallback() {
    let (a, _) = pair();
    given(
        at_threshold(),
        rd(50.0, 40.0, None),
        full(),
        rd(1.0, 1.0, None),
    );
    let out = cycle_with(&a, None, "spare", 60);
    let log = log_of(&a.e);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("aa"), "{log}");
    let line = "credit fallback spare not taken: aa has room";
    assert!(log.contains(line), "{log}");
}

/// No other login has room: the fallback is taken, and the line says so.
#[test]
fn the_fallback_is_taken_on_its_own_plan_room_when_no_other_has_room() {
    let (a, _) = pair();
    given(at_threshold(), full(), full(), rd(1.0, 1.0, None));
    let out = cycle_with(&a, None, "spare", 60);
    let log = log_of(&a.e);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("spare"), "{log}");
    assert!(
        log.contains("credit fallback spare taken on its own plan room"),
        "{log}"
    );
    assert!(!log.contains("not taken"), "{log}");
}

/// The host is on the fallback, which has room. Another login gets room, so
/// the host moves to it once the hold is over, and does not go back.
#[test]
fn on_a_fallback_with_room_the_host_moves_to_a_login_that_gets_room() {
    let (a, _) = pair();
    given(rd(1.0, 1.0, None), full(), full(), full());
    a.set_swapped_at(clock());
    let out = cycle_with(&a, None, "work", 60);
    assert_eq!(out, CycleOutcome::Stayed, "{}", log_of(&a.e));

    set("aa", rd(50.0, 40.0, None));
    let out = cycle_with(&a, None, "work", 60);
    assert_eq!(out, CycleOutcome::Stayed, "the hold: {}", log_of(&a.e));
    let out = cycle_with(&a, None, "work", 3600);
    assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));

    let out = cycle_with(&a, None, "work", 3660);
    assert_eq!(out, CycleOutcome::Stayed, "{}", log_of(&a.e));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// `aa` is live in another rotator, and still goes before the fallback.
#[test]
fn a_login_live_elsewhere_is_taken_before_the_fallback() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("bb", full());
    set("spare", rd(1.0, 1.0, None));
    let out = cycle_with(&a, Some(dir.path()), "spare", 60);
    assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// The live login has room, and the fallback alone clears the upgrade
/// margin: no move.
#[test]
fn no_upgrade_goes_to_the_fallback() {
    let (a, _) = pair();
    given(upgradable(), full(), full(), rd(1.0, 1.0, None));
    let out = cycle_with(&a, None, "spare", 60);
    assert_eq!(out, CycleOutcome::Stayed, "{}", log_of(&a.e));
    assert!(a.live_is("work"), "{}", log_of(&a.e));
}

/// The walk stops at the first login with room when no move is due. `aa`,
/// the fallback, comes first by name and is still read after `bb`.
#[test]
fn the_walk_reads_the_fallback_after_the_other_logins() {
    let (a, _) = pair();
    given(
        upgradable(),
        rd(1.0, 1.0, None),
        rd(10.0, 20.0, None),
        full(),
    );
    let out = cycle_with(&a, None, "aa", 60);
    assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// Three watch cycles of `f`, a minute apart, with `spare` the fallback and
/// `work`'s session rising so that it cannot last at the third (issue
/// #3977). `third` runs before the third. Gives the third's outcome and log.
fn work_cannot_last(f: &Fleet, third: fn()) -> (CycleOutcome, String) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(f, None);
    c.settings.credit_fallback = CreditFallback::of("spare");
    let mut cycle = |session: f64| {
        set("work", rd(session, 20.0, None));
        set_clock(clock() + 60);
        run_cycle(&mut c, Mode::Watch).expect("the cycle runs")
    };
    for session in [40.0, 62.0] {
        assert_eq!(cycle(session), CycleOutcome::Stayed, "{}", log_of(&f.e));
    }
    third();
    let before = log_of(&f.e).len();
    let out = cycle(88.0);
    (out, log_of(&f.e).split_off(before))
}

/// `aa` has room in another organisation, where a move off a live login with
/// room may not go. `bb` is full.
fn aa_in_another_organisation(work: Probed, spare: Probed) -> Fleet {
    let f = fleet(&["aa", "bb"], &[("work", "org-a"), ("aa", "org-b")]);
    given(work, rd(10.0, 20.0, None), full(), spare);
    f
}

/// The fallback is full, so only credits can carry it on. The move may not
/// go to `aa`, and the host moves onto the fallback on credits, as #3867 and
/// #3977 have it.
#[test]
fn a_login_the_move_may_not_go_to_leaves_a_full_fallback_to_the_credit_rules() {
    let f = aa_in_another_organisation(with_room(), full());
    let (out, log) = work_cannot_last(&f, || ());
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
}

/// The fallback has plan room and `work` cannot last. The move may not go to
/// `aa`, which then does not keep the fallback out. Off the fallback the host
/// may go there, once the hold is over.
#[test]
fn a_login_the_move_may_not_go_to_leaves_the_fallback_its_plan_room() {
    let f = aa_in_another_organisation(with_room(), rd(1.0, 1.0, None));
    let (out, log) = work_cannot_last(&f, || ());
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    let line = "credit fallback spare taken on its own plan room";
    assert!(log.contains(line), "{log}");
    assert!(!log.contains("not taken"), "{log}");

    let out = cycle_with(&f, None, "spare", 3660);
    assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&f.e));
    assert!(f.live_is("aa"), "{}", log_of(&f.e));
}

/// The same logins, with `work` past the session threshold and no rise
/// measured, so that its room lasts: `aa` keeps the fallback out.
#[test]
fn while_work_lasts_a_login_the_move_may_not_go_to_keeps_the_fallback_out() {
    let f = aa_in_another_organisation(rd(88.0, 20.0, None), rd(1.0, 1.0, None));
    let out = cycle_with(&f, None, "spare", 60);
    let log = log_of(&f.e);
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// `aa`'s last reading showed room, and its read in the third cycle fails.
/// That is no evidence of room while the live login cannot last (issue
/// #3965), so the fallback is taken on its own plan room.
#[test]
fn a_login_whose_read_failed_does_not_keep_the_fallback_out_when_work_cannot_last() {
    let (a, _) = pair();
    given(
        with_room(),
        rd(60.0, 94.0, None),
        full(),
        rd(1.0, 1.0, None),
    );
    let (out, log) = work_cannot_last(&a, || set("aa", Probed::failed()));
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("spare"), "{log}");
}

/// `aa` keeps the fallback out and has too little room for a move off
/// `work`: the due swap's line counts neither.
#[test]
fn a_fallback_kept_out_is_not_counted_as_a_login_with_room() {
    let (a, _) = pair();
    given(
        rd(50.0, 92.0, None),
        rd(50.0, 91.0, None),
        full(),
        rd(1.0, 1.0, None),
    );
    let out = cycle_with(&a, None, "spare", 60);
    let log = log_of(&a.e);
    assert_ne!(out, CycleOutcome::Swapped, "{log}");
    let line = format!(" 0 with room; {}", Won::NoRoom.words());
    assert!(log.contains(&line), "{log}");
}
