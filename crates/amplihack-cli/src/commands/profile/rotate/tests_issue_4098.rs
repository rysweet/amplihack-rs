//! Issue #4098: the credit fallback competes normally for plan work below
//! the week ceiling. Above it, other plan logins come first. Wired from
//! `tests_issue_3157.rs`, whose fixture it uses: the real `run_cycle` with
//! the watch walk, over readings from the test's table.
//!
//! The move onto a full fallback, on credits, and the way off it are in
//! `tests_issue_3867_cycle.rs`. The thresholds are 85 and 90, the upgrade
//! margin 30 and the hold an hour.

use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;
use std::sync::MutexGuard;

/// The context of `f` with `fallback` named, and what guards its private
/// environment. One context for all cycles of a test, as in the watch.
fn naming(f: &Fleet, fallback: &'static str) -> (MutexGuard<'static, ()>, EnvGuard, Ctx) {
    let lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (env, mut c) = ctx_env(f, None);
    c.settings.credit_fallback = CreditFallback::of(fallback);
    (lock, env, c)
}

/// One watch cycle, `later` seconds on: its outcome and its log.
fn cycle_after(f: &Fleet, c: &mut Ctx, later: i64) -> (CycleOutcome, String) {
    set_clock(clock() + later);
    let before = log_of(&f.e).len();
    let out = run_cycle(c, Mode::Watch).expect("the cycle runs");
    (out, log_of(&f.e).split_off(before))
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

/// The cycle moved `f` onto the fallback `who` on its plan room, and the log
/// says that and not that it was not taken.
fn took_on_plan_room(f: &Fleet, who: &str, (out, log): (CycleOutcome, String)) {
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is(who), "{log}");
    let line = format!("credit fallback {who} taken on its own plan room");
    assert!(log.contains(&line), "{log}");
    assert!(!log.contains("not taken"), "{log}");
}

/// A swap is due, and the fallback has more room than `aa`.
#[test]
fn at_a_threshold_the_fallback_with_the_most_room_is_taken() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "spare");
    let aa = rd(50.0, 40.0, None);
    given(at_threshold(), aa, full(), rd(1.0, 1.0, None));
    took_on_plan_room(&a, "spare", cycle_after(&a, &mut c, 60));
}

/// No swap is due. The walk stops at the first login that gives an upgrade,
/// and it reads the fallback `aa` in its place by name, before `bb`.
#[test]
fn as_an_upgrade_the_fallback_is_read_and_taken_in_its_place() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "aa");
    let bb = rd(10.0, 20.0, None);
    given(upgradable(), rd(1.0, 1.0, None), bb, full());
    took_on_plan_room(&a, "aa", cycle_after(&a, &mut c, 60));
}

/// The week of the fallback is past `--week-at`, and no other login has room.
/// The move gets its reason, `plan-room`, after the fallback's line is
/// written, and the line still says that it is taken.
#[test]
fn a_move_that_gets_another_reason_later_keeps_the_line_that_it_is_taken() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "spare");
    given(at_threshold(), full(), full(), rd(10.0, 95.0, None));
    let (out, log) = cycle_after(&a, &mut c, 60);
    assert!(log.contains("reason=plan-room"), "{log}");
    took_on_plan_room(&a, "spare", (out, log));
}

/// `aa` has more room than the fallback, which has some, or none.
#[test]
fn a_login_with_more_room_is_taken_before_the_fallback() {
    for spare in [rd(50.0, 40.0, None), full()] {
        let (a, _) = pair();
        let (_lock, _env, mut c) = naming(&a, "spare");
        given(at_threshold(), rd(1.0, 1.0, None), full(), spare);
        let (out, log) = cycle_after(&a, &mut c, 60);
        assert_eq!(out, CycleOutcome::Swapped, "{log}");
        assert!(a.live_is("aa"), "{log}");
    }
}

/// The host is on the fallback `work`, which has plan room, and the hold is
/// over. `aa` has room too, and the host stays until `work` meets a threshold.
#[test]
fn on_a_fallback_with_room_the_host_stays_until_an_ordinary_rule_moves_it() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "work");
    let aa = rd(50.0, 40.0, None);
    given(rd(1.0, 1.0, None), aa, full(), full());
    let (out, log) = cycle_after(&a, &mut c, 3660);
    assert_eq!(out, CycleOutcome::Stayed, "{log}");

    set("work", at_threshold());
    let (out, log) = cycle_after(&a, &mut c, 3600);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("aa"), "{log}");
}

/// The first case of issue #4092: `work` meets its threshold in the cycle in
/// which the read of `aa` fails. The hold keeps the first cycle on `work`.
#[test]
fn a_failed_read_of_another_login_leaves_the_fallback_to_the_ranking() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "spare");
    let aa = rd(60.0, 20.0, None);
    given(rd(84.0, 20.0, None), aa, full(), rd(1.0, 1.0, None));
    a.set_swapped_at(clock());
    let (out, log) = cycle_after(&a, &mut c, 60);
    assert_eq!(out, CycleOutcome::Stayed, "{log}");

    set("work", rd(85.0, 20.0, None));
    set("aa", Probed::failed());
    took_on_plan_room(&a, "spare", cycle_after(&a, &mut c, 60));
}

/// Three cycles in which the session of `work` rises so that it cannot last
/// at the third (issue #3977). The host stays in the first two.
fn work_cannot_last(f: &Fleet, c: &mut Ctx) -> (CycleOutcome, String) {
    let mut at = |session: f64| {
        set("work", rd(session, 20.0, None));
        cycle_after(f, c, 60)
    };
    for session in [40.0, 62.0] {
        let (out, log) = at(session);
        assert_eq!(out, CycleOutcome::Stayed, "{log}");
    }
    at(88.0)
}

/// The second case of issue #4092: `aa` has 11 points of room, too few for a
/// move, and `work` cannot last. The hold keeps the first cycles on `work`.
#[test]
fn a_login_under_the_relief_floor_leaves_the_fallback_to_the_ranking() {
    let (a, _) = pair();
    let (_lock, _env, mut c) = naming(&a, "spare");
    let aa = rd(10.0, 89.0, None);
    given(with_room(), aa, full(), rd(1.0, 1.0, None));
    a.set_swapped_at(clock());
    took_on_plan_room(&a, "spare", work_cannot_last(&a, &mut c));
}

/// The fallback is full, and `aa` has room in another organisation, where a
/// move off a login with room may not go. The forecast alone spends no
/// credits (issue #4237). Once `work` is full the move may cross, and `aa`,
/// which has plan room, is taken before the fallback.
#[test]
fn a_login_the_move_may_not_go_to_leaves_a_full_fallback_to_the_credit_rules() {
    let a = fleet(&["aa", "bb"], &[("work", "org-a"), ("aa", "org-b")]);
    let (_lock, _env, mut c) = naming(&a, "spare");
    given(with_room(), rd(10.0, 20.0, None), full(), full());
    let (out, log) = work_cannot_last(&a, &mut c);
    assert_eq!(out, CycleOutcome::Stayed, "{log}");
    assert!(a.live_is("work"), "{log}");
    set("work", rd(100.0, 20.0, None));
    let (out, log) = cycle_after(&a, &mut c, 60);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("aa"), "{log}");
}

/// The other rotator already uses the only alternative above the ceiling.
/// That preference still yields to keeping the fallback last.
#[test]
fn a_plan_login_live_elsewhere_beats_the_fallback_above_the_ceiling() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    let (_lock, _env, mut c) = naming(&a, "spare");
    c.settings.shared_live = SharedLive::of(Some(dir.path()));
    given(full(), rd(20., 99., None), full(), rd(1., 96., None));
    let (out, log) = cycle_after(&a, &mut c, 60);
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(a.live_is("aa"), "{log}");
}
