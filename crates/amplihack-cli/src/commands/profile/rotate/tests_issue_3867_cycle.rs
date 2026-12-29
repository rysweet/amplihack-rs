//! Issue #3867: the credit fallback (`--credit-fallback`) in a real cycle.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture with two more plan
//! logins, `spare` and `reserve`. `work` is live. `team-credits` and the API
//! key stay marked overflow, and `--overflow-wait` is a week, so the
//! overflow gate holds and an all-spent cycle on main ends in an ALERT. The
//! usage source is a stand-in (`Ctx.measure`) that hands the test's readings
//! to the real decision and keeps the decision and the fallback's line.
//!
//! The tests assert decisions, targets, reasons, outcomes and the swap
//! record, and that the fallback's line, naming the profile, was written to
//! the rotate log. None checks wording. The tests of the maintainer's
//! rulings on review round 1 are in `tests_issue_3867_rulings.rs`.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Reason};
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::settings::CreditFallback;
use super::super::spend_blocks::{SPEND_LIMIT, kind_label};
use super::super::step_block::{handoff, note_limit};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::{RESET_IN, probed, swapped_earlier};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::rotator_status::swap_record::read_swap;
use std::sync::Mutex;

const KEY: &str = "api-key";
/// A plan login.
pub(super) const SPARE: &str = "spare";
/// A plan login, named as the credit fallback where a test says so.
pub(super) const RESERVE: &str = "reserve";

/// The readings the stand-in hands to the decision, by login.
static READINGS: Mutex<Vec<(String, Probed)>> = Mutex::new(Vec::new());
/// The last decision, the fallback's line and whether the host is on the
/// fallback for want of plan room.
static DECIDED: Mutex<Option<Decided>> = Mutex::new(None);

pub(super) type Decided = (Decision, Option<String>, bool);

pub(super) fn spent() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 100.0)
}

pub(super) fn room(session: f64, week: f64) -> Probed {
    probed(Reading::Measured { session, week }, session, week)
}

/// A login whose session window ran out and whose week has room.
pub(super) fn session_spent() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 40.0)
}

/// The same login after its session window reset: the new window ends
/// later, so the spent window's high-water mark no longer applies (#3181).
fn regained() -> Probed {
    let mut p = room(5.0, 40.0);
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(now() + RESET_IN + 5 * 3600);
    }
    p
}

/// `p` in session and week windows that end later than the spent ones, so
/// the spent windows' high-water marks no longer apply (#3181).
pub(super) fn new_window(mut p: Probed) -> Probed {
    if let Some(w) = p.windows.session.as_mut() {
        w.resets_at = Some(now() + RESET_IN + 5 * 3600);
    }
    if let Some(w) = p.windows.week.as_mut() {
        w.resets_at = Some(now() + RESET_IN + 8 * 86_400);
    }
    p
}

pub(super) fn readings(list: &[(&str, Probed)]) {
    let mut all: Vec<(String, Probed)> = vec![
        (CREDITS.into(), room(10.0, 10.0)),
        (KEY.into(), Probed::platform()),
    ];
    all.extend(list.iter().map(|(n, p)| (n.to_string(), p.clone())));
    *READINGS.lock().unwrap() = all;
}

/// The reading set for `who`; a later entry for it replaces the default.
pub(super) fn reading_of(who: &str) -> Probed {
    READINGS
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(n, _)| n == who)
        .map(|(_, p)| p.clone())
        .unwrap_or_else(|| panic!("no reading set for {who}"))
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect();
    let m = decide_measured(ctx, snap, reading_of(live.as_str()), others, now())?;
    keep(&m);
    Ok(m)
}

/// Keeps what `m` decided for [`decided`].
pub(super) fn keep(m: &Measurement) {
    let fb = &m.seen.credit_fallback;
    *DECIDED.lock().unwrap() = Some((m.decision.clone(), fb.line.clone(), fb.on_credit));
}

pub(super) fn decided() -> Decided {
    DECIDED.lock().unwrap().take().expect("a decision")
}

/// The fixture with `spare` and `reserve` added and the overflow gate
/// holding; `fallback` names the credit fallback, if any.
pub(super) fn start(fallback: Option<&'static str>) -> (Fx, Ctx) {
    let f = fx_credits();
    for (who, uuid) in [(SPARE, "u-spare"), (RESERVE, "u-reserve")] {
        f.store.add(&n(who)).unwrap();
        let account = serde_json::json!({"oauthAccount": {
            "accountUuid": uuid, "emailAddress": format!("{who}@example.com")}});
        private(&f.root.join(who).join(".claude.json"), &account.to_string());
        login(&f.root.join(who).join(CREDS));
    }
    let mut c = f.ctx(|_| Ok("fake"));
    c.settings.overflow_wait = 604_800;
    c.settings.credit_fallback = fallback.map(CreditFallback::of).unwrap_or_default();
    let m: MeasureFn = measure;
    c.measure = Some(m);
    (f, c)
}

pub(super) fn private_env(f: &Fx, c: &Ctx) -> EnvGuard {
    let mut g = EnvGuard::set([
        ("HOME", c.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.root.to_str().unwrap()),
    ]);
    for var in ["AMPLIHACK_HOME", "CODEX_HOME", "CLAUDE_CONFIG_DIR"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    g
}

pub(super) fn swapped_to(f: &Fx) -> Option<String> {
    read_swap(&f.root, now()).map(|r| r.live_login)
}

/// The login the ledger records live after the last cycle.
pub(super) fn live_after(f: &Fx) -> Option<String> {
    f.rs.load_ledger().unwrap().and_then(|l| l.live)
}

pub(super) fn all_spent() {
    readings(&[(WORK, spent()), (SPARE, spent()), (RESERVE, spent())]);
}

/// Issue #3997: a step met the limit of `kind` on `who` a minute ago and
/// handed it to the next cycle, stating a reset some hours away.
pub(super) fn limit_on(f: &Fx, who: &str, kind: LimitKind) {
    let until = Some(now() + RESET_IN);
    note_limit(&f.root, &n(who), now() - 60, until, kind);
    assert!(
        !handoff::pending(&f.rs).is_empty(),
        "the event is handed on"
    );
}

/// Whether a hand-off still waits for a cycle under `f`.
pub(super) fn pending(f: &Fx) -> bool {
    !handoff::pending(&f.rs).is_empty()
}

/// Review round 1 of #3873, finding 3: the fallback's line names the
/// profile and was written to the rotate log. Its wording is not checked.
pub(super) fn logged(f: &Fx, line: &Option<String>) -> bool {
    line.as_deref()
        .is_some_and(|l| l.contains(RESERVE) && f.logged().iter().any(|g| g.contains(l)))
}

#[cfg(target_os = "linux")]
#[test]
fn every_plan_login_spent_moves_onto_the_full_credit_fallback() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    let want = Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    };
    assert_eq!(decision, want, "{:?}", f.logged());
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
    assert!(on_credit);
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
}

#[cfg(target_os = "linux")]
#[test]
fn a_fallback_with_room_is_ranked_as_an_ordinary_plan_login() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut got = Vec::new();
    for fallback in [None, Some(RESERVE)] {
        let (f, mut c) = start(fallback);
        let _env = private_env(&f, &c);
        readings(&[
            (WORK, spent()),
            (SPARE, room(5.0, 10.0)),
            (RESERVE, room(30.0, 40.0)),
        ]);
        let outcome = run_cycle(&mut c, Mode::Watch).unwrap();
        got.push((outcome, decided().0, swapped_to(&f)));
    }
    let want = Decision::Swap {
        to: n(SPARE),
        reason: Reason::Threshold,
    };
    assert_eq!(got[0].1, want, "the ordinary best");
    assert_eq!(got[0], got[1], "naming a fallback changes nothing here");
}

#[cfg(target_os = "linux")]
#[test]
fn on_the_fallback_a_plan_login_with_room_takes_the_host_back() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, spent()),
        (SPARE, session_spent()),
        (RESERVE, spent()),
    ]);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    swapped_earlier(&f);
    // Still nothing with room: the host stays on the fallback, on credits.
    let again = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert_eq!(decision, Decision::Stay, "{again:?}");
    assert_eq!(again, CycleOutcome::Stayed, "{:?}", f.logged());
    assert!(on_credit && logged(&f, &line), "{line:?}");
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    // One plan login regains room: the next cycle moves to it, once a read
    // again confirms the drop from full, as for any plan login.
    c.reread = Some(|ctx, who, _| {
        let mut p = reading_of(who.as_str());
        p.observed_at = Some((ctx.now)());
        (p, None)
    });
    readings(&[(WORK, spent()), (SPARE, regained()), (RESERVE, spent())]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, ..) = decided();
    assert!(
        matches!(&decision, Decision::Swap { to, reason } if to == &n(SPARE) && *reason != Reason::CreditFallback),
        "{decision:?} {:?}",
        f.logged()
    );
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(SPARE));
}

#[cfg(target_os = "linux")]
#[test]
fn a_fallback_with_a_spend_limit_event_this_cycle_is_not_taken() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    limit_on(&f, RESERVE, LimitKind::Spend);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert_eq!(decision, Decision::Alert);
    assert!(logged(&f, &line) && !on_credit, "{line:?} {:?}", f.logged());
    assert_eq!(got, CycleOutcome::Alerted);
    assert_ne!(swapped_to(&f).as_deref(), Some(RESERVE));
    assert_eq!(live_after(&f).as_deref(), Some(WORK));
    assert!(!pending(&f), "the cycle read the event and removed it");
}

#[cfg(target_os = "linux")]
#[test]
fn with_no_fallback_named_every_plan_login_spent_is_an_alert() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert_eq!(decision, Decision::Alert);
    assert_eq!((line, on_credit), (None, false));
    assert_eq!(got, CycleOutcome::Alerted);
    assert_eq!(swapped_to(&f), None);
}

/// `--session-at 80` and `--margin 5`, for the test below in which the
/// live login still has room.
fn above_threshold(c: &mut Ctx) {
    c.settings.session_at = 80;
    c.settings.margin = 5;
}

/// Each cycle's (outcome, decision, live login after it) for `cycles`
/// cycles on the given readings, with and without the fallback named.
fn with_and_without(
    list: &[(&str, Probed)],
    cycles: usize,
) -> Vec<Vec<(CycleOutcome, Decision, Option<String>)>> {
    let mut runs = Vec::new();
    for fallback in [None, Some(RESERVE)] {
        let (f, mut c) = start(fallback);
        let _env = private_env(&f, &c);
        above_threshold(&mut c);
        readings(list);
        let mut run = Vec::new();
        for _ in 0..cycles {
            let outcome = run_cycle(&mut c, Mode::Watch).unwrap();
            run.push((outcome, decided().0, swapped_to(&f)));
        }
        runs.push(run);
    }
    runs
}

fn moved_to_fallback(run: &[(CycleOutcome, Decision, Option<String>)]) -> bool {
    run.iter().any(|(_, d, live)| {
        matches!(d, Decision::Swap { to, .. } if to == &n(RESERVE))
            || live.as_deref() == Some(RESERVE)
    })
}

/// Review of #3873, problem 1: the live login past `--session-at` still has
/// room, and no candidate clears the relief floor. The cycle ALERTs, but a
/// plan login has room, so the fallback is not taken; taking it would send
/// the next cycle straight back and swap every interval.
#[cfg(target_os = "linux")]
#[test]
fn a_live_login_with_room_below_the_relief_floor_keeps_the_fallback_out() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let list = [
        (WORK, room(85.0, 40.0)),
        (SPARE, spent()),
        (RESERVE, spent()),
    ];
    let runs = with_and_without(&list, 2);
    assert_eq!(runs[0][0].1, Decision::Alert, "the case is an ALERT");
    assert!(!moved_to_fallback(&runs[1]), "{:?}", runs[1]);
    assert_eq!(runs[0], runs[1], "naming a fallback changes nothing here");
}

/// The swap line of the move from `from` to `to`.
fn swap_of(f: &Fx, from: &str, to: &str) -> String {
    let head = format!("swap {from}->{to} ");
    let log = f.logged();
    let line = log.iter().find(|l| l.contains(&head));
    line.unwrap_or_else(|| panic!("no {head}: {log:?}")).clone()
}

/// Issue #4151: a move onto the fallback off a login with a limit event
/// names the event as its reason, and which limit.
#[cfg(target_os = "linux")]
#[test]
fn a_move_onto_the_fallback_after_a_limit_event_names_the_event() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    limit_on(&f, WORK, LimitKind::Spend);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    let line = swap_of(&f, WORK, RESERVE);
    assert!(line.contains(" reason=limit-event"), "{line}");
    assert!(line.contains(kind_label(SPEND_LIMIT)), "{line}");
}

/// Review of #3873, problem 2: a session limit, which a step meets when it
/// hits the fallback's session window, is the usual way the fallback fills.
/// Only a spend-limit or credit-limit event keeps it out, so the cycle
/// still moves onto it.
#[cfg(target_os = "linux")]
#[test]
fn a_fallback_with_a_session_limit_event_is_still_taken() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    limit_on(&f, RESERVE, LimitKind::Session);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    let want = Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    };
    assert_eq!(decision, want, "{:?}", f.logged());
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
    assert!(on_credit);
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    // Issue #4151: an event on another login does not relabel the move.
    let line = swap_of(&f, WORK, RESERVE);
    assert!(!line.contains("limit-event"), "{line}");
}

/// The fallback is taken whatever its reading, so a failed probe on it does
/// not keep it out either.
#[cfg(target_os = "linux")]
#[test]
fn a_fallback_whose_probe_failed_is_still_taken() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, spent()),
        (SPARE, spent()),
        (RESERVE, Probed::failed()),
    ]);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, ..) = decided();
    let want = Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    };
    assert_eq!(decision, want, "{:?}", f.logged());
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
}

/// A plan login whose probe failed has unknown room, which is not "no
/// room": the fallback is not taken on a guess.
#[cfg(target_os = "linux")]
#[test]
fn a_plan_login_with_unknown_room_keeps_the_fallback_out() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, spent()),
        (SPARE, Probed::failed()),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert!(
        !matches!(&decision, Decision::Swap { to, .. } if to == &n(RESERVE)),
        "{decision:?} {:?}",
        f.logged()
    );
    assert_ne!(swapped_to(&f).as_deref(), Some(RESERVE));
    // Finding 4: an ALERT with a fallback set says why it was not taken.
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
}

/// Review of #3873 (turn 3): the fallback is also an ordinary plan login,
/// so it can be live because it ranked best with room while another plan
/// login has room too. The host is then on it as a plan login, not on
/// credits, though its line is still written.
#[cfg(target_os = "linux")]
#[test]
fn a_live_fallback_with_room_while_plan_room_exists_is_not_on_credits() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    all_spent();
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    swapped_earlier(&f);
    readings(&[
        (WORK, spent()),
        (SPARE, new_window(room(30.0, 40.0))),
        (RESERVE, new_window(room(5.0, 10.0))),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert_eq!(decision, Decision::Stay, "{:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    assert!(!on_credit, "{line:?}");
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
}

/// A fallback that is also marked overflow stays under the overflow rules:
/// the overflow gate's ALERT is not turned into a move onto it (#3867
/// review).
#[cfg(target_os = "linux")]
#[test]
fn an_overflow_marked_fallback_is_left_to_the_overflow_rules() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(CREDITS));
    let _env = private_env(&f, &c);
    all_spent();
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert_eq!(decision, Decision::Alert, "{:?}", f.logged());
    assert_eq!(got, CycleOutcome::Alerted);
    assert_eq!(swapped_to(&f), None);
    // Finding 4: the line names the profile (`team-credits` here).
    let named = line.as_deref().is_some_and(|l| l.contains(CREDITS));
    assert!(
        named
            && f.logged()
                .iter()
                .any(|g| g.contains(line.as_deref().unwrap()))
    );
}
