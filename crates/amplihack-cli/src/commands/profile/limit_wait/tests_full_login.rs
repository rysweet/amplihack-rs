//! Issue #3754: a swap onto a full login ends the wait `login full`, with no
//! retry, so the caller can start that login's own wait.
//!
//! Two layers are pinned here. The wait itself (`wait::wait`, on the fake
//! `WaitDeps` of `tests_wait`): which change ends it `login full`, that the
//! rotator's capacity is read once more first (issue #3124), and that a
//! change the gate holds back for any other reason still keeps the wait. And
//! the real readers (`full_login::full_login` and `recorded_limit`) on a
//! temporary profile root: only a readable rotate ledger naming another
//! login with no room is a full login, and the swap record names its limit.
//!
//! Wired from `limit_wait/mod.rs` with `#[cfg(test)] mod tests_full_login;`.

use super::fingerprint::Source;
use super::full_login::{full_login, recorded_limit};
use super::plan::{Bound, after_full_login, plan_capacity, plan_login_change};
use super::tests_fingerprint::{env, private, rotate_ledger};
use super::tests_wait::{Fake, T0, plan_in};
use super::wait::{End, wait};
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

// --- the wait ---------------------------------------------------------------

/// A wait whose fingerprint moves at `at`, held back by the room gate.
fn held_back_at(at: i64) -> Fake {
    let mut f = Fake::new();
    f.prints = vec![(0, Some(1)), (at, Some(2))];
    f.change_room_from = None;
    f
}

#[test]
fn a_change_to_a_full_login_ends_the_wait_with_no_retry() {
    let mut f = held_back_at(30);
    f.full_from = Some(30);
    let end = wait(&plan_in(3600, Bound::ResetMargin), &mut f);
    assert_eq!(end, End::LoginFull);
    assert!(!end.said_try_now(), "a full login claims nothing");
    assert_eq!(end.as_str(), "login full");
    assert_eq!(f.elapsed(), 30, "it ends at the write that moved the login");
}

#[test]
fn the_named_login_key_also_ends_it_on_a_full_login() {
    let mut f = Fake::new();
    f.change_room_from = None;
    f.login_changed_from = Some(45);
    f.full_from = Some(45);
    let end = wait(&plan_in(3600, Bound::ResetMargin), &mut f);
    assert_eq!((end, f.elapsed()), (End::LoginFull, 45));
}

#[test]
fn room_recorded_in_the_same_pass_ends_it_rotator_capacity_instead() {
    let mut f = held_back_at(30);
    f.full_from = Some(30);
    // The pass reads capacity first (read 0 at the start, read 1 at the
    // change), then once more before it would end `login full`.
    f.capacity_from_read = Some(2);
    let end = wait(&plan_in(3600, Bound::ResetMargin), &mut f);
    assert_eq!(end, End::RotatorCapacity);
}

#[test]
fn a_change_held_back_for_any_other_reason_keeps_the_wait() {
    // `full_from` unset is what an unreadable ledger, the same login live
    // and a step off `$HOME/.claude` all answer.
    let mut f = held_back_at(30);
    let end = wait(&plan_in(3600, Bound::ResetMargin), &mut f);
    assert_eq!((end, f.elapsed()), (End::ResetReached, 3600));
    assert!(!f.full_probes.is_empty(), "the question was asked");
}

#[test]
fn a_change_the_gate_lets_through_never_asks_about_a_full_login() {
    let mut f = held_back_at(30);
    f.change_room_from = Some(0);
    f.full_from = Some(0);
    let end = wait(&plan_in(3600, Bound::ResetMargin), &mut f);
    assert_eq!(end, End::LoginChanged);
    assert!(f.full_probes.is_empty(), "{:?}", f.full_probes);
}

#[test]
fn a_wait_that_sees_no_change_never_asks() {
    let mut f = Fake::new();
    f.full_from = Some(0);
    let end = wait(&plan_in(600, Bound::ResetMargin), &mut f);
    assert_eq!(end, End::ResetReached);
    assert!(f.full_probes.is_empty());
}

// --- the deadline of the new login's wait -----------------------------------

#[test]
fn the_new_wait_ends_at_the_earlier_of_its_logins_reset_and_the_old_deadline() {
    let old = plan_in(3600, Bound::ResetMargin);
    let earlier = after_full_login(old, Some(T0 + 600), T0);
    assert_eq!(earlier.until, Some(T0 + 600 + 120));
    assert_eq!(earlier.reset, Some(T0 + 600));
    assert_eq!(earlier.bound, Bound::ResetMargin);
    assert_eq!(earlier.kind, old.kind);
    // Issue #3757: each of these keeps the old deadline, and is marked so.
    for (login_reset, case) in [
        (Some(T0 + 7200), "later"),
        (None, "none recorded"),
        (Some(T0 - 1), "passed"),
    ] {
        let kept = after_full_login(old, login_reset, T0);
        assert_eq!(
            (kept.until, kept.bound, kept.kind, kept.reset),
            (old.until, old.bound, old.kind, old.reset),
            "{case}"
        );
        assert!(kept.is_inherited(), "{case}");
    }
    let open = plan_capacity(T0, None);
    let timed = after_full_login(open, Some(T0 + 600), T0);
    assert_eq!(
        timed.until,
        Some(T0 + 720),
        "a recorded reset is a deadline"
    );
    assert_eq!(
        after_full_login(open, None, T0).until,
        None,
        "and nothing else"
    );
    let change = plan_login_change();
    assert_eq!(after_full_login(change, Some(T0 + 600), T0), change);
}

// --- the readers ------------------------------------------------------------

fn anchor(login: &str) -> Option<(Source, String)> {
    Some((Source::Cycle, login.to_string()))
}

#[test]
fn a_readable_ledger_naming_another_login_with_no_room_is_a_full_login() {
    let e = env();
    let home = e.home_watch();
    let reset = plan_in(3600, Bound::ResetMargin);
    for room in [Some(false), None] {
        e.rotator_cycle_room("b", 1, None, "swapped", false, room);
        assert_eq!(
            full_login(&reset, &home, &anchor("a")).as_deref(),
            Some("b"),
            "{room:?}"
        );
    }
    e.rotator_cycle_room("b", 1, None, "stayed", false, Some(false));
    assert_eq!(
        full_login(&reset, &home, &anchor("a")).as_deref(),
        Some("b")
    );
    let open = plan_capacity(T0, None);
    assert_eq!(full_login(&open, &home, &anchor("a")).as_deref(), Some("b"));
}

#[test]
fn room_the_same_login_or_no_anchor_is_not_a_full_login() {
    let e = env();
    let home = e.home_watch();
    let reset = plan_in(3600, Bound::ResetMargin);
    e.rotator_cycle_room("b", 1, None, "swapped", false, Some(true));
    assert_eq!(full_login(&reset, &home, &anchor("a")), None, "room");
    e.rotator_cycle_room("b", 1, None, "swapped", false, Some(false));
    assert_eq!(full_login(&reset, &home, &anchor("b")), None, "same login");
    assert_eq!(full_login(&reset, &home, &None), None, "no anchor");
    let swap = Some((Source::Swap, "a".to_string()));
    assert_eq!(full_login(&reset, &home, &swap), None, "another file");
}

#[test]
fn an_unreadable_or_missing_ledger_is_not_a_full_login() {
    let e = env();
    let home = e.home_watch();
    let reset = plan_in(3600, Bound::ResetMargin);
    assert_eq!(full_login(&reset, &home, &anchor("a")), None, "missing");
    private(&rotate_ledger(e.store.root()), "{not json");
    assert_eq!(full_login(&reset, &home, &anchor("a")), None, "not JSON");
    private(
        &rotate_ledger(e.store.root()),
        r#"{"version":2,"live":"b","last_cycle":{"at":1,"outcome":"swapped","live_room":false}}"#,
    );
    assert_eq!(full_login(&reset, &home, &anchor("a")), None, "version");
}

#[test]
fn a_login_change_wait_or_a_step_off_home_claude_never_has_a_full_login() {
    let e = env();
    e.rotator_cycle_room("b", 1, None, "swapped", false, Some(false));
    let change = plan_login_change();
    assert_eq!(full_login(&change, &e.home_watch(), &anchor("a")), None);
    let reset = plan_in(3600, Bound::ResetMargin);
    assert_eq!(full_login(&reset, &e.profile("p"), &anchor("a")), None);
}

fn swap_record(root: &Path, live: &str, session: u8, week: u8, overflow: &str) {
    private(
        &root.join(".auto-switch.d").join("rotate").join("swap.json"),
        &format!(
            r#"{{"seq":1,"live_login":"{live}","from_login":"a","swapped_at":10,"reading":{{"session":{session},"week":{week},"measured_at":5}}{overflow}}}"#
        ),
    );
}

#[test]
fn the_swap_record_names_the_new_logins_limit() {
    let e = env();
    let root = e.store.root();
    let now = T0;
    assert_eq!(recorded_limit(Some(root), "b", now), None, "no record");
    swap_record(root, "b", 95, 40, "");
    assert_eq!(
        recorded_limit(Some(root), "b", now),
        Some(LimitKind::Session)
    );
    assert_eq!(recorded_limit(Some(root), "c", now), None, "another login");
    assert_eq!(recorded_limit(None, "b", now), None, "no root");
    swap_record(root, "b", 100, 100, "");
    assert_eq!(
        recorded_limit(Some(root), "b", now),
        Some(LimitKind::Weekly)
    );
    let blocked = r#","overflow":{"tier":2,"spend_block":true}"#;
    swap_record(root, "b", 0, 100, blocked);
    assert_eq!(recorded_limit(Some(root), "b", now), Some(LimitKind::Spend));
    let open = r#","overflow":{"tier":2,"spend_block":false}"#;
    swap_record(root, "b", 0, 40, open);
    assert_eq!(
        recorded_limit(Some(root), "b", now),
        Some(LimitKind::Session)
    );
}
