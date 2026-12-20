//! Issue #3733: the live login is spent, no plan login has room, and the
//! only usable credit login has a session running from its own folder. The
//! swap stays refused (it would move a login file into the live folder under
//! the running session), and new launches use the credit login through the
//! default pointer instead. The pointer ends at the rotator's next move.
//!
//! Issue #3988: that holds only on a host where no link can be made (such a
//! host cannot swap either); elsewhere the move onto the credit login leaves
//! a link in its folder. The tests below choose the host with [`linkable`].
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` and the fleet of
//! `tests_issue_2910_fixture`. Nothing starts, and no real HOME is touched.

use super::*;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_msg::KEY_CREDIT_SESSION;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::alerts;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
use crate::commands::profile::rotate::tests_swap::{CREDS, ino_at};
use crate::commands::profile::usage_cmd::CallAnswer;
use crate::commands::profile::{ProfileName, pointer};
use std::time::Duration;

/// A reading at 100% (`full`) or with room.
fn reading(full: bool) -> Probed {
    reading_at(if full { 100.0 } else { 10.0 })
}

/// A session reading at `session`%: exhausted at 100%, measured below it.
fn reading_at(session: f64) -> Probed {
    reading_until(session, clock() + 86_400)
}

/// [`reading_at`], with both windows resetting at `reset`.
fn reading_until(session: f64, reset: i64) -> Probed {
    let full = session >= 100.0;
    let reset = Some(reset);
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
    cycle_read(f, mode, live, reading(!spare_room), &|_| {})
}

/// The accepted-call check with every call declined.
fn declined(_: &Ctx, _: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    CallAnswer::Declined
}

/// One cycle with the live login's and `spare`'s readings given, every
/// credit call accepted, and `tune` applied to the context after the real
/// process scan is set.
fn cycle_read(
    f: &Fleet,
    mode: Mode,
    live: Probed,
    spare: Probed,
    tune: &dyn Fn(&mut Ctx),
) -> CycleOutcome {
    let credit = [("credit-a", reading(false)), ("credit-b", reading(false))];
    let mut table = vec![("spare", spare)];
    table.extend(credit);
    run_tuned(f, reporter(), live, &table, &[], mode, &|ctx| {
        ctx.scan = scan_system;
        ctx.call_check = Some(accepted);
        ctx.exchange = exchange();
        tune(ctx);
    })
}

thread_local! {
    /// Issue #3988: whether the host can make a link. Only a host that
    /// cannot keeps a session's profile out and points at it; such a host
    /// also cannot swap, so a test whose later cycle swaps calls
    /// [`linkable`] before it.
    static LINKABLE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn exchange() -> std::sync::Arc<dyn crate::commands::profile::auto_switch::kit::LoginExchange> {
    use crate::commands::profile::auto_switch::kit::FakeExchange;
    if LINKABLE.with(std::cell::Cell::get) {
        FakeExchange::working()
    } else {
        FakeExchange::absent()
    }
}

/// From the next cycle on, the host can make a link (and swap).
fn linkable() {
    LINKABLE.with(|c| c.set(true));
}

/// The T1 host: `work` live and spent, with a spend limit event its next
/// cycle reads (issue #3997); `spare` full; `credit-a` the only credit
/// login, with a session running from its own folder. Each name in `extra`
/// is another credit login, with no session.
fn host(extra: &[&str]) -> (Fleet, Table) {
    host_with(extra, true)
}

/// [`host`], with the spend limit event on `work` only when `limited`.
fn host_with(extra: &[&str], limited: bool) -> (Fleet, Table) {
    LINKABLE.with(|c| c.set(false));
    let mut names = vec!["credit-a"];
    names.extend(extra);
    let f = fleet(&names, &[]);
    names.iter().for_each(|n| f.mark_overflow(n));
    if limited {
        f.limit("work", SPEND_LIMIT, clock() + 86_400);
    }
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

/// Finding 1 of the review at 559dcf1e: the other plan login read at 97% of
/// its session, below 100% but with no session room by the margin. The
/// overflow rule would move onto a free credit login here, so the cycle
/// points new launches at the one in use.
#[test]
fn t1_a_plan_login_at_97_percent_of_its_session_still_gets_the_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    let outcome = cycle_read(&f, Mode::Watch, reading(true), reading_at(97.0), &|_| {});
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(marker(&f).as_deref(), Some("credit-a"), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// The overflow wait applies to the pointer as it does to a move onto a
/// free credit login: with the plan logins' windows resetting inside it,
/// neither the free second credit login is taken nor the pointer written.
#[test]
fn t1_the_overflow_wait_holds_the_pointer_as_it_holds_a_move() {
    for extra in [&[][..], &["credit-b"][..]] {
        let (f, t) = host(extra);
        let _proc = override_proc_root(&t.root);
        let soon = clock() + 60;
        let outcome = cycle_read(
            &f,
            Mode::Watch,
            reading_until(100.0, soon),
            reading_until(100.0, soon),
            &|_| {},
        );
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert_eq!(pointed(&f), None, "{log}");
        assert_eq!(marker(&f), None, "{log}");
        assert!(f.live_is("work"), "{log}");
    }
}

/// Finding 5: a credit login whose sign-in has ended, or ends inside
/// `--sign-in-end-margin`, is not usable, so no pointer names it.
#[test]
fn t1_a_credit_login_whose_sign_in_ends_gets_no_pointer() {
    use crate::commands::profile::sign_in_end::utc;
    use crate::commands::profile::tests_sign_in_end::StandIn;
    // An end time is read only as a date of this era.
    set_clock(chrono::Utc::now().timestamp());
    // The last end is far ahead: that login is usable and gets the pointer.
    for (end, points) in [(-60, false), (60, false), (30 * 86_400, true)] {
        let end = clock() + end;
        let (f, t) = host(&[]);
        let _proc = override_proc_root(&t.root);
        let stand_in = StandIn::new();
        stand_in.answer("credit-a", &utc(Some(end)));
        let claude = stand_in.claude();
        let outcome = cycle_read(&f, Mode::Watch, reading(true), reading(true), &|ctx| {
            ctx.sign_in_claude = claude.clone();
        });
        let log = f.log();
        let want = points.then(|| name("credit-a"));
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert_eq!(pointed(&f), want, "{log}");
        assert_eq!(marker(&f), want.map(|n| n.to_string()), "{log}");
        assert!(f.live_is("work"), "{log}");
    }
}

/// Past every window the first cycle read, so its full readings of `spare`
/// no longer count against a new one with room.
fn next_window() {
    set_clock(clock() + 2 * 86_400);
}

/// The login the rotator's record beside the pointer names.
fn marker(f: &Fleet) -> Option<String> {
    pointer::rotator::read(&f.e.root)
        .unwrap()
        .map(|n| n.to_string())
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
    linkable();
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
    // The first cycle read the limit event; the second has none.
    let outcome = cycle(&f, Mode::Watch, true, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Stayed, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}

/// T3: the live login with room (no limit event), or a plan login with room,
/// leaves the pointer absent and the credit login's file as it was.
#[test]
fn t3_room_on_the_live_or_a_plan_login_writes_no_pointer() {
    for (live_room, spare_room) in [(true, false), (false, true)] {
        let (f, t) = host_with(&[], !live_room);
        let _proc = override_proc_root(&t.root);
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
/// This is the intended outcome of the case in the issue's body: the
/// overflow rule takes a free credit login before any pointer is written.
#[test]
fn t3_a_free_second_credit_login_is_swapped_onto_and_no_pointer_is_written() {
    let (f, t) = host(&["credit-b"]);
    let _proc = override_proc_root(&t.root);
    // Issue #3988: on a host that can make a link, the session on
    // `credit-a` keeps nothing out; the move leaves a link in the incoming
    // folder and no pointer is written.
    linkable();
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    let to = ["credit-a", "credit-b"]
        .into_iter()
        .find(|who| f.live_is(who))
        .expect("a credit login is live");
    assert!(
        crate::commands::profile::rotate::swap_check::credit_linked(&f.e.root.join(to).join(CREDS)),
        "{log}"
    );
    assert_eq!(pointed(&f), None, "{log}");
    assert!(!log.contains("(link not possible)"), "{log}");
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
    linkable();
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

/// T1, then a spend limit event names the credit login while the live login
/// is still spent and no plan login has room. The cycle still alerts, but the
/// pointer and the marker are cleared in that cycle, so new launches stop
/// going to a credit login that no longer answers. Its file is not moved.
#[test]
fn t7_a_spend_limit_event_on_the_pointed_credit_login_ends_the_pointer() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    f.limit("credit-a", SPEND_LIMIT, clock() + 86_400);
    let outcome = cycle(&f, Mode::Watch, false, false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// The kind of the advisory ALERT the ledger records.
fn advisory_kind(f: &Fleet) -> Option<String> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.advisory_alert
        .map(|k| k.split(':').next().unwrap().to_string())
}

/// The live login with no limit event, read fresh at 97%: past the default
/// `--session-at` of 95%, so the cycle alerts, but below 100%, so the ALERT
/// is advisory and the cycle is a stay with room. That stay is a move that
/// ends the arrangement, so the cycle never points at the credit login: no
/// pointer, no marker, and the ALERT it records is the `session running`
/// one, not the credit-pointer one.
#[test]
fn t9_a_live_login_near_its_limit_but_below_100_gets_no_pointer() {
    let (f, t) = host_with(&[], false);
    let _proc = override_proc_root(&t.root);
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

/// T1, then a cycle with no limit event in which the live login reads 97%:
/// it has room, so the pointer the rotator wrote ends in that cycle.
#[test]
fn t9_a_pointer_ends_when_the_live_login_reads_below_100_with_no_event() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    let outcome = cycle_live(&f, Mode::Watch, reading_at(97.0), false);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Stayed, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}

/// The live login at 97% with a spend limit event has no room: the pointer is
/// written and survives the cycle, which is a hard ALERT, not a stay.
#[test]
fn t9_a_limited_live_login_below_100_keeps_the_pointer() {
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

/// Issue #3997 (R5): the pointer is written only for a credit login whose
/// call was accepted in the cycle. With the call declined, the T1 cycle
/// writes no pointer; after T1 wrote one, a cycle whose call on that login
/// is declined clears it and its marker. The login's file is never moved.
#[test]
fn t13_a_declined_call_writes_no_pointer_and_clears_one_held() {
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    let decline = |ctx: &mut Ctx| ctx.call_check = Some(declined);
    cycle_read(&f, Mode::Watch, reading(true), reading(true), &decline);
    assert_eq!((pointed(&f), marker(&f)), (None, None), "{}", f.log());
    cycle(&f, Mode::Watch, false, false);
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    let outcome = cycle_read(&f, Mode::Watch, reading(true), reading(true), &decline);
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!((pointed(&f), marker(&f)), (None, None), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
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
    linkable();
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

/// A real cycle, then a launch: what the pointing cycle writes is what the
/// launch's reader (`rotator_pointed`) takes, and the launch resolves the
/// credit login's folder from it. The usage-limit wait's reader (`Watch`)
/// takes the same login and watches the pointer file.
#[test]
fn t12_a_real_cycle_then_a_launch_runs_on_the_credit_login() {
    use crate::commands::profile::launch_profile_dir_from;
    use crate::commands::profile::limit_wait::fingerprint::Watch;
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    let credit = rotator_pointed(&f.e.root);
    assert_eq!(credit, Some(name("credit-a")), "{}", f.log());
    let store = f.e.store.clone();
    let dir = launch_profile_dir_from(
        None,
        None,
        (false, false, false),
        Some(&f.e.home),
        || Ok(store),
        credit,
    )
    .unwrap();
    assert_eq!(
        dir.map(|d| fs::canonicalize(d).unwrap()),
        Some(fs::canonicalize(f.e.root.join("credit-a")).unwrap())
    );
    let watch = Watch::new(Some(&f.e.store), None, None, Some(&f.e.home));
    assert_eq!(watch.credit_pointer(), Some(name("credit-a")));
    assert!(watch.files().contains(&(f.e.root.clone(), ".default")));
}

/// Finding 6: the record is not in the shared rotate ledger, so an earlier
/// release that loads and saves that ledger leaves the pointer the rotator's.
#[test]
fn t12_saving_the_ledger_keeps_the_rotators_pointer_its_own() {
    use crate::commands::profile::rotate::credit_pointer::rotator_pointed;
    let (f, t) = host(&[]);
    let _proc = override_proc_root(&t.root);
    cycle(&f, Mode::Watch, false, false);
    let ledger = f.e.rs.dir.join("ledger.json");
    let saved: serde_json::Value = serde_json::from_slice(&fs::read(&ledger).unwrap()).unwrap();
    let mut older = saved.as_object().unwrap().clone();
    // The fields an earlier release knows: it saves these and drops the rest.
    let known = ["version", "live", "alert", "account", "login_identity"];
    let known = [&known[..], &["live_credentials"]].concat();
    older.retain(|k, _| known.contains(&k.as_str()));
    f.e.rs
        .write(
            "ledger.json",
            serde_json::to_string(&older).unwrap().as_bytes(),
        )
        .unwrap();
    assert_eq!(rotator_pointed(&f.e.root), Some(name("credit-a")));
    next_window();
    linkable();
    assert_eq!(
        cycle(&f, Mode::Watch, false, true),
        CycleOutcome::Swapped,
        "{}",
        f.log()
    );
    assert_eq!((pointed(&f), marker(&f)), (None, None), "{}", f.log());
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
        pointer::rotator::write(&e.root, &n("spare")).unwrap();
        pointer::write(&e.root, &n("spare")).unwrap();
        assert_eq!(rotator_pointed(&e.root), Some(n("spare")));

        switch(&e, "spare").unwrap();

        assert_eq!(pointer::read(&e.root).unwrap(), Some(n("spare")));
        assert_eq!(pointer::rotator::read(&e.root).unwrap(), None);
        assert_eq!(rotator_pointed(&e.root), None);
    }

    /// `profile rotate status` reports the rotator's pointer only when the
    /// record and the pointer name the same login, as every other reader.
    #[test]
    fn t8_status_reports_the_record_only_with_its_pointer() {
        use crate::commands::profile::rotate::credit_pointer::recorded;
        let e = env();
        pointer::rotator::write(&e.root, &n("spare")).unwrap();
        assert_eq!(recorded(&e.root).unwrap(), None);
        pointer::write(&e.root, &n("work")).unwrap();
        assert_eq!(recorded(&e.root).unwrap(), None);
        pointer::write(&e.root, &n("spare")).unwrap();
        assert_eq!(recorded(&e.root).unwrap(), Some(n("spare")));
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
        pointer::rotator::write(&e.root, &n("spare")).unwrap();
        assert_eq!(default_profile_with(&e.store, None, true), None);
    }
}
