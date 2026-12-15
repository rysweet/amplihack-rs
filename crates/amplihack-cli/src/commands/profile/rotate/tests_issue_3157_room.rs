//! Issue #3157, the round 11 rulings on ruling 12, with the fixture of
//! `tests_issue_3157.rs`, from which this file is wired: two rotators over
//! one temporary shared directory, the real `run_cycle`, and a stand-in
//! reader. Each test would fail without the change it names.

use super::*;
use crate::commands::profile::usage_parse::UsageWindow;

/// A login with session and week room but one model's week at 95%, above
/// `--week-at` (90), so it has no room in the ranking's meaning.
fn no_model_room() -> Probed {
    let mut p = rd(10.0, 20.0, None);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 95.0,
        resets_text: None,
        resets_at: None,
        observed_at: None,
    }];
    p
}

/// Ruling C: the live login has room, and only `aa`, live in the first
/// rotator, has the upgrade margin (`bb` and `spare` are short of it). The
/// second rotator stays, in the one-shot cycle and in the watch walk, which
/// reads `aa` once `bb` and `spare` show no room.
#[test]
fn an_upgrade_onto_a_login_live_elsewhere_is_a_stay() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("work", upgradable());
    set("bb", rd(50.0, 20.0, None));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Stayed,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("work"), "{}", log_of(&a.e));

    set("bb", rd(90.0, 20.0, None));
    set("spare", rd(100.0, 100.0, None));
    assert_eq!(
        watch_cycle(&a, Some(dir.path())),
        CycleOutcome::Stayed,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("work"), "{}", log_of(&a.e));
}

/// The same upgrade without the record goes ahead, so the stay above turns
/// on the record.
#[test]
fn the_same_upgrade_goes_ahead_without_the_record() {
    let (a, _) = pair();
    let dir = shared();
    table(upgradable());
    set("bb", rd(50.0, 20.0, None));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// Minor 1: `bb`, live in no other rotator, has no model room, so it has no
/// room in the meaning `target::order` uses. `aa`, live in the first
/// rotator, has room, so the second takes `aa`, as the ranking puts it
/// first. The lifetime preference used to leave `aa` out here.
#[test]
fn a_login_live_elsewhere_with_room_is_taken_before_one_without_model_room() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("bb", no_model_room());
    set("spare", rd(100.0, 100.0, None));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// Minor 3, the walk order: `aa` has more room than `bb` and comes first by
/// name, but the first rotator records it as live. The second rotator's
/// watch walk, not due, reads `bb` first and upgrades to it, though `bb`
/// has less room. Read first, `aa` would end the walk in a stay.
#[test]
fn a_watch_walk_not_due_reads_a_login_live_elsewhere_after_one_with_less_room() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("work", upgradable());
    set("bb", rd(30.0, 20.0, None));
    assert_eq!(
        watch_cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// Issue #3860 with ruling 12. The live login is spent, `spare` too, and
/// `aa` and `bb` are above `--target-week-max` (95) with session room, so
/// the move is onto weekly room above the ceiling. `aa` has more room, but
/// the first rotator records it as live, so the second takes `bb`. Without
/// the record it takes `aa`. With `aa` under the ceiling and live in the
/// first rotator, the second still takes `aa` before `bb` above it: the
/// record applies within each kind of #3860's order and does not reorder
/// the kinds.
#[test]
fn above_the_ceiling_a_login_live_elsewhere_ranks_after_one_with_less_room() {
    let second = |record: bool, aa: Probed| {
        let (a, b) = pair();
        let dir = shared();
        if record {
            b_goes_live_on_aa(&b, dir.path());
        }
        table(rd(100.0, 50.0, None));
        set("aa", aa);
        set("bb", rd(40.0, 97.0, None));
        set("spare", rd(100.0, 100.0, None));
        let out = cycle(&a, Some(dir.path()));
        assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&a.e));
        a
    };
    let a = second(true, rd(10.0, 97.0, None));
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
    let a = second(false, rd(10.0, 97.0, None));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
    let a = second(true, rd(10.0, 20.0, None));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}
