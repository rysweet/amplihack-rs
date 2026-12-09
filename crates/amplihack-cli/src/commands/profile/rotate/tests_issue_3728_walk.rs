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
//! which login is live and the swap record. None compares a sentence.

use super::super::measure_and_decide_by;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, set_clock, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed, Reading, Reason, Win, Windows};
use crate::commands::profile::rotate::measure::{Gathered, Live, ProbeLabel};
use crate::commands::profile::rotate::observe::{Measurement, Snap, snapshot};
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::rotator_status::swap_record::parse_swap;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

const DAY: i64 = 86_400;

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
/// when given, and of each candidate given.
fn read(
    _: &Ctx,
    _: &Snap,
    live: Live<'_>,
    candidates: &[ProfileName],
    _: &[ProfileName],
    _: i64,
) -> Gathered {
    let (live, live_label) = match live {
        Live::Profile(who) => answer(who.as_str()),
        // A later read of the walk, whose live reading is not used.
        Live::Done => (Probed::platform(), None),
        _ => panic!("the live login is a profile in these tests"),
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

/// The stand-in test call: counted, and accepted when [`ACCEPT`] says so.
fn call(_: &Ctx, who: &ProfileName, live: bool) -> CallAnswer {
    assert!(!live, "the test call is never made on the live login");
    CALLS.with(|c| c.borrow_mut().push(who.to_string()));
    if ACCEPT.with(|a| *a.borrow()) {
        CallAnswer::Accepted
    } else {
        CallAnswer::Declined
    }
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = measure_and_decide_by(ctx, snap, read)?;
    DECIDED.with(|d| d.borrow_mut().push(m.decision.clone()));
    Ok(m)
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
    for var in ["CLAUDE_CONFIG_DIR", "AMPLIHACK_HOME", "CODEX_HOME"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    TABLE.with(|t| t.borrow_mut().clear());
    READS.with(|r| r.borrow_mut().clear());
    CALLS.with(|c| c.borrow_mut().clear());
    DECIDED.with(|d| d.borrow_mut().clear());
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

/// Guidance test (a): with 40 logins, each watch cycle reads the live login
/// and the candidates in order up to the first with room, three here; the
/// other 36 are not read, and no login is read twice in a cycle.
#[test]
fn forty_logins_read_the_live_login_and_three_candidates_each_cycle() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let f = fleet(&refs, &[]);
    private_run(&f, |t0| {
        let mut c = watch(&f);
        for i in 0..3 {
            let t = t0 + 60 * i;
            set("work", rd(t, 10.0, 20.0));
            first_two_busy(t, &names);
            assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stayed);
            let n = usize::try_from(i + 1).unwrap();
            assert_eq!(reads("work"), n);
            for who in &names[..3] {
                assert_eq!(reads(who), n, "{who} is read once in each cycle");
            }
            assert_eq!(
                total_reads(),
                4 * n,
                "only the live login and three candidates"
            );
        }
        assert_eq!(reads("spare"), 0);
        assert!(names[3..].iter().all(|who| reads(who) == 0));
    });
}

/// Scenario (g): one cycle that moves off a live login at its session
/// threshold, with 40 logins. A one-shot cycle reads the live login and all
/// 39 candidates, then the target again in the gate: 41 reads. A watch
/// cycle reads the live login and the candidates up to the first with room,
/// and the gate does not read that target again: 4 reads.
#[test]
fn a_watch_cycle_reads_four_logins_where_a_one_shot_cycle_reads_41() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    for (mode, expected) in [(Mode::OneShot, 41), (Mode::Watch, 4)] {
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
                assert!(names[..3].iter().all(|who| reads(who) == 1));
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

/// Scenario (e): the cycle leaves overflow for `alder` on its last good
/// reading after one accepted test call, with reason `overflow-out`. It
/// reads the live login and `alder` once each and calls `alder` once.
#[test]
fn a_failed_read_and_an_accepted_test_call_leave_overflow_on_the_last_good_reading() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("alder"));
        assert_eq!(swaps().last(), Some(&Reason::OverflowOut));
        assert_eq!(calls(), ["alder"], "one test call");
        assert_eq!((reads("work"), reads("alder")), (1, 1));
        assert_eq!((reads("birch"), reads("spare")), (0, 0));
        // Point 11: the swap record is written from the reading the move used.
        let raw = std::fs::read(f.e.rs.dir.join("swap.json")).expect("a swap record");
        let record = parse_swap(&raw, t + 60).expect("the hook parses the swap record");
        assert_eq!(record.live_login, "alder");
    });
}

/// Point 6: a test call that is not accepted passes the candidate over for
/// the cycle. Each candidate is called at most once, and the cycle does not
/// move to a plan login it could not confirm.
#[test]
fn a_test_call_that_is_not_accepted_passes_the_candidate_over() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        ACCEPT.with(|a| *a.borrow_mut() = false);
        cycle(&mut c, t, Mode::Watch);
        assert!(!f.live_is("alder") && !f.live_is("birch"));
        let made = calls();
        assert!(made.contains(&"alder".to_string()), "{made:?}");
        let mut unique = made.clone();
        unique.dedup();
        assert_eq!(made.len(), unique.len(), "at most one call per login");
        assert!(["work", "alder", "birch"].iter().all(|w| reads(w) <= 1));
    });
}
