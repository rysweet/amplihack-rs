//! Issue #3987: the login `--credit-fallback` names, not marked overflow,
//! has a session running in its own folder. When the cycle would move onto
//! it but for that session (the live login has no room, no plan login has
//! room), the rotator points new launches at it through the default pointer
//! (#3733) and moves no login file. The next swap ends the arrangement.
//!
//! Issue #3988: that holds only on a host where no link can be made (such a
//! host cannot swap either); elsewhere the move onto the fallback leaves a
//! link in its folder. The tests below choose the host with [`linkable`].
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` and the fleet of
//! `tests_issue_2910_fixture`. Nothing starts, and no real HOME is touched.

use super::*;
use crate::commands::profile::auto_switch::kit::Liveness;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::settings::CreditFallback;
use crate::commands::profile::rotate::tests_swap::{CREDS, ino_at};
use crate::commands::profile::{ProfileName, pointer};

/// A reading at 100% of its session (`full`) or at 10%.
fn reading(full: bool) -> Probed {
    let (session, reset) = (if full { 100.0 } else { 10.0 }, Some(clock() + 86_400));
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

/// One cycle: `work` live and full, `spare` full unless `spare_room`, and
/// `fallback` named as the credit fallback when given.
fn cycle(f: &Fleet, spare_room: bool, fallback: Option<&'static str>) -> CycleOutcome {
    cycle_live(f, reading(true), spare_room, fallback)
}

/// [`cycle`] with the live login's reading `live`.
fn cycle_live(
    f: &Fleet,
    live: Probed,
    spare_room: bool,
    fallback: Option<&'static str>,
) -> CycleOutcome {
    let table = [("spare", reading(!spare_room))];
    run_tuned(
        f,
        reporter(),
        live,
        &table,
        &[],
        Mode::Watch,
        &|ctx: &mut Ctx| {
            ctx.scan = scan_system;
            ctx.call_check = Some(accepted);
            ctx.exchange = exchange();
            ctx.settings.credit_fallback = fallback.map(CreditFallback::of).unwrap_or_default();
        },
    )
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

/// `work` live, `spare` a plan login, and `credit-a`, marked nothing, with
/// a session running from its own folder.
fn host() -> (Fleet, Table) {
    LINKABLE.with(|c| c.set(false));
    let f = fleet(&["credit-a"], &[]);
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "credit-a");
    (f, t)
}

fn login_file(f: &Fleet, who: &str) -> (Vec<u8>, Option<u64>) {
    let path = f.e.root.join(who).join(CREDS);
    (fs::read(&path).unwrap(), ino_at(&path))
}

fn pointed(f: &Fleet) -> Option<ProfileName> {
    pointer::read(&f.e.root).unwrap()
}

fn marker(f: &Fleet) -> Option<ProfileName> {
    pointer::rotator::read(&f.e.root).unwrap()
}

#[test]
fn the_named_fallback_in_use_gets_the_pointer_and_its_file_stays() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    let outcome = cycle(&f, false, Some("credit-a"));
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
    assert_eq!(pointed(&f), Some(name("credit-a")), "{log}");
    assert_eq!(marker(&f), Some(name("credit-a")), "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(
        log.contains("new launches use credit login credit-a"),
        "{log}"
    );
}

/// A plan login with room: the cycle swaps onto it, and the pointer and
/// its record are cleared. The fallback's file is never moved.
#[test]
fn a_plan_login_with_room_ends_the_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, false, Some("credit-a"));
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    set_clock(clock() + 2 * 86_400);
    linkable();
    let outcome = cycle(&f, true, Some("credit-a"));
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("spare"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(
        !log.contains("credit pointer to credit-a cleared"),
        "a move: {log}"
    );
}

/// The live read fails while a plan login has room, so the cycle stays and
/// makes no move. The pointer for the named fallback ends all the same: the
/// cycle no longer wants it. On the QA run, a live login whose read kept
/// answering 429 kept new launches on credit while a plan login had room.
#[test]
fn a_failed_live_read_with_a_plan_login_with_room_ends_the_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    let before = login_file(&f, "credit-a");
    cycle(&f, false, Some("credit-a"));
    assert_eq!(pointed(&f), Some(name("credit-a")), "{}", f.log());
    set_clock(clock() + 6 * 3600);
    let outcome = cycle_live(&f, Probed::failed(), true, Some("credit-a"));
    let log = f.log();
    assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert_eq!(login_file(&f, "credit-a"), before, "{log}");
    assert!(log.contains("credit pointer to credit-a cleared"), "{log}");
}

/// With a plan login with room in the same cycle, no pointer is written.
#[test]
fn a_plan_login_with_room_writes_no_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    linkable();
    let outcome = cycle(&f, true, Some("credit-a"));
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}

/// Main's behaviour stands when the fallback names no login in use, and
/// when the fallback meets a spend limit this cycle.
#[test]
fn no_pointer_without_the_named_fallback_or_with_its_spend_limit() {
    for limited in [false, true] {
        let (f, t) = host();
        let _proc = override_proc_root(&t.root);
        let fallback = if limited {
            f.limit("credit-a", "spend_limit", clock() + 86_400);
            Some("credit-a")
        } else {
            None
        };
        let outcome = cycle(&f, false, fallback);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert_eq!(pointed(&f), None, "{log}");
        assert_eq!(marker(&f), None, "{log}");
        assert!(f.live_is("work"), "{log}");
    }
}

/// Review finding 6: where the process table cannot be used, every profile
/// is skipped as in use, so the cycle cannot tell that a session runs in the
/// fallback's folder. No pointer is written for it there, as on main.
#[test]
fn no_pointer_where_the_process_table_cannot_be_read() {
    fn blind(_: &std::path::Path) -> Liveness {
        Liveness::Unsupported
    }
    let (f, _t) = host();
    let table = [("spare", reading(true))];
    let outcome = run_tuned(
        &f,
        reporter(),
        reading(true),
        &table,
        &[],
        Mode::Watch,
        &|ctx: &mut Ctx| {
            ctx.scan = blind;
            ctx.settings.credit_fallback = CreditFallback::of("credit-a");
        },
    );
    let log = f.log();
    assert_ne!(outcome, CycleOutcome::Swapped, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// Review finding 7: the live login's read fails, a step's Fable limit
/// record stands on it, no plan login has room, and a session runs in the
/// fallback's folder. The pointer is written in that cycle, and no login
/// file moves. Without the record the room is unknown and nothing is
/// pointed.
#[test]
fn a_failed_live_read_with_a_limit_record_points_at_the_fallback_in_use() {
    use crate::commands::profile::rotate::step_block::note_model_limit;
    use amplihack_utils::limit_model::LimitModel;
    for recorded in [true, false] {
        let (f, t) = host();
        let _proc = override_proc_root(&t.root);
        if recorded {
            let at = clock();
            note_model_limit(
                &f.e.root,
                &name("work"),
                at - 40,
                Some(at + 3 * 86_400),
                LimitModel::Fable,
            );
        }
        let before = login_file(&f, "credit-a");
        let outcome = cycle_live(&f, Probed::failed(), false, Some("credit-a"));
        let log = f.log();
        assert_ne!(outcome, CycleOutcome::Swapped, "{recorded}: {log}");
        assert!(f.live_is("work"), "{recorded}: {log}");
        let want = recorded.then(|| name("credit-a"));
        assert_eq!(pointed(&f), want, "{recorded}: {log}");
        assert_eq!(marker(&f), want, "{recorded}: {log}");
        assert_eq!(login_file(&f, "credit-a"), before, "{recorded}: {log}");
    }
}

/// Issue #3988 beside #3987: where the host can keep a credit link (one file
/// system and the atomic exchange), a fallback with a session in its folder
/// is a candidate for the link route. Measured, the cycle moves onto it and
/// leaves a link in its folder, and no pointer is written. Left unmeasured,
/// as in the tests above, it keeps the pointer.
#[test]
fn a_measured_fallback_in_use_takes_the_credit_link_and_no_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    let table = [("spare", reading(true)), ("credit-a", reading(false))];
    let outcome = run_tuned(
        &f,
        reporter(),
        reading(true),
        &table,
        &[],
        Mode::Watch,
        &|ctx: &mut Ctx| {
            ctx.scan = scan_system;
            ctx.settings.credit_fallback = CreditFallback::of("credit-a");
        },
    );
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("credit-a"), "{log}");
    let slot = f.e.root.join("credit-a").join(CREDS);
    assert!(
        fs::symlink_metadata(&slot).is_ok_and(|m| m.file_type().is_symlink()),
        "{log}"
    );
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
}
