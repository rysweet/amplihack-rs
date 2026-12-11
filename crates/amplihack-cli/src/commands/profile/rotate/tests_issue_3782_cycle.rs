//! Issue #3782: a watch cycle cut by a stop request writes no decision.
//!
//! Each test runs the real `run_cycle` on the parent module's 40-login fleet
//! under a temporary HOME, with its stand-in reader, which raises the stop
//! when the test gave one, and a stand-in call that is cancelled. The live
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

thread_local! {
    /// The log's length in bytes when the cycle's first read began.
    static MARK: RefCell<Option<usize>> = const { RefCell::new(None) };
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
    let len = std::fs::read_to_string(&ctx.rs.log).map_or(0, |l| l.len());
    MARK.with(|m| {
        m.borrow_mut().get_or_insert(len);
    });
    read(ctx, snap, live, given, at, start)
}

fn marked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, marked_read)
}

/// The stand-in call on a credit login: the stop cancelled it.
fn cancelled(_: &Ctx, _: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    CallAnswer::Unanswered(CallFault::Cancelled)
}

/// The fleet with a swap due off `work` and a block standing on the credit
/// login, and a watch on it. The cycle is due at `t`.
fn due_swap(f: &Fleet, names: &[String], t: i64) -> Ctx {
    let mut c = watch(f);
    c.measure = Some(marked);
    MARK.with(|m| m.borrow_mut().take());
    c.call_check = Some(cancelled);
    f.mark_overflow(CREDIT);
    set(CREDIT, rd(t, 5.0, 10.0));
    note_limit_block(&f.e.root, &name(CREDIT), t - 60, None, LimitKind::Spend);
    set("work", rd(t, 96.0, 20.0));
    first_two_busy(t, names);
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

/// (a) A stop requested during the walk's first read: the cycle writes its
/// `wake: read` line and the stop line, and nothing else. No swap is made,
/// no swap record is written, and the blocks are as they were.
#[test]
fn a_stopped_cycle_writes_only_its_read_line_and_the_stop_line() {
    let (names, f) = forty();
    private_run(&f, |t| {
        let mut c = due_swap(&f, &names, t);
        c.stop = Some(Arc::new(AtomicBool::new(false)));
        let held = blocks(&f);
        assert!(
            held.contains_key(CREDIT),
            "the block stands before the cycle"
        );
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Stopped);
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
