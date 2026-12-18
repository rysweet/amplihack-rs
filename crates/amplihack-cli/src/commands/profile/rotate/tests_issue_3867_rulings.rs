//! Issue #3867: the maintainer's rulings on review round 1 of #3873, in a
//! real cycle. The fixture, the usage stand-in and the helpers are those of
//! `tests_issue_3867_cycle.rs`: `work` is live, `spare` and `reserve` are
//! plan logins, `team-credits` and the API key are marked overflow and the
//! overflow gate holds.
//!
//! - Finding 1: a plan login has room only when the cycle's own target rules
//!   would take it, apart from the week ceiling.
//! - Finding 2: the move onto the fallback, and a stay on it for want of plan
//!   room, are recorded as for a credit login, so waiting work runs again.
//! - Finding 5: a last good reading put in place of a probe that read
//!   nothing does not show that a plan login has no room. Issue #3965, by
//!   the maintainer's ruling on #3967: off a live login that cannot run, a
//!   plan login whose own read failed in the cycle does not keep the
//!   fallback out; one the cycle did not read still does.
//! - Finding 7: an active credit-limit block keeps the fallback out.
//!
//! Each test asserts which login is live after the cycle. None checks
//! wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::last_good::LastGood;
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::step_block::note_limit_block;
use super::super::tests_issue_1804_cycle::{Fx, WORK, n};
use super::tests_issue_3504_cycle::{RESET_IN, listed, swapped_earlier};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, all_spent, decided, keep, live_after, logged, private_env, reading_of,
    readings, room, spent, start, swapped_to,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::env_lock;
use amplihack_utils::rotator_status::swap_record::read_swap;
use amplihack_utils::rotator_status::{CycleStatus, parse_cycle};
use std::collections::BTreeMap;
use std::fs;

fn onto_fallback() -> Decision {
    Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    }
}

/// The ledger as a step's usage-limit wait reads it.
fn wait_view(f: &Fx) -> CycleStatus {
    let raw = fs::read(&f.rs.ledger).expect("the cycle wrote a ledger");
    parse_cycle(&raw, now() + 1).expect("the wait parses the ledger")
}

/// A step that met its limit `ago` seconds before now and waits for room
/// runs again on this record: the rotator's capacity, measured after the
/// limit, on a login it records room on (`limit_wait`'s own test).
fn waiting_step_runs(v: &CycleStatus, ago: i64) -> bool {
    v.fresh_room(now() - ago) && v.has_capacity() && v.says_room()
}

/// Finding 1: with the defaults (`--session-at 85`, `--margin 5`) the cycle
/// never moves onto a plan login at 90% of its session, so it is no room,
/// and the fallback is taken.
#[cfg(target_os = "linux")]
#[test]
fn a_plan_login_at_90_percent_of_its_session_leaves_the_fallback_to_be_taken() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, spent()),
        (SPARE, room(90.0, 40.0)),
        (RESERVE, spent()),
    ]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert_eq!(decision, onto_fallback(), "{:?}", f.logged());
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    assert!(logged(&f, &line), "{line:?}");
}

/// Finding 1: a plan login above `--target-week-max` (95) that still has
/// session room counts as room: it comes before credits in the order, so
/// the fallback is not taken. Issue #3860 (#3864) moves the host onto it,
/// once a confirming read gives the same reading.
#[cfg(target_os = "linux")]
#[test]
fn a_plan_login_at_97_percent_of_its_week_with_session_room_keeps_the_fallback_out() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    c.reread = Some(|ctx, who, _| {
        let mut p = reading_of(who.as_str());
        p.observed_at = Some((ctx.now)());
        (p, None)
    });
    readings(&[
        (WORK, spent()),
        (SPARE, room(20.0, 97.0)),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert_ne!(decision, onto_fallback(), "{:?}", f.logged());
    assert!(!on_credit);
    assert_eq!(live_after(&f).as_deref(), Some(SPARE), "{:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(SPARE));
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
}

/// Finding 2: after the move onto the fallback, whose reading is full and
/// which has a session block (the usual way it fills), the ledger and the
/// swap record give it room, as for a credit login, so a step waiting on
/// the limit runs again.
#[cfg(target_os = "linux")]
#[test]
fn the_move_onto_the_fallback_records_room_and_a_waiting_step_runs_again() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    let until = Some(now() + RESET_IN);
    note_limit_block(&f.root, &n(RESERVE), now() - 60, until, LimitKind::Session);
    all_spent();
    // A step on the live login met its limit a minute before the cycle.
    let before = wait_view(&f);
    assert!(!waiting_step_runs(&before, 60), "{before:?}");
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(decided().0, onto_fallback());
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    let l = f.rs.load_ledger().unwrap().unwrap();
    let last = l.last_cycle.expect("a cycle record");
    assert_eq!(last.live_room, Some(true), "{:?}", f.logged());
    let swap = read_swap(&f.root, now()).expect("a swap record");
    assert_eq!(swap.live_login, RESERVE);
    assert!(swap.has_room(), "{swap:?}");
    let after = wait_view(&f);
    assert!(waiting_step_runs(&after, 60), "{after:?}");
}

/// Finding 2: each later cycle that stays on the fallback for want of plan
/// room is a stay on credits, recorded with room, and not a no-capacity
/// ALERT.
#[cfg(target_os = "linux")]
#[test]
fn a_stay_on_the_fallback_for_want_of_plan_room_is_recorded_with_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    decided();
    swapped_earlier(&f);
    for _ in 0..2 {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        let (decision, line, on_credit) = decided();
        assert_eq!(decision, Decision::Stay, "{:?}", f.logged());
        assert_eq!(got, CycleOutcome::Stayed, "{:?}", f.logged());
        assert!(on_credit && logged(&f, &line), "{line:?}");
        let l = f.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.alert, None, "not a no-capacity ALERT");
        assert_eq!(l.last_cycle.and_then(|c| c.live_room), Some(true));
        assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
        assert!(waiting_step_runs(&wait_view(&f), 60));
    }
}

/// Finding 2: on the fallback, room is whether a spend-limit block stands,
/// so once a step records one there the stay is not on credits and the
/// record gives no room.
#[cfg(target_os = "linux")]
#[test]
fn a_spend_limit_block_on_the_live_fallback_records_no_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    decided();
    swapped_earlier(&f);
    let until = Some(now() + RESET_IN);
    note_limit_block(&f.root, &n(RESERVE), now() - 60, until, LimitKind::Spend);
    assert!(listed(&f, RESERVE).is_some(), "the spend block stands");
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (_, line, on_credit) = decided();
    assert!(!on_credit && logged(&f, &line), "{line:?}");
    assert!(!waiting_step_runs(&wait_view(&f), 60));
}

/// Finding 7: an active credit-limit block keeps the fallback out, as a
/// spend-limit block does.
#[cfg(target_os = "linux")]
#[test]
fn a_fallback_with_a_credit_limit_block_is_not_taken() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    let until = Some(now() + RESET_IN);
    note_limit_block(&f.root, &n(RESERVE), now() - 60, until, LimitKind::Credits);
    assert!(listed(&f, RESERVE).is_some(), "the credit block stands");
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert_eq!(decision, Decision::Alert, "{:?}", f.logged());
    assert_eq!(got, CycleOutcome::Alerted);
    assert_eq!(live_after(&f).as_deref(), Some(WORK));
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
}

/// `spare` was not read in the cycle: the walk reached its deadline first.
fn measure_not_read(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_with_last_good(ctx, snap, ProbeLabel::NotReadDeadline)
}

/// `spare`'s read in the cycle ran out of time.
fn measure_timed_out(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_with_last_good(ctx, snap, ProbeLabel::Timeout)
}

/// The usage stand-in with `spare`'s probe labelled `label` and its last
/// good reading at 100%, so the decision puts that reading in place of the
/// probe, which read nothing.
fn measure_with_last_good(
    ctx: &Ctx,
    snap: &Snap,
    label: ProbeLabel,
) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect();
    let mut extra = Extra::default();
    extra.labels.insert(n(SPARE), label);
    let full = LastGood {
        reading: Reading::EXHAUSTED,
        at: now() - 3600,
        observed_at: None,
    };
    extra.last_good = Some(BTreeMap::from([(n(SPARE), full)]));
    let m = decide_with(ctx, snap, reading_of(live.as_str()), others, now(), &extra)?;
    keep(&m);
    Ok(m)
}

/// Runs a cycle with `work` and `reserve` read in full and `spare` measured
/// by `m`, and gives the decision, whether the host is on credits and the
/// live login after it. The fallback's line is in the log.
fn last_good_at_100_percent(m: MeasureFn) -> (Decision, bool, Option<String>) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    c.measure = Some(m);
    readings(&[
        (WORK, spent()),
        (SPARE, Probed::failed()),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
    (decision, on_credit, live_after(&f))
}

/// Finding 5: a plan login the cycle did not read is not known to have no
/// room from a last good reading at 100%, which may be from a session
/// window that has since reset. The fallback is not taken.
#[cfg(target_os = "linux")]
#[test]
fn a_login_not_read_with_a_last_good_reading_at_100_percent_keeps_the_fallback_out() {
    let (decision, on_credit, live) = last_good_at_100_percent(measure_not_read);
    assert_ne!(decision, onto_fallback());
    assert!(!on_credit);
    assert_eq!(live.as_deref(), Some(WORK));
}

/// Issue #3965, by the maintainer's ruling on #3967: the live login cannot
/// run, and `spare`'s own read in the cycle ran out of time. A read that
/// failed is no evidence of room, so `spare`'s unknown room does not keep
/// the fallback out, whatever its last good reading shows. The host moves
/// onto `reserve` on credits.
#[cfg(target_os = "linux")]
#[test]
fn a_read_that_failed_in_the_cycle_does_not_keep_the_fallback_out() {
    let (decision, on_credit, live) = last_good_at_100_percent(measure_timed_out);
    assert_eq!(decision, onto_fallback());
    assert!(on_credit);
    assert_eq!(live.as_deref(), Some(RESERVE));
}

/// Issue #3965: a plan login whose own read failed in the cycle stops
/// keeping the fallback out only while the live login has no room now (the
/// maintainer's rulings on #3967). On the live fallback `reserve`, with
/// `spare`'s read failed and `work` read full, a stay is on credits while
/// `reserve` has no room of its own. When its own read failed too, its room
/// is unknown, so #3867's rule stands: `spare`'s unknown room keeps it off
/// credits, and the line names `spare`.
#[test]
fn on_the_live_fallback_a_failed_read_counts_as_no_room_only_while_it_has_none() {
    use super::super::decide::Measured;
    use super::super::decide::target::LiveRoom;
    use super::super::settings::credit_fallback_hook::{Cycle, Read, apply};
    use crate::commands::profile::name::ProfileName;
    use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter;
    use crate::commands::profile::rotate::settings::CreditFallback;
    let mut s = reporter();
    s.credit_fallback = CreditFallback::of(RESERVE);
    let measured = [
        Measured::new(n(SPARE), &Probed::failed()),
        Measured::new(n(WORK), &spent()),
    ];
    let read = |who: &ProfileName| {
        if *who == n(SPARE) {
            Read::Failed
        } else {
            Read::Now
        }
    };
    let live = n(RESERVE);
    let unknown =
        "on credit fallback reserve, not on credits: the room of plan login spare is unknown";
    for (live_room, on_credit) in [(LiveRoom::NoRoom, true), (LiveRoom::Failed, false)] {
        let cy = Cycle {
            live: Some(&live),
            live_marked: false,
            live_room,
            live_spend_limit: false,
            live_ended: false,
            unread: &[],
            skips: &[],
            measured: &measured,
            overflow: &|_| false,
            block: &|_| None,
            kept_out: &|_| false,
            read: &read,
            now: now(),
        };
        let mut decision = Decision::Stay;
        let out = apply(&mut decision, &s, &cy);
        assert_eq!(out.on_credit, on_credit, "{live_room:?}: {out:?}");
        assert_eq!(decision, Decision::Stay, "{live_room:?}");
        if !on_credit {
            assert_eq!(out.line.as_deref(), Some(unknown), "{out:?}");
        }
    }
}

/// Issue #3965, by the maintainer's ruling 7835121944 on #3967: the
/// reference page names every label of a read that does not keep the credit
/// fallback out while the live login has no room, `probe error` included,
/// in the paragraph that states the rule. The match in `ProbeLabel` is
/// exhaustive, so a label added later is classified before it compiles;
/// this keeps the page in step with that classification.
#[test]
fn the_reference_page_names_every_label_of_a_read_that_failed() {
    use super::super::settings::credit_fallback_hook::{Read, read_of};
    const REFERENCE: &str = include_str!("../../../../../../docs/reference/profile-command.md");
    let start = REFERENCE
        .find("One case is apart (issue #3965")
        .expect("the reference page states the rule");
    let rest = &REFERENCE[start..];
    let end = ["\n\n", "\n- "].iter().filter_map(|m| rest.find(m)).min();
    let paragraph = &rest[..end.unwrap_or(rest.len())];
    use ProbeLabel as L;
    let all = [
        L::Http429,
        L::Transport,
        L::IdentityUnavailable,
        L::Timeout,
        L::StillRunning,
        L::ProbeError,
        L::RetryBusy,
        L::RetryNotSaved,
        L::RetryHeld,
        L::NotReadRefused,
        L::NotReadDeadline,
        L::NotReadStop,
    ];
    let mut counted = 0;
    for label in all {
        let mut extra = Extra::default();
        extra.labels.insert(n(SPARE), label);
        if read_of(&[], &extra, &n(SPARE)) != Read::Failed {
            continue;
        }
        counted += 1;
        let named = format!("`{}`", label.as_str());
        assert!(
            paragraph.contains(&named),
            "{named} is not named: {paragraph}"
        );
    }
    assert_eq!(counted, 6, "the labels of a read that failed");
}
