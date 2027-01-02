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

/// All plans are above the week ceiling. The original target's entry call
/// accepts it just as another rotator publishes it. The watch has also read
/// the spare, but its usage reading alone need not settle model entry.
fn late_record_after_limit(spare_has_week: bool, expected: &str) {
    use crate::commands::profile::rotate::settings::HostModels;
    use crate::commands::profile::rotate::spend_blocks::SESSION_LIMIT;
    use crate::commands::profile::usage_cmd::CallReply;
    use amplihack_utils::limit_model::LimitModel;

    let a = fleet(&["aa"], &[]);
    let dir = shared();
    a.limit("work", SESSION_LIMIT, clock() + 3600);
    set("work", rd(78.0, 97.0, None));
    set("aa", rd(10.0, 97.0, None));
    let mut spare = rd(40.0, 97.0, None);
    if spare_has_week {
        spare.windows.week_models.push(UsageWindow {
            label: "Opus".into(),
            used_percentage: 10.0,
            resets_text: None,
            resets_at: None,
            observed_at: None,
        });
    }
    set("spare", spare);

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(&a, Some(dir.path()));
    c.settings.models = HostModels::of(&[LimitModel::Opus]);
    c.entry_check = Some(|ctx, who, _, _, _| {
        assert_eq!(ctx.limited.get(&name("work")), Some(&SESSION_LIMIT));
        assert_eq!(who.as_str(), "aa", "no entry call on the replacement");
        let dir = ctx.settings.shared_live.dir().unwrap();
        shared_live::write(dir, "other.json", Some("aa"), clock()).unwrap();
        CallReply::Accepted
    });
    let outcome = run_cycle(&mut c, Mode::Watch).unwrap();
    assert!(dir.path().join("other.json").is_file(), "{}", a.log());
    assert_eq!(outcome, CycleOutcome::Swapped, "{}", a.log());
    assert!(a.live_is(expected), "expected {expected}, {}", a.log());
}

#[test]
fn late_record_after_limit_keeps_the_enterable_target_when_the_spare_needs_a_call() {
    late_record_after_limit(false, "aa");
}

#[test]
fn late_record_after_limit_takes_the_spare_when_its_reading_covers_the_model() {
    late_record_after_limit(true, "spare");
}
