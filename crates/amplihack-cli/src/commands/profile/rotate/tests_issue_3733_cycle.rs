//! Issue #3733: the live login is spent, no plan login has room, and the
//! only usable credit login has a session running from its own folder. The
//! swap stays refused (it would move a login file into the live folder under
//! the running session), and new launches use the credit login through the
//! default pointer instead. The pointer ends at the rotator's next move.
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` and the fleet of
//! `tests_issue_2910_fixture`. Nothing starts, and no real HOME is touched.

use super::*;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_msg::KEY_CREDIT_SESSION;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::alerts;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::tests_swap::{CREDS, ino_at};
use crate::commands::profile::{ProfileName, pointer};

/// A reading at 100% (`full`) or with room.
fn reading(full: bool) -> Probed {
    reading_at(if full { 100.0 } else { 10.0 })
}

/// A session reading at `session`%: exhausted at 100%, measured below it.
fn reading_at(session: f64) -> Probed {
    let full = session >= 100.0;
    let reset = Some(clock() + 86_400);
    Probed {
        reading: if full {
            Reading::Exhausted {
                session: Some(session),
                week: Some(30.0),
            }
        } else {
            Reading::Measured {
                session,
                week: 30.0,
            }
        },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: 30.0,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

/// One cycle through the real process scan: `work` live, `spare` full
/// unless `spare_room`, every credit login with room.
fn cycle(f: &Fleet, mode: Mode, live_room: bool, spare_room: bool) -> CycleOutcome {
    cycle_live(f, mode, reading(!live_room), spare_room)
}

/// [`cycle`] with the live login's reading given.
fn cycle_live(f: &Fleet, mode: Mode, live: Probed, spare_room: bool) -> CycleOutcome {
    let credit = [("credit-a", reading(false)), ("credit-b", reading(false))];
    let mut table = vec![("spare", reading(!spare_room))];
    table.extend(credit);
    run_tuned(f, reporter(), live, &table, &[], mode, &|ctx| {
        ctx.scan = scan_system
    })
}

/// The T1 host: `work` live, spent and blocked; `spare` full; `credit-a`
/// the only credit login, with a session running from its own folder.
/// Each name in `extra` is another credit login, with no session.
fn host(extra: &[&str]) -> (Fleet, Table) {
    let mut names = vec!["credit-a"];
    names.extend(extra);
    let f = fleet(&names, &[]);
    names.iter().for_each(|n| f.mark_overflow(n));
    f.block("work", "spend_limit", clock() + 86_400);
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "credit-a");
    (f, t)
}

/// The bytes and inode of a profile's login file.
fn login_file(f: &Fleet, who: &str) -> (Vec<u8>, Option<u64>) {
    let path = f.e.root.join(who).join(CREDS);
    (fs::read(&path).unwrap(), ino_at(&path))
}

fn pointed(f: &Fleet) -> Option<ProfileName> {
    pointer::read(&f.e.root).unwrap()
}

#[test]
fn t1_new_launches_use_the_in_use_credit_login_and_its_file_stays() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    assert_eq!(before.1, Some(f.inodes["credit-a"]));
    assert_eq!(pointed(&f), None);
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// Past every window the first cycle read, so its full readings of `spare`
/// no longer count against a new one with room.
fn next_window() {
    set_clock(clock() + 2 * 86_400);
}

fn marker(f: &Fleet) -> Option<String> {
    f.e.rs.load_ledger().unwrap().unwrap().credit_pointed
}

/// T1, then a cycle in which `spare` has room: the swap is the rotator's
/// next move, so the pointer and the marker are cleared and a new launch
/// resolves to `~/.claude` again. `credit-a` is never the swap target (T6).
#[test]
fn t2_the_next_swap_ends_the_pointer_and_never_moves_the_credit_login() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(marker(&f).as_deref(), Some("credit-a"), "{}", f.log());
    next_window();
    let outcome = cycle(&f, Mode::Watch, false, true);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
}

/// A stay on a live login with room is also a move that ends the pointer.
#[test]
fn t2_a_stay_with_room_ends_the_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.remove("work");
    f.e.rs.save_ledger(&l).unwrap();
    let outcome = cycle(&f, Mode::Watch, true, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}

/// T3: the live login with room (no block), or a plan login with room,
/// leaves the pointer absent and the credit login's file as it was.
#[test]
fn t3_room_on_the_live_or_a_plan_login_writes_no_pointer() {
    for (live_room, spare_room) in [(true, false), (false, true)] {
        let (f, t) = host(&[]);
        let _proc = override_proc_root(&t.root);
        if live_room {
            let mut l = f.e.rs.load_ledger().unwrap().unwrap();
            l.overflow_blocked.remove("work");
            f.e.rs.save_ledger(&l).unwrap();
        }
        let before = login_file(&f, "credit-a");
        cycle(&f, Mode::Watch, live_room, spare_room);
        let log = f.log();
        assert_eq!(pointed(&f), None, "{log}");
        assert_eq!(marker(&f), None, "{log}");
        assert_eq!(login_file(&f, "credit-a"), before, "{log}");
        assert!(!f.live_is("credit-a"), "{log}");
    }
}

/// T3: a second, free credit login is swapped onto as before; no pointer.
#[test]
fn t3_a_free_second_credit_login_is_swapped_onto_and_no_pointer_is_written() {
    let (f, t) = host(&["credit-b"]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit-b"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
}

/// T3: a pointer a person set is left as it was by the stuck cycle, and is
/// not cleared by a later swap, since the rotator did not write it.
#[test]
fn t3_a_pointer_set_by_hand_is_never_changed_or_cleared() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    pointer::write(&f.e.root, &name("spare")).unwrap();
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("spare")), "{}", f.log());
    assert_eq!(marker(&f), None, "{}", f.log());
    assert_eq!(login_file(&f, "credit-a"), before, "{}", f.log());
    next_window();
    let outcome = cycle(&f, Mode::Watch, false, true);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert_eq!(pointed(&f), Some(name("spare")), "{log}");
}

/// T4: a dry run in the T1 setup writes no pointer and moves no file.
#[test]
fn t4_a_dry_run_writes_no_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::DryRun, false, false);
    let log = f.log();
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// T5 and T6: the first stuck cycle writes one ALERT line, and an identical
/// second cycle writes none. Neither selects `credit-a` as a swap target.
#[test]
fn t5_one_line_for_the_occurrence_and_none_on_an_identical_cycle() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    assert_eq!(cycle(&f, Mode::Watch, false, false), CycleOutcome::Alerted);
    let first = f.log();
    assert_eq!(alerts(&first).len(), 1, "{first}");
    assert_eq!(cycle(&f, Mode::Watch, false, false), CycleOutcome::Alerted);
    let second = f.log();
    assert_eq!(alerts(&second).len(), 1, "{second}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{second}");
    assert_eq!(login_file(&f, "credit-a"), before, "{second}");
    assert!(f.live_is("work"), "{second}");
}

/// T1, then the credit login gets a spend block while the live login is
/// still spent and no plan login has room. The cycle still alerts, but the
/// pointer and the marker are cleared in that cycle, so new launches stop
/// going to a credit login that no longer answers. Its file is not moved.
#[test]
fn t7_a_spend_block_on_the_pointed_credit_login_ends_the_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    f.block("credit-a", "spend_limit", clock() + 86_400);
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// Lifts the live login's spend block that [`host`] sets.
fn unblock_live(f: &Fleet) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.remove("work");
    f.e.rs.save_ledger(&l).unwrap();
}

/// The kind of the advisory ALERT the ledger records.
fn advisory_kind(f: &Fleet) -> Option<String> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.advisory_alert
        .map(|k| k.split(':').next().unwrap().to_string())
}

/// The live login with no spend block, read fresh at 97%: past the default
/// `--session-at` of 95%, so the cycle alerts, but below 100%, so the ALERT
/// is advisory and the cycle is a stay with room. That stay is a move that
/// ends the arrangement, so the cycle never points at the credit login: no
/// pointer, no marker, and the ALERT it records is the `session running`
/// one, not the credit-pointer one.
#[test]
fn t9_a_live_login_near_its_limit_but_below_100_gets_no_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    unblock_live(&f);
    let before = login_file(&f, "credit-a");
    let outcome = cycle_live(&f, Mode::Watch, reading_at(97.0), false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Stayed, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(
        advisory_kind(&f).as_deref(),
        Some(KEY_CREDIT_SESSION),
        "{log}"
    );
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// T1, then the live login's block is lifted and it reads 97%: it has room,
/// so the pointer the rotator wrote ends in that cycle.
#[test]
fn t9_a_pointer_ends_when_the_live_login_reads_below_100_unblocked() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    unblock_live(&f);
    let outcome = cycle_live(&f, Mode::Watch, reading_at(97.0), false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Stayed, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}

/// The live login at 97% with a spend block has no room: the pointer is
/// written and survives the cycle, which is a hard ALERT, not a stay.
#[test]
fn t9_a_blocked_live_login_below_100_keeps_the_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    let outcome = cycle_live(&f, Mode::Watch, reading_at(97.0), false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(marker(&f).as_deref(), Some("credit-a"), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
}

/// `profile switch --none` after T1 removes the pointer and the marker. A
/// pointer a person then writes by hand naming the same credit login is the
/// person's: a launch does not take it for the rotator's, and the next swap
/// leaves it in place. Before the fix the marker survived the release, so
/// that pointer was taken for the rotator's and cleared by the swap.
#[test]
fn t11_switch_none_clears_the_marker_so_a_later_hand_pointer_is_the_persons() {
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    use crate::commands::profile::rotate::switch::release;
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(marker(&f).as_deref(), Some("credit-a"), "{}", f.log());
    let released = release(&f.e.store).unwrap();
    assert!(released.default);
    assert_eq!(pointed(&f), None);
    assert_eq!(marker(&f), None);
    pointer::write(&f.e.root, &name("credit-a")).unwrap();
    assert_eq!(rotator_pointed(&f.e.root), None);
    next_window();
    let outcome = cycle(&f, Mode::Watch, false, true);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
}

/// `profile switch --none` does not stop the rotator. While the case still
/// holds, the next alerting cycle finds no pointer and writes it again, with
/// its marker, and still moves no login file. The how-to says so.
#[test]
fn t11_after_switch_none_an_alerting_cycle_points_again() {
    use crate::commands::profile::rotate::switch::release;
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    release(&f.e.store).unwrap();
    assert_eq!((pointed(&f), marker(&f)), (None, None));
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(marker(&f).as_deref(), Some("credit-a"), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// What a pointing cycle writes is what every reader takes: the launch's
/// reader (`rotator_pointed`) and the usage-limit wait's (`Watch`), which
/// also blocks on the pointer file. The recipe behaviour test
/// (`tests/issue_3733_recipe_credit.rs`) writes a trimmed ledger from
/// `tests/fixtures/issue_3733_rotator_ledger.json`; every field it holds is
/// checked against the ledger this cycle saved, and the fixture is read back
/// through the same reader, so a change to the ledger's format fails here.
#[test]
fn t12_the_rotators_own_ledger_feeds_the_launch_and_the_wait() {
    use crate::commands::profile::limit_wait::fingerprint::Watch;
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    const FIXTURE: &str = include_str!("../../../../tests/fixtures/issue_3733_rotator_ledger.json");
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(
        rotator_pointed(&f.e.root),
        Some(name("credit-a")),
        "{}",
        f.log()
    );
    let watch = Watch::new(Some(&f.e.store), None, None, Some(&f.e.home));
    assert_eq!(watch.credit_pointer(), Some(name("credit-a")));
    assert!(watch.files().contains(&(f.e.root.clone(), ".default")));

    let saved: serde_json::Value =
        serde_json::from_slice(&fs::read(f.e.rs.dir.join("ledger.json")).unwrap()).unwrap();
    let fixture: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    for key in fixture.as_object().unwrap().keys() {
        assert!(
            saved.get(key).is_some(),
            "the rotator's ledger has no `{key}`"
        );
    }
    assert_eq!(saved["credit_pointed"], "credit-a");
    assert_eq!(saved["version"], fixture["version"]);

    f.e.rs.write("ledger.json", FIXTURE.as_bytes()).unwrap();
    fs::create_dir_all(f.e.root.join("Y")).unwrap();
    pointer::write(&f.e.root, &name("Y")).unwrap();
    assert_eq!(rotator_pointed(&f.e.root), Some(name("Y")));
}

/// A person who runs `profile switch` onto the credit login the rotator
/// pointed at owns the pointer from then on: the switch clears the marker,
/// so recipe steps skip that pointer (#3406) and the next swap leaves it.
#[cfg(target_os = "linux")]
mod hand_switch {
    use crate::commands::profile::pointer;
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    use crate::commands::profile::rotate::tests_swap::{env, n};
    use crate::commands::profile::rotate::tests_switch::switch;

    #[test]
    fn t8_a_hand_switch_onto_the_pointed_login_makes_the_pointer_the_persons() {
        let e = env();
        let mut l = e.rs.load_ledger().unwrap().unwrap_or_default();
        l.credit_pointed = Some("spare".into());
        e.rs.save_ledger(&l).unwrap();
        pointer::write(&e.root, &n("spare")).unwrap();
        assert_eq!(rotator_pointed(&e.root), Some(n("spare")));

        switch(&e, "spare").unwrap();

        assert_eq!(pointer::read(&e.root).unwrap(), Some(n("spare")));
        assert_eq!(e.rs.load_ledger().unwrap().unwrap().credit_pointed, None);
        assert_eq!(rotator_pointed(&e.root), None);
    }

    /// An interactive launch's usage-limit wait follows a pointer a person
    /// set, but not the rotator's temporary credit pointer (#3406): it
    /// watches `~/.claude` instead.
    #[test]
    fn t10_an_interactive_wait_skips_the_rotators_pointer() {
        use crate::commands::profile::supervise_gate::default_profile_with;
        let e = env();
        pointer::write(&e.root, &n("spare")).unwrap();
        assert_eq!(default_profile_with(&e.store, None, true), Some(n("spare")));
        let mut l = e.rs.load_ledger().unwrap().unwrap_or_default();
        l.credit_pointed = Some("spare".into());
        e.rs.save_ledger(&l).unwrap();
        assert_eq!(default_profile_with(&e.store, None, true), None);
    }
}
