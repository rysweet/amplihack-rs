//! Issue #3728, points 5, 6 and 7, through the real watch cycle: the walk
//! of the candidates, the test call on a candidate whose read failed, and
//! the count of usage reads in one cycle.
//!
//! Each test runs the real `run_cycle` on the `tests_issue_2910_fixture`
//! fleet under a temporary HOME (`work` live, `spare` stored, and the
//! invented logins a test adds). The measure step is the real
//! `measure_and_decide_by` with a stand-in reader that counts each read and
//! answers from the test's table, the gate's read and the test call are
//! stand-ins that count too, and the clock is synthetic. No login is read,
//! no `claude` starts and no request is made. `HOME` and the profile root
//! point at the test's folder, and `CLAUDE_CONFIG_DIR`, `AMPLIHACK_HOME`,
//! `CODEX_HOME` and every credential variable are removed for the run.
//!
//! The tests assert on read and call counts, the outcome, the swap reason,
//! which login is live, the swap record and the login a log line names. None
//! compares a sentence.

use super::super::measure_and_decide_by;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, alerts, clock, fleet, lines_with, name, reporter, set_clock, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed, Reading, Reason, Win, Windows};
use crate::commands::profile::rotate::measure::{Gathered, Live, ProbeLabel};
use crate::commands::profile::rotate::observe::{Measurement, Snap, snapshot};
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const DAY: i64 = 86_400;

/// Due swaps with and without a limit on the live login.
#[path = "tests_issue_1906_walk.rs"]
mod due_swap;
/// After the walk ends early, and the second event in the walk's own order.
#[path = "tests_issue_3728_walk_end.rs"]
mod end;
#[path = "tests_issue_3808_expiry.rs"]
mod expiry;
/// Issue #3734: which live logins can still run for the hold after HTTP 429.
#[path = "tests_issue_3734_hold.rs"]
mod hold;
/// Issue #3962: a live 429 well below the swap point, and Rule B.
#[path = "tests_issue_3962_walk.rs"]
mod issue_3962;
/// Issue #3977: the walk-order cases and the lifetime preference.
#[path = "tests_issue_3977_walk.rs"]
mod issue_3977;
/// Issue #3977 part 5: a kept reading whose listed reset has passed.
#[path = "tests_issue_3977_reset.rs"]
mod issue_3977_reset;
#[path = "tests_issue_4158.rs"]
mod issue_4158;
#[path = "tests_issue_4167.rs"]
mod issue_4167;
/// Issue #3808: lifetime preference through the real walk and cycle.
#[path = "tests_issue_3808_selection.rs"]
mod lifetime;
/// Issue #3799: a per-model week on the live login and the walk.
#[path = "tests_issue_3799_cycle.rs"]
mod model_week;
/// Issue #3885: a step limit record or a listed model on the live login.
#[path = "tests_issue_3885_cycle.rs"]
mod model_week_counted;
/// Issue #3885, review round 5: no double move, and the overflow wait.
#[path = "tests_issue_3885_round5.rs"]
mod model_week_round5;
/// Issue #3885, review round 6: the way back, and passed and named resets.
#[path = "tests_issue_3885_round6.rs"]
mod model_week_round6;
/// Issue #3885, review rounds 3 and 4: credits, the API key, the fallback.
#[path = "tests_issue_3885_rounds.rs"]
mod model_week_rounds;
/// Issue #3885, review round 1: thresholds, ranking and the record cases.
#[path = "tests_issue_3885_rulings.rs"]
mod model_week_rulings;
/// Issue #3695: the shared exclude file in the cycle and in the walk.
#[path = "tests_issue_3695_cycle.rs"]
mod shared_exclude;
/// Issue #3782: a cycle cut by a stop request writes no decision.
#[path = "tests_issue_3782_cycle.rs"]
mod stopped_cycle;
/// Issue #3848: a stored walk reading never confirms a swap target.
#[path = "tests_issue_3848_stored.rs"]
mod stored_walk;
/// The logins the walk did not reach, a read declined under a saved retry
/// deadline, the API key after credit logins, and what a walk may start.
#[path = "tests_issue_3728_walk_unread.rs"]
mod unread_logins;

/// The API-key profile the tests that add one mark.
const KEY: &str = "api-key";

/// The table entry that answers for a live login no profile owns.
const UNOWNED: &str = "(unowned)";

thread_local! {
    /// What each login gives when it is read, with the read's label.
    static TABLE: RefCell<BTreeMap<String, (Probed, Option<ProbeLabel>)>> =
        const { RefCell::new(BTreeMap::new()) };
    /// How many times each login was read, by the cycle or by the gate.
    static READS: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
    /// The logins a test call was made on, in order.
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    /// Whether a test call is accepted.
    static ACCEPT: RefCell<bool> = const { RefCell::new(true) };
    /// The decisions of the cycles' measurements, in order.
    static DECIDED: RefCell<Vec<Decision>> = const { RefCell::new(Vec::new()) };
    /// The instant each read of the cycle was given to time itself from.
    static STARTS: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
    /// How long each read takes.
    static SLOW: RefCell<Duration> = const { RefCell::new(Duration::ZERO) };
    /// The plan logins the last measurement counted as unknown.
    static UNKNOWN: RefCell<Vec<ProfileName>> = const { RefCell::new(Vec::new()) };
    /// Issue #3799: for each measurement, whether the decision judged the
    /// live login as a live plan login (`Seen::live_judged`), and whether
    /// the walk's due test (`walk_due::is_due`) counts the swap due had the
    /// decision been a stay.
    static JUDGED: RefCell<Vec<(bool, bool)>> = const { RefCell::new(Vec::new()) };
    /// The logins with no bound account each read was given, in order.
    static UNBOUND: RefCell<Vec<Vec<String>>> = const { RefCell::new(Vec::new()) };
    /// The time each test call was given, in order.
    static GIVEN: RefCell<Vec<Duration>> = const { RefCell::new(Vec::new()) };
}

/// A reading taken at `t`: the session at `session` percent of a window
/// that resets in an hour, and the all-models week at `week` percent of one
/// that resets in three days.
fn rd(t: i64, session: f64, week: f64) -> Probed {
    let reading = if session >= 100.0 || week >= 100.0 {
        Reading::Exhausted {
            session: Some(session),
            week: Some(week),
        }
    } else {
        Reading::Measured { session, week }
    };
    let win = |used, resets_at| Some(Win { used, resets_at });
    Probed {
        reading,
        windows: Windows {
            session: win(session, Some(t + 3600)),
            week: win(week, Some(t + 3 * DAY)),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
        text: false,
    }
}

fn set(who: &str, p: Probed) {
    TABLE.with(|t| t.borrow_mut().insert(who.into(), (p, None)));
}

/// `who` answers every read with HTTP 429.
fn refuse(who: &str) {
    let p = unread();
    TABLE.with(|t| {
        t.borrow_mut()
            .insert(who.into(), (p, Some(ProbeLabel::Http429)))
    });
}

fn reads(who: &str) -> usize {
    READS.with(|r| r.borrow().get(who).copied().unwrap_or(0))
}

fn total_reads() -> usize {
    READS.with(|r| r.borrow().values().sum())
}

fn calls() -> Vec<String> {
    CALLS.with(|c| c.borrow().clone())
}

fn answer(who: &str) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| *r.borrow_mut().entry(who.into()).or_default() += 1);
    TABLE
        .with(|t| t.borrow().get(who).cloned())
        .unwrap_or_else(|| panic!("no reading for {who}"))
}

/// The stand-in for `measure::measure_ordered`: one read of the live login,
/// when given, and of each candidate given, taking [`SLOW`]. It records the
/// instant it was given, and raises the context's stop flag when the test
/// gave one, as a signal arriving during the read would.
fn read(
    ctx: &Ctx,
    _: &Snap,
    live: Live<'_>,
    (candidates, unbound): (&[ProfileName], &[ProfileName]),
    _: i64,
    start: Instant,
) -> Gathered {
    STARTS.with(|s| s.borrow_mut().push(start));
    let unbound = unbound.iter().map(ToString::to_string).collect();
    UNBOUND.with(|u| u.borrow_mut().push(unbound));
    std::thread::sleep(SLOW.with(|s| *s.borrow()));
    if let Some(stop) = &ctx.stop {
        stop.store(true, Ordering::Relaxed);
    }
    let (live, live_label) = match live {
        Live::Profile(who) => answer(who.as_str()),
        // A login no profile owns, answered as [`UNOWNED`].
        Live::Unowned => answer(UNOWNED),
        // A later read of the walk, whose live reading is not used.
        Live::Done => (Probed::platform(), None),
        // The API key, which is never read.
        Live::Platform => (Probed::platform(), None),
        // An excluded login, which is never read (issue #2218).
        Live::Excluded => (Probed::excluded(), None),
    };
    let (mut others, mut labels) = (Vec::new(), Vec::new());
    for who in candidates {
        let (p, label) = answer(who.as_str());
        if let Some(l) = label {
            labels.push((who.clone(), l));
        }
        others.push((who.clone(), p));
    }
    (live, live_label, others, labels)
}

/// The freshness gate's read of a target, counted as a read.
fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    answer(who.as_str())
}

/// The stand-in test call: counted with the time it was given, and accepted
/// when [`ACCEPT`] says so.
fn call(_: &Ctx, who: &ProfileName, live: bool, timeout: Duration) -> CallAnswer {
    // Issue #3997: a move onto the API key makes the same call, with the
    // key in `~/.claude`. The key here serves, and its call is not counted.
    if who.as_str() == KEY {
        return CallAnswer::Accepted;
    }
    assert!(!live, "the test call is never made on the live login");
    CALLS.with(|c| c.borrow_mut().push(who.to_string()));
    GIVEN.with(|g| g.borrow_mut().push(timeout));
    if ACCEPT.with(|a| *a.borrow()) {
        CallAnswer::Accepted
    } else {
        CallAnswer::Declined
    }
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let mut m = measure_and_decide_by(ctx, snap, read)?;
    let decided = std::mem::replace(&mut m.decision, Decision::Stay);
    let due_on_stay = super::due::is_due(ctx, snap, &m);
    m.decision = decided;
    JUDGED.with(|j| j.borrow_mut().push((m.seen.live_judged, due_on_stay)));
    DECIDED.with(|d| d.borrow_mut().push(m.decision.clone()));
    UNKNOWN.with(|u| *u.borrow_mut() = m.unknown_plan.clone());
    Ok(m)
}

/// Issue #3799: [`JUDGED`] for each measurement, in order.
fn judged() -> Vec<(bool, bool)> {
    JUDGED.with(|j| j.borrow().clone())
}

/// The plan logins the last measurement counted as unknown.
fn unknown() -> Vec<ProfileName> {
    UNKNOWN.with(|u| u.borrow().clone())
}

/// How many of the cycles' measurements decided a move onto the API key.
fn key_moves() -> usize {
    DECIDED.with(|d| {
        let d = d.borrow();
        let key = name(KEY);
        d.iter()
            .filter(|d| matches!(d, Decision::Swap { to, .. } if *to == key))
            .count()
    })
}

/// Adds the API-key profile `api-key`, a login with no OAuth, and marks it
/// as overflow; the snapshot places it at the API-key tier by its kind. The
/// watch's login check of the key passes, so the key is a target.
fn api_key(f: &Fleet, c: &mut Ctx) {
    c.key_check = |_| Ok("fake");
    use crate::commands::profile::auto_switch::config::{self, ReadMode};
    use crate::commands::profile::overflow::OverflowEntry;
    use crate::commands::profile::rotate::tests_swap::{CREDS, private};
    f.e.store.add(&name(KEY)).unwrap();
    private(
        &f.e.root.join(KEY).join(".claude.json"),
        r#"{"numStartups":3}"#,
    );
    private(&f.e.root.join(KEY).join(CREDS), "{}");
    config::update(&f.e.root, ReadMode::Editable, |c| {
        c.overflow.push(OverflowEntry::new(name(KEY), 1));
        Ok(())
    })
    .unwrap();
}

/// The walk ended early with no kept reading of `left`: each is counted
/// unknown, so no move onto the API key is decided (#3538), and the cycle
/// line names each with `label`. An ALERT may follow, since no login is
/// known to have room, as it did for reads still running at the deadline
/// before the walk; D10's stay is only for a target the gate rejected, and
/// none was chosen. It is never the `no profile has capacity` wording (D9),
/// and it names the logins left (as holding an overflow login back, or as
/// not measured on the line that keeps the API key unused) or counts them
/// by `label`.
///
/// The callers' live login has its week at or above `--target-week-max`,
/// so it is no eligible plan login, and every plan login the walk read is
/// known to have no room. The #3538 rule that an eligible plan login at or
/// above `--session-at` keeps the API key unused does not apply, so only
/// the logins left unknown keep it unused.
fn assert_left_unknown(f: &Fleet, left: &[String], label: ProbeLabel) {
    let log = f.log();
    assert_eq!(key_moves(), 0, "no API-key move on part of the pool");
    let unknown = unknown();
    for who in left {
        assert!(unknown.contains(&name(who)), "{who}: {unknown:?}");
        let named = format!("{who}:unknown, {}", label.as_str());
        assert!(log.contains(&named), "{named}: {log}");
    }
    for line in alerts(&log) {
        assert!(!line.contains("no profile has capacity"), "{line}");
        let counted = format!("{} unknown ({})", left.len(), label.as_str());
        let named = left.iter().all(|who| line.contains(&format!("{who} (")));
        let not_measured =
            line.contains("may have: ") && left.iter().all(|who| line.contains(who.as_str()));
        assert!(line.contains(&counted) || named || not_measured, "{line}");
    }
}

/// The swap reasons the cycles' measurements decided, in order.
fn swaps() -> Vec<Reason> {
    DECIDED.with(|d| {
        let d = d.borrow();
        let reasons = d.iter().filter_map(|d| match d {
            Decision::Swap { reason, .. } => Some(*reason),
            _ => None,
        });
        reasons.collect()
    })
}

/// The overflow tag the ledger recorded for the last cycle (`in`, `out` or
/// `on`), `None` when it recorded none.
fn recorded_tag(f: &Fleet) -> Option<String> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.last_cycle.and_then(|c| c.overflow)
}

/// A watch on `f`: one context for every cycle, with the stand-in gate
/// read and test call.
fn watch(f: &Fleet) -> Ctx {
    let mut c = ctx_with(&f.e, measure);
    c.settings = reporter();
    c.now = clock;
    c.reread = Some(reread);
    c.call_check = Some(call);
    c
}

fn cycle(c: &mut Ctx, t: i64, mode: Mode) -> CycleOutcome {
    set_clock(t);
    run_cycle(c, mode).expect("the cycle runs")
}

/// The watch keeps `p` as its reading of `who`, taken at `at`, as a cycle
/// that read it would have kept it.
fn keep(c: &mut Ctx, who: &str, p: Probed, at: i64) {
    let snap = snapshot(c, &State::new(c.store.root()).unwrap()).unwrap();
    let probes = (unread(), vec![(name(who), p)]);
    c.stored.keep_cycle(&snap, Some(&probes), at);
}

/// Runs `body` with the test's private environment.
fn private_run(f: &Fleet, body: impl FnOnce(i64)) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
    ]);
    use crate::commands::profile::auto_switch::config::EXCLUDE_FILE_ENV;
    for var in [
        "CLAUDE_CONFIG_DIR",
        "AMPLIHACK_HOME",
        "CODEX_HOME",
        // Issue #3962: the age limit of a 429 stay.
        "AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS",
        EXCLUDE_FILE_ENV,
    ] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    TABLE.with(|t| t.borrow_mut().clear());
    READS.with(|r| r.borrow_mut().clear());
    CALLS.with(|c| c.borrow_mut().clear());
    DECIDED.with(|d| d.borrow_mut().clear());
    STARTS.with(|s| s.borrow_mut().clear());
    UNKNOWN.with(|u| u.borrow_mut().clear());
    JUDGED.with(|j| j.borrow_mut().clear());
    UNBOUND.with(|u| u.borrow_mut().clear());
    GIVEN.with(|g| g.borrow_mut().clear());
    SLOW.with(|s| *s.borrow_mut() = Duration::ZERO);
    ACCEPT.with(|a| *a.borrow_mut() = true);
    body(clock());
}

/// 38 invented plan logins besides `work` and `spare`: 40 logins in all.
/// In candidate order they come before `spare`.
fn many() -> Vec<String> {
    (0..38).map(|i| format!("aspen-{i:02}")).collect()
}

/// The first two candidates have no room below `--session-at`, and every
/// other candidate has room.
fn first_two_busy(t: i64, names: &[String]) {
    for (i, who) in names.iter().enumerate() {
        let session = if i < 2 { 96.0 } else { 10.0 };
        set(who, rd(t, session, 30.0));
    }
    set("spare", rd(t, 10.0, 30.0));
}

/// Guidance test (a): with 40 logins, a watch cycle reads the live login and
/// the candidates in order up to the first with room; the rest are not read,
/// and no login is read twice in a cycle.
///
/// The first cycle has kept nothing, so it reads in name order: `work`,
/// `aspen-00` and `aspen-01` (at 96%, above `--session-at`) and `aspen-02`.
/// The next two read `work` and `aspen-02` only: its kept reading shows the
/// most room, and the two busy logins are not read until the session reset
/// their reading states, since no read before it can show them below the
/// line. After that reset they are read first again. Every read of a cycle
/// is timed from the one instant the walk began.
#[test]
fn forty_logins_read_the_live_login_and_the_candidates_up_to_the_first_with_room() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let f = fleet(&refs, &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        set("work", rd(t0, 10.0, 20.0));
        first_two_busy(t0, &names);
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(reads("work"), 1);
        assert!(names[..3].iter().all(|who| reads(who) == 1));
        assert_eq!(total_reads(), 4, "the live login and three candidates");
        let log = f.log();
        let confirmed = "36 not read after a confirmed candidate";
        assert!(
            lines_with(&log, "wake: read")[0].contains(confirmed),
            "{log}"
        );
        let starts = STARTS.with(|s| s.take());
        assert_eq!(starts.len(), 3, "one read of two logins, then one each");
        assert!(starts.iter().all(|s| *s == starts[0]), "one deadline");
        for i in 1..3 {
            let t = t0 + 60 * i;
            set("work", rd(t, 10.0, 20.0));
            set(&names[2], rd(t, 10.0, 30.0));
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            let n = usize::try_from(i + 1).unwrap();
            assert_eq!((reads("work"), reads(&names[2])), (n, n));
            assert_eq!(
                (reads(&names[0]), reads(&names[1])),
                (2, n - 1),
                "one kept login a cycle, in turn (#4031)"
            );
            assert_eq!(total_reads(), 4 + 3 * (n - 1));
        }
        let t = t0 + 3600;
        set("work", rd(t, 10.0, 20.0));
        set(&names[0], rd(t, 0.0, 30.0));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(
            (reads("work"), reads(&names[0])),
            (4, 3),
            "the reset login first"
        );
        assert_eq!(total_reads(), 12);
        assert_eq!(reads("spare"), 0);
        assert!(names[3..].iter().all(|who| reads(who) == 0));
    });
}

/// Scenario (g): one cycle that moves off a live login at its session
/// threshold, with 40 logins. A one-shot cycle reads the live login and all
/// 39 candidates, then the target again in the gate: 41 reads. Issue #1906
/// changed the watch cycle: the swap is due, so it reads every plan login
/// once before it chooses, and the gate does not read the target again: 40
/// reads, where it read 4 when it stopped at the first candidate with room.
#[test]
fn a_due_swap_in_a_watch_cycle_reads_each_login_once_where_a_one_shot_cycle_reads_41() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    for (mode, expected) in [(Mode::OneShot, 41), (Mode::Watch, 40)] {
        let f = fleet(&refs, &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            set("work", rd(t, 96.0, 20.0));
            first_two_busy(t, &names);
            assert_eq!(cycle(&mut c, t, mode), CycleOutcome::Swapped);
            assert!(f.live_is(&names[2]), "the first candidate with room");
            assert_eq!(total_reads(), expected, "{mode:?}");
            if mode == Mode::Watch {
                assert_eq!(reads("work"), 1);
                assert!(names.iter().all(|who| reads(who) == 1));
            }
        });
    }
}

/// The second event of the issue: the live login is a credit login whose
/// week is spent, and every plan login's read answers HTTP 429. `alder` and
/// `birch` were read four minutes ago, after their windows' resets, with
/// room: session 0%, week 13% and 34%.
fn second_event(f: &Fleet, c: &mut Ctx, t: i64) {
    f.mark_overflow("work");
    set("work", rd(t, 40.0, 100.0));
    for who in ["alder", "birch", "spare"] {
        refuse(who);
    }
    for (who, week) in [("alder", 13), ("birch", 34)] {
        f.history(who, 240, 0, week);
        keep(c, who, rd(t - 240, 0.0, f64::from(week)), t - 240);
    }
}

/// Scenario (e), reversed by issue #3848: `alder`'s read answered HTTP 429,
/// so its last good reading is never the figure a swap is made on. The walk
/// makes no test call on it, whatever a call would answer ([`ACCEPT`]): the
/// gate rejects `alder` without a read, so no answer could change the swap.
/// Issue #3962: the walk reads on after that 429, and `birch` and `spare`
/// answer 429 as well, so no candidate is confirmed. The cycle stays on the
/// overflow login and writes no swap record. It reads each login once, and
/// the stay line names `alder` with its read's label and no call.
#[test]
fn a_failed_read_does_not_leave_overflow_on_the_last_good_reading_and_makes_no_call() {
    for accept in [true, false] {
        let f = fleet(&["alder", "birch"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            second_event(&f, &mut c, t);
            ACCEPT.with(|a| *a.borrow_mut() = accept);
            assert_ne!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
            assert!(f.live_is("work"));
            assert!(calls().is_empty(), "accept={accept}: {:?}", calls());
            // The decision chose `alder`; the gate rejected it without a read
            // (issue #3848). Every login was read once in the walk (#3962).
            assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
            assert_eq!((reads("work"), reads("alder")), (1, 1));
            assert_eq!((reads("birch"), reads("spare")), (1, 1), "#3962: read on");
            assert!(!f.e.rs.dir.join("swap.json").exists(), "no swap record");
            let log = f.log();
            let stay = lines_with(&log, "overflow: staying on work");
            assert!(
                stay.iter().any(|l| l.contains("alder")
                    && l.contains(ProbeLabel::Http429.as_str())
                    && !l.contains("test call")),
                "accept={accept}: {log}"
            );
        });
    }
}

/// A stay on a credit login below its thresholds needs no target. Once each
/// plan login is known to be at or above `--session-at` until a stated
/// reset, a cycle reads the live login and one of them (issue #4031), and no
/// credit login. When the live login reaches a threshold, the cycle also
/// reads the credit login it moves to.
#[test]
fn a_stay_on_a_credit_login_reads_a_credit_login_only_at_a_threshold() {
    let f = fleet(&["alder", "damson"], &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        f.mark_overflow("work");
        f.mark_overflow("damson");
        for who in ["alder", "spare"] {
            set(who, rd(t0, 96.0, 30.0));
        }
        set("damson", rd(t0, 5.0, 10.0));
        set("work", rd(t0, 10.0, 20.0));
        assert_eq!(cycle(&mut c, t0, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!((reads("work"), reads("alder"), reads("spare")), (1, 1, 1));
        assert_eq!(reads("damson"), 0, "a stay below the thresholds");
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        let settled = "1 not read as the decision needed no credit login";
        assert!(wake.iter().any(|l| l.contains(settled)), "{log}");
        let t1 = t0 + 60;
        set("work", rd(t1, 20.0, 20.0));
        assert_eq!(cycle(&mut c, t1, Mode::Watch), CycleOutcome::Stayed);
        assert_eq!(
            (reads("work"), total_reads()),
            (2, 5),
            "the live login and one kept login"
        );
        let t2 = t1 + 60;
        set("work", rd(t2, 90.0, 20.0));
        set("damson", rd(t2, 5.0, 10.0));
        assert_eq!(cycle(&mut c, t2, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("damson"));
        assert_eq!((reads("damson"), reads("alder"), reads("spare")), (1, 2, 2));
        assert_eq!(total_reads(), 8);
    });
}

/// The 40 logins of guidance test (a), and their fleet.
fn forty() -> (Vec<String>, Fleet) {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let f = fleet(&refs, &[]);
    (names, f)
}

/// Issue #3962: a read that answers HTTP 429 does not end the walk. The 429
/// is that login's own, so the walk reads on. With 40 logins, none read
/// before and every read refused, the cycle reads every login once, and does
/// not move.
/// The live login's week is at 96%, above `--target-week-max`, and the
/// usage history shows the first candidate's week spent until a reset
/// still to come, so that candidate counts as known to have no room
/// (#3538, `stored_full`) although its read said nothing. The other 38
/// logins are unknown on their own 429, and only they keep the cycle off the
/// API key; its ALERT names them.
#[test]
fn a_refused_read_does_not_end_the_walk() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = watch(&f);
        api_key(&f, &mut c);
        set("work", rd(t, 50.0, 96.0));
        for who in names.iter().map(String::as_str).chain(["spare"]) {
            refuse(who);
        }
        f.history(&names[0], 240, 50, 100);
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert!(f.live_is("work"), "{outcome:?}");
        assert_eq!((reads("work"), reads(&names[0])), (1, 1));
        for who in names.iter().map(String::as_str).chain(["spare"]) {
            assert_eq!(reads(who), 1, "{who}: read once, after the 429s");
        }
        assert_eq!(total_reads(), names.len() + 2);
        assert!(calls().is_empty(), "no kept reading, so no test call");
        let left: Vec<String> = names[1..].iter().cloned().chain(["spare".into()]).collect();
        assert_left_unknown(&f, &left, ProbeLabel::Http429);
    });
}

/// A stop requested while the walk reads ends it before the next read, and
/// the cycle stops without a swap.
#[test]
fn a_stop_requested_during_the_walk_ends_it_before_the_next_read() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        set("work", rd(t, 96.0, 20.0));
        first_two_busy(t, &names);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        assert_eq!(total_reads(), 2, "the live login and the first candidate");
        assert!(f.live_is("work"));
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(wake.iter().all(|l| l.contains("after a stop request")));
        assert_eq!(wake.len(), 1, "{log}");
    });
}

/// The walk reads no further once the cycle's one deadline has passed: with
/// `--interval 1` the deadline is one second after the walk began, and the
/// first read takes longer, so no candidate after the first is read. The
/// live login's week is at 96%, above `--target-week-max`, and the first
/// candidate's week is spent, so no login read is an eligible plan login.
/// The 38 logins not reached are unknown, and only they keep the cycle off
/// the API key on that one reading. Its ALERT names each of them as not
/// measured.
#[test]
fn the_walk_reads_no_further_after_the_cycle_deadline() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = watch(&f);
        api_key(&f, &mut c);
        c.settings.interval = 1;
        SLOW.with(|s| *s.borrow_mut() = Duration::from_millis(1100));
        set("work", rd(t, 50.0, 96.0));
        first_two_busy(t, &names);
        set(&names[0], rd(t, 50.0, 100.0));
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert!(f.live_is("work"), "{outcome:?}");
        assert_eq!(total_reads(), 2, "the live login and the first candidate");
        let log = f.log();
        let wake = lines_with(&log, "wake: read");
        assert!(
            wake.iter()
                .all(|l| l.contains("after the cycle's deadline"))
        );
        assert_eq!(wake.len(), 1, "{log}");
        let left: Vec<String> = names[1..].iter().cloned().chain(["spare".into()]).collect();
        assert_left_unknown(&f, &left, ProbeLabel::NotReadDeadline);
    });
}

#[path = "tests_issue_4237_watch.rs"]
mod issue_4237;
