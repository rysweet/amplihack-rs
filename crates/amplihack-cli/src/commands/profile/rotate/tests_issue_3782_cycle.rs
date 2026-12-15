//! Issue #3782: a watch cycle cut by a stop request writes no decision.
//!
//! Each test runs the real `run_cycle` on the parent module's 40-login fleet
//! under a temporary HOME, with its stand-in reader, which raises the stop
//! when the test gave one, and a stand-in call that raises the stop when the
//! test gave one and is cancelled. Tests (c) and (d) lower the stop again
//! after each read, so it is raised after measurement: by the call in (c),
//! by the live login's re-read in (d). The live
//! login `work` is above `--session-at`, so a swap is due, and the credit
//! login `damson` has a step's block standing, so the cycle calls it. The
//! ledger is the fixture's, under the test's folder. No login is read, no
//! `claude` starts and no request is made.
//!
//! The lines a stopped cycle writes are those after the log's length when
//! the first read began, which is where the stand-in raises the stop. Lines
//! the cycle wrote before it, such as the prelude's notes, are not counted.

use super::*;
use crate::commands::profile::rotate::ledger::OverflowBlock;
use crate::commands::profile::rotate::log::{msg, wake_msg};
use crate::commands::profile::rotate::step_block::note_limit_block;
use crate::commands::profile::usage_cmd::CallFault;
use crate::commands::recipe::run::limit_patterns::LimitKind;

/// The credit login with a standing block.
const CREDIT: &str = "damson";
/// A second credit login with a standing block, for test (a).
const SECOND: &str = "elder";

thread_local! {
    /// The log's length in bytes when the cycle's first read began.
    static MARK: RefCell<Option<usize>> = const { RefCell::new(None) };
    /// Whether the stop is raised after measurement, by the live re-read or
    /// the call, rather than by the walk's reads.
    static LATE: RefCell<bool> = const { RefCell::new(false) };
    /// The log's length in bytes when each call on a credit login began.
    static CALLED: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
    /// The log's length in bytes when the gate's re-read raised the stop.
    static RAISED: RefCell<Option<usize>> = const { RefCell::new(None) };
}

fn log_len(ctx: &Ctx) -> usize {
    std::fs::read_to_string(&ctx.rs.log).map_or(0, |l| l.len())
}

/// The parent's stand-in reader, after noting the log's length at the
/// first read, before that read raises the stop.
fn marked_read(
    ctx: &Ctx,
    snap: &Snap,
    live: Live<'_>,
    given: (&[ProfileName], &[ProfileName]),
    at: i64,
    start: Instant,
) -> Gathered {
    let len = log_len(ctx);
    MARK.with(|m| {
        m.borrow_mut().get_or_insert(len);
    });
    let gathered = read(ctx, snap, live, given, at, start);
    if let Some(stop) = ctx.stop.as_ref().filter(|_| LATE.with(|c| *c.borrow())) {
        stop.store(false, Ordering::Relaxed);
    }
    gathered
}

fn marked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, marked_read)
}

/// The stand-in call on a credit login: a stop requested while it ran, when
/// the test gave one, cancelled it, as `usage_cmd` ends such a call.
fn cancelled(ctx: &Ctx, _: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    CALLED.with(|c| c.borrow_mut().push(log_len(ctx)));
    if let Some(stop) = &ctx.stop {
        stop.store(true, Ordering::Relaxed);
    }
    CallAnswer::Unanswered(CallFault::Cancelled)
}

/// The fleet with a swap due off `work` and a block standing on the credit
/// login, and a watch on it. The cycle is due at `t`.
fn due_swap(f: &Fleet, names: &[String], t: i64) -> Ctx {
    let mut c = watch(f);
    c.measure = Some(marked);
    MARK.with(|m| m.borrow_mut().take());
    LATE.with(|c| *c.borrow_mut() = false);
    CALLED.with(|c| c.borrow_mut().clear());
    c.call_check = Some(cancelled);
    f.mark_overflow(CREDIT);
    set(CREDIT, rd(t, 5.0, 10.0));
    note_limit_block(&f.e.root, &name(CREDIT), t - 60, None, LimitKind::Spend);
    set("work", rd(t, 96.0, 20.0));
    first_two_busy(t, names);
    c
}

/// The fleet with `work`'s week at 96% and its session at 90% (issue #3860:
/// at `--session-at`, so not weekly room above the ceiling), every other
/// plan login's week spent
/// and the credit login unblocked, so the decision moves to the credit
/// login and the credit-entry check calls it. `f` holds the credit login as
/// a profile. The stop is raised by
/// that call only. The cycle is due at `t`.
fn due_credit(f: &Fleet, names: &[String], t: i64) -> Ctx {
    let mut c = watch(f);
    c.measure = Some(marked);
    MARK.with(|m| m.borrow_mut().take());
    LATE.with(|c| *c.borrow_mut() = true);
    CALLED.with(|c| c.borrow_mut().clear());
    c.call_check = Some(cancelled);
    f.mark_overflow(CREDIT);
    set(CREDIT, rd(t, 20.0, 30.0));
    set("work", rd(t, 90.0, 96.0));
    for who in names.iter().map(String::as_str).chain(["spare"]) {
        set(who, rd(t, 50.0, 100.0));
    }
    c
}

fn blocks(f: &Fleet) -> BTreeMap<String, OverflowBlock> {
    f.e.rs.load_ledger().unwrap().unwrap().overflow_blocked
}

/// The message part of each log line written after the first `before`
/// bytes, without its timestamp.
fn written(f: &Fleet, before: usize) -> Vec<String> {
    let log = f.log();
    let lines = log[before..].lines();
    lines
        .map(|l| l.split_once(' ').map_or(l, |(_, m)| m).to_string())
        .collect()
}

/// (a) A stop requested during the call on the first of two credit logins
/// with a standing block: no call is started on the second, and the cycle
/// writes its `wake: read` line and the stop line, and nothing else. No swap is made,
/// no swap record is written, and the blocks are as they were.
#[test]
fn a_stopped_cycle_writes_only_its_read_line_and_the_stop_line() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = due_swap(&f, &names, t);
        f.mark_overflow(SECOND);
        note_limit_block(&f.e.root, &name(SECOND), t - 60, None, LimitKind::Spend);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        let held = blocks(&f);
        assert!(
            held.contains_key(CREDIT) && held.contains_key(SECOND),
            "both blocks stand before the cycle"
        );
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        let called = CALLED.with(|c| c.borrow().len());
        assert_eq!(called, 1, "no call is started after the stop");
        let lines = written(&f, MARK.with(|m| m.borrow().expect("a read")));
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert!(wake_msg::is_read(&lines[0]), "{lines:?}");
        assert_eq!(lines[1], msg::STOPPED, "{lines:?}");
        assert!(f.live_is("work"));
        assert!(!f.e.rs.dir.join("swap.json").exists(), "no swap record");
        assert_eq!(blocks(&f), held, "no block added or removed");
    });
}

/// (b) The same cycle with no stop request runs to its end and writes its
/// decision lines: the due swap's walk and the block the call left standing.
#[test]
fn the_same_cycle_without_a_stop_writes_its_decision_lines() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = due_swap(&f, &names, t);
        c.stop = None;
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_ne!(outcome, CycleOutcome::Stopped);
        let log = f.log();
        assert_eq!(lines_with(&log, "wake: swap due").len(), 1, "{log}");
        assert_eq!(lines_with(&log, "not lifted").len(), 1, "{log}");
        assert!(lines_with(&log, msg::STOPPED).is_empty(), "{log}");
    });
}

/// (c) A stop requested during the credit-entry call on the credit login,
/// after measurement and the cycle line: the call is the only one made, the cancelled call writes no
/// `not entered` line, and after the call the cycle writes at most its
/// `wake: read` line, then the stop line. No due swap's walk line, no swap
/// and no block change. This is the check after the credit-entry call; with
/// it gone, the revalidation would turn the move into a stay and the walk
/// line would be written.
#[test]
fn a_stop_during_the_credit_call_writes_no_decision_line() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).chain([CREDIT]).collect();
    let f = fleet(&refs, &[]);
    private_run(&f, |t| {
        let mut c = due_credit(&f, &names, t);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        let held = blocks(&f);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        let called = CALLED.with(|c| c.borrow().clone());
        assert_eq!(called.len(), 1, "no call after the stop: {called:?}");
        let lines = written(&f, called[0]);
        let (last, before) = lines.split_last().expect("the stop line");
        assert_eq!(last, msg::STOPPED, "{lines:?}");
        assert!(before.len() <= 1, "{lines:?}");
        assert!(before.iter().all(|l| wake_msg::is_read(l)), "{lines:?}");
        let log = f.log();
        assert!(lines_with(&log, "not entered").is_empty(), "{log}");
        assert!(lines_with(&log, "wake: swap due").is_empty(), "{log}");
        assert!(f.live_is("work"));
        assert!(!f.e.rs.dir.join("swap.json").exists(), "no swap record");
        assert_eq!(blocks(&f), held, "no block added or removed");
    });
}

/// The `wake: read` lines both builders write are the lines a stopped cycle
/// keeps, so the match cannot drift from the wording.
#[test]
fn both_read_lines_are_kept_by_a_stopped_cycle() {
    assert!(wake_msg::is_read(&wake_msg::stored(1, 40)));
    let walked = wake_msg::walked(1, 40, 0, 39, wake_msg::Unread::Stop);
    assert!(wake_msg::is_read(&walked));
    assert!(!wake_msg::is_read(msg::STOPPED));
}

/// The stand-in re-read of the live login: a stop requested while it ran.
/// It notes the log's length, raises the stop and answers a fresh reading.
fn live_reread(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    CALLED.with(|c| c.borrow_mut().push(log_len(ctx)));
    if let Some(stop) = &ctx.stop {
        stop.store(true, Ordering::Relaxed);
    }
    (rd((ctx.now)(), 96.0, 20.0), None)
}

/// (d) A stop requested during the live step's re-read of `work`, whose
/// reading is older than an interval: after the re-read the cycle writes at
/// most its `wake: read` line, then the stop line. No cycle line, no due
/// swap's walk line and no swap. This is the check after the live step;
/// with it gone, the cycle line would follow the re-read.
#[test]
fn a_stop_during_the_live_reread_writes_no_cycle_line() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = due_swap(&f, &names, t);
        LATE.with(|c| *c.borrow_mut() = true);
        c.call_check = None; // the re-read alone raises the stop
        c.reread_live = Some(live_reread);
        let mut old = rd(t, 96.0, 20.0);
        old.observed_at = Some(t - 10 * i64::try_from(c.settings.interval).unwrap());
        set("work", old);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        let reread = CALLED.with(|c| c.borrow().clone());
        assert_eq!(reread.len(), 1, "one re-read: {reread:?}");
        let lines = written(&f, reread[0]);
        let (last, before) = lines.split_last().expect("the stop line");
        assert_eq!(last, msg::STOPPED, "{lines:?}");
        assert!(before.len() <= 1, "{lines:?}");
        assert!(before.iter().all(|l| wake_msg::is_read(l)), "{lines:?}");
        let log = f.log();
        assert!(lines_with(&log, "cycle live=").is_empty(), "{log}");
        assert!(lines_with(&log, "wake: swap due").is_empty(), "{log}");
        assert!(f.live_is("work"));
        assert!(!f.e.rs.dir.join("swap.json").exists(), "no swap record");
    });
}

/// The stand-in re-read of the credit login as the gate confirms it: a
/// stop requested while it ran. It raises the stop and answers a fresh
/// reading.
fn target_reread(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    RAISED.with(|r| *r.borrow_mut() = Some(log_len(ctx)));
    if let Some(stop) = &ctx.stop {
        stop.store(true, Ordering::Relaxed);
    }
    (rd((ctx.now)(), 20.0, 30.0), None)
}

/// (e) A stop requested during the gate's re-read of the credit login,
/// whose reading was carried from an earlier cycle: no entry call is started, and
/// the cycle ends stopped. This is the check before each entry call; with
/// it gone, the call would be made.
#[test]
fn a_stop_during_the_gate_starts_no_entry_call() {
    let names = many();
    let refs: Vec<&str> = names.iter().map(String::as_str).chain([CREDIT]).collect();
    let f = fleet(&refs, &[]);
    private_run(&f, |t| {
        let mut c = due_credit(&f, &names, t);
        c.reread = Some(target_reread);
        let carried = Probed {
            carried: true,
            ..rd(t, 20.0, 30.0)
        };
        set(CREDIT, carried);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        let held = blocks(&f);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
        let called = CALLED.with(|c| c.borrow().clone());
        assert!(called.is_empty(), "no call after the stop: {called:?}");
        let raised = RAISED
            .with(|r| r.borrow_mut().take())
            .expect("the gate re-read");
        let lines = written(&f, raised);
        let (last, before) = lines.split_last().expect("the stop line");
        assert_eq!(last, msg::STOPPED, "{lines:?}");
        assert!(before.len() <= 1, "{lines:?}");
        assert!(before.iter().all(|l| wake_msg::is_read(l)), "{lines:?}");
        let log = f.log();
        assert!(lines_with(&log, "not entered").is_empty(), "{log}");
        assert!(f.live_is("work"));
        assert!(!f.e.rs.dir.join("swap.json").exists(), "no swap record");
        assert_eq!(blocks(&f), held, "no block added or removed");
    });
}
