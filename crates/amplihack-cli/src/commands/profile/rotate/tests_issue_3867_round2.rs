//! Issue #3867: the maintainer's rulings on review round 2 of #3873, in a
//! real cycle where the case needs one and on the order hook alone
//! otherwise. The cycle fixture and helpers are those of
//! `tests_issue_3867_cycle.rs`: `work` is live, `spare` and `reserve` are
//! plan logins, `team-credits` and the API key are marked overflow and the
//! overflow gate holds.
//!
//! - Ruling 8: the move onto the fallback is one the login-move resume hook
//!   acts on, and a later stay on it reads as room.
//! - Ruling 9: the line and `on_credit` follow the decision the cycle ends
//!   with; a move that a failed live re-read turns into a stay is a stay.
//! - Ruling 10: a live fallback whose sign-in has ended keeps the decision.
//! - Ruling 11: a plan login not read this cycle is named in the line, and
//!   one read with no figures is no room.
//! - Ruling 12: a fallback skipped for the cycle says why.
//! - Ruling 14 (a): a stored full window whose reset is ahead is no room.
//!
//! None checks wording.

use super::super::TuneFlags;
use super::super::candidates::Skip;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target::LiveRoom;
use super::super::decide::{Decision, Measured, Probed, Reason};
use super::super::measure::ProbeLabel;
use super::super::settings::credit_fallback_hook::{Cycle, Read, apply};
use super::super::settings::{CreditFallback, Settings, resolve};
use super::super::tests_issue_1804_cycle::{Fx, WORK, n};
use super::tests_issue_3504_cycle::swapped_earlier;
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, all_spent, decided, live_after, logged, private_env, readings, session_spent,
    spent, start, swapped_to,
};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::test_support::env_lock;
use amplihack_hooks::limit_resume::move_resume::qualifies;
use amplihack_utils::rotator_status::parse_cycle;
use amplihack_utils::rotator_status::swap_record::read_swap;
use std::fs;
use std::time::Duration;

fn onto_fallback() -> Decision {
    Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    }
}

/// Whether the swap record and the ledger, read as the move-resume hook
/// reads them, make the last move one it acts on for a session whose turn
/// began before the move.
fn move_resume_acts(f: &Fx) -> bool {
    let swap = read_swap(&f.root, now()).expect("a swap record");
    let raw = fs::read(&f.rs.ledger).expect("a ledger");
    let cycle = parse_cycle(&raw, now() + 1);
    qualifies(&swap, cycle.as_ref(), swap.swapped_at - 60, None, now() + 1)
}

/// Ruling 8: the move onto the fallback qualifies for the login-move resume
/// and its record has room; each later stay on it for want of plan room
/// keeps it so, and the ledger reads as room.
#[cfg(target_os = "linux")]
#[test]
fn the_move_onto_the_fallback_qualifies_for_the_login_move_resume() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(decided().0, onto_fallback());
    let swap = read_swap(&f.root, now()).expect("a swap record");
    assert!(swap.rotator_plan_move && swap.has_room(), "{swap:?}");
    assert!(move_resume_acts(&f), "{swap:?} {:?}", f.logged());
    swapped_earlier(&f);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Stayed
    );
    assert!(decided().2, "a stay on credits");
    let raw = fs::read(&f.rs.ledger).unwrap();
    let cycle = parse_cycle(&raw, now() + 1).expect("the ledger parses");
    assert!(cycle.has_capacity() && cycle.says_room(), "{cycle:?}");
    assert!(move_resume_acts(&f), "{:?}", f.logged());
}

fn failed_live_reread(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (Probed::failed(), Some(ProbeLabel::Timeout))
}

/// Ruling 9: the live login's spent session has a reset that has passed, so
/// the cycle reads it again; the read fails and the login is kept. The hook
/// had decided the move, but the cycle ends as a stay on the live login: no
/// move, no line about the move, and no room on credits recorded.
#[cfg(target_os = "linux")]
#[test]
fn a_move_that_a_failed_live_reread_turns_into_a_stay_logs_and_records_a_stay() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    let mut live = session_spent();
    if let Some(w) = live.windows.session.as_mut() {
        w.resets_at = Some(now() - 60);
    }
    readings(&[(WORK, live), (SPARE, spent()), (RESERVE, spent())]);
    c.reread_live = Some(failed_live_reread);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, raw, on_credit) = decided();
    assert_eq!(decision, onto_fallback(), "the hook decided the move");
    assert!(on_credit);
    // A stay on a login of which nothing was read this cycle.
    assert_eq!(got, CycleOutcome::StayedUnread, "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(WORK));
    assert_ne!(swapped_to(&f).as_deref(), Some(RESERVE));
    assert!(!logged(&f, &raw), "the move's line is not written");
    assert!(
        f.logged().iter().any(|l| l.contains(RESERVE)),
        "{:?}",
        f.logged()
    );
    let l = f.rs.load_ledger().unwrap().unwrap();
    assert_ne!(l.last_cycle.and_then(|c| c.live_room), Some(true));
}

/// Ruling 14 (a): `spare`'s reading is a stored one (not read this cycle),
/// full, with its window's reset ahead: it is known to have no room, so the
/// fallback is taken.
#[cfg(target_os = "linux")]
#[test]
fn a_stored_full_window_whose_reset_is_ahead_is_no_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    let mut stored = spent();
    stored.passive = true;
    readings(&[(WORK, spent()), (SPARE, stored), (RESERVE, spent())]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(decided().0, onto_fallback(), "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}

/// Ruling 11 (b): `spare` was read this cycle and its reading has no
/// figures (signed out, say): no room, as the overflow rules treat it.
#[cfg(target_os = "linux")]
#[test]
fn a_plan_login_read_with_no_figures_is_no_room() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    let mut signed_out = Probed::failed();
    signed_out.unknown = false;
    readings(&[(WORK, spent()), (SPARE, signed_out), (RESERVE, spent())]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(decided().0, onto_fallback(), "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}

// --- The order hook alone ---------------------------------------------------

fn settings() -> Settings {
    let mut s = resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    s.credit_fallback = CreditFallback::of(RESERVE);
    s
}

fn measured(name: &str, p: &Probed) -> Measured {
    Measured::new(n(name), p)
}

/// The hook on an ALERT with the live login `live` out of room, every login
/// in `candidates` read this cycle, and the given unread logins and skips.
fn hook(
    live: &str,
    ended: bool,
    candidates: &[Measured],
    unread: &[ProfileName],
    skips: &[(ProfileName, Skip)],
) -> (
    Decision,
    super::super::settings::credit_fallback_hook::Outcome,
) {
    let s = settings();
    let live = n(live);
    let no = |_: &ProfileName| false;
    let limited = Default::default();
    let out = |_: &Measured| false;
    let read = |_: &ProfileName| Read::Now;
    let cy = Cycle {
        live: Some(&live),
        live_marked: false,
        live_room: LiveRoom::NoRoom,
        live_evidence: None,
        live_spend_limit: false,
        live_ended: ended,
        unread,
        skips,
        measured: candidates,
        ahead: &Default::default(),
        overflow: &no,
        limited: &limited,
        kept_out: &out,
        read: &read,
        now: now(),
    };
    let mut d = Decision::Alert;
    let o = apply(&mut d, &s, &cy);
    (d, o)
}

/// Ruling 10: on the live fallback whose sign-in has ended, the cycle's
/// ALERT stands and the host is not on credits.
#[test]
fn a_live_fallback_whose_sign_in_has_ended_keeps_the_decision() {
    let spare = [measured(SPARE, &spent())];
    let (d, o) = hook(RESERVE, true, &spare, &[], &[]);
    assert_eq!(d, Decision::Alert);
    assert!(!o.on_credit && o.line.is_some_and(|l| l.contains(RESERVE)));
    let (d, o) = hook(RESERVE, false, &spare, &[], &[]);
    assert_eq!(
        d,
        Decision::Stay,
        "with its sign-in in force it is a stay on credits"
    );
    assert!(o.on_credit);
}

/// Ruling 11 (a): a plan login the cycle did not read is named in the line.
#[test]
fn the_line_names_a_plan_login_not_read_this_cycle() {
    let all = [measured(RESERVE, &spent())];
    let (d, o) = hook(WORK, false, &all, &[n(SPARE)], &[]);
    assert_eq!(d, onto_fallback());
    let line = o.line.expect("a line");
    assert!(line.contains(RESERVE) && line.contains(SPARE), "{line}");
    let (_, o) = hook(WORK, false, &all, &[], &[]);
    assert!(!o.line.expect("a line").contains(SPARE));
}

/// Ruling 12: a fallback that is a profile but not a candidate this cycle
/// (its login needs a sign-in) is not taken, and the line gives the skip.
#[test]
fn a_fallback_skipped_for_the_cycle_says_why() {
    let spare = [measured(SPARE, &spent())];
    let skips = [(n(RESERVE), Skip::NeedsSignIn)];
    let (d, o) = hook(WORK, false, &spare, &[], &skips);
    assert_eq!(d, Decision::Alert);
    let line = o.line.expect("a line");
    assert!(line.contains(Skip::NeedsSignIn.as_str()), "{line}");
}

/// Ruling 9: an outcome settled on a decision other than the one the hook
/// left is not on credits, and says what the cycle does instead.
#[test]
fn a_settled_outcome_follows_the_final_decision() {
    let all = [measured(SPARE, &spent()), measured(RESERVE, &spent())];
    let (d, o) = hook(WORK, false, &all, &[], &[]);
    assert_eq!(d, onto_fallback());
    let s = settings();
    assert_eq!(o.settle(&s, Some(&n(WORK)), &d), o);
    let stay = o.settle(&s, Some(&n(WORK)), &Decision::Stay);
    assert!(!stay.on_credit);
    let line = stay.line.expect("a line");
    assert!(line.contains(RESERVE) && Some(&line) != o.line.as_ref());
}
