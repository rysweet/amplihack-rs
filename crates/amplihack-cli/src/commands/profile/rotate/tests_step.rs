//! Issue #3914: unit tests for `step.rs`, the test-only step pipes that let
//! a test drive a watching rotator one cycle at a time.
//!
//! Every ordering here is a byte already in a pipe or a pipe end already
//! dropped before `next` is called, so no test waits on another thread and
//! none sleeps or sets a process-wide environment variable.

use super::{Next, Step, arm_with};
use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::AtomicBool;

/// A step whose pipes the test holds the other ends of: the step pipe's
/// write end and the done pipe's read end.
fn stepped() -> (Step, std::io::PipeWriter, std::io::PipeReader) {
    let (trigger, ask) = std::io::pipe().unwrap();
    let (said, done) = std::io::pipe().unwrap();
    let step = Step {
        trigger: File::from(OwnedFd::from(trigger)),
        done: File::from(OwnedFd::from(done)),
    };
    (step, ask, said)
}

fn done_bytes(mut said: std::io::PipeReader, step: Step) -> usize {
    drop(step);
    let mut all = Vec::new();
    said.read_to_end(&mut all).unwrap();
    all.len()
}

#[test]
fn a_step_byte_starts_one_cycle_after_saying_the_last_one_ended() {
    let (mut step, mut ask, said) = stepped();
    ask.write_all(&[1, 1]).unwrap();
    let stop = AtomicBool::new(false);
    assert_eq!(step.next(None, &stop), Next::Cycle);
    assert_eq!(step.next(None, &stop), Next::Cycle);
    assert_eq!(done_bytes(said, step), 2, "one byte per ended cycle");
}

#[test]
fn a_byte_on_the_stop_pipe_ends_the_wait_without_a_cycle() {
    let (mut step, _ask, said) = stepped();
    let (mut tx, rx) = UnixStream::pair().unwrap();
    tx.write_all(&[1]).unwrap();
    let stop = AtomicBool::new(false);
    assert_eq!(step.next(Some(&rx), &stop), Next::Stop);
    assert_eq!(done_bytes(said, step), 1);
}

#[test]
fn a_set_stop_flag_ends_the_wait_even_with_a_step_waiting() {
    let (mut step, mut ask, _said) = stepped();
    ask.write_all(&[1]).unwrap();
    let stop = AtomicBool::new(true);
    assert_eq!(step.next(None, &stop), Next::Stop);
}

#[test]
fn an_ended_step_pipe_gives_the_rotator_back_to_its_interval() {
    let (mut step, ask, _said) = stepped();
    drop(ask);
    let stop = AtomicBool::new(false);
    assert_eq!(step.next(None, &stop), Next::Unarmed);
}

#[test]
fn a_rotator_no_test_armed_is_not_stepped() {
    // The test process names no step fds, so nothing is armed.
    assert!(matches!(Step::arm(), Ok(None)));
}

fn os(s: &str) -> Option<&OsStr> {
    Some(OsStr::new(s))
}

/// Issue #3914: a named fd that cannot be armed is refused, so the rotator
/// ends and the test reads end of file on the done pipe, rather than running
/// on `--interval` and never writing a byte.
#[test]
fn a_named_step_fd_that_cannot_be_armed_is_refused() {
    let fifo = |_| true;
    // Without the guard.
    assert!(arm_with(os("7"), os("8"), None, fifo).is_err());
    // Only one of the two named.
    assert!(arm_with(os("7"), None, os("1"), fifo).is_err());
    assert!(arm_with(None, os("8"), os("1"), fifo).is_err());
    // Not an inherited pipe.
    assert!(arm_with(os("7"), os("8"), os("1"), |_| false).is_err());
    // Below 3, or not a number.
    assert!(arm_with(os("0"), os("8"), os("1"), fifo).is_err());
    assert!(arm_with(os("7"), os("x"), os("1"), fifo).is_err());
    // The same fd for both.
    assert!(arm_with(os("7"), os("7"), os("1"), fifo).is_err());
}

#[test]
fn no_named_step_fd_is_not_a_refusal() {
    assert!(matches!(arm_with(None, None, os("1"), |_| true), Ok(None)));
}

/// A cycle of a stepped rotator (`wait_all`) has no deadline, so its reads
/// end only when they end; any other cycle keeps the interval's deadline.
#[test]
fn a_stepped_cycle_has_no_deadline_and_any_other_cycle_has_one() {
    use crate::commands::profile::rotate::cycle::Ctx;
    use crate::commands::profile::rotate::measure::cycle_deadline;
    use crate::commands::profile::rotate::{TuneFlags, settings};
    use crate::commands::profile::store::ProfileStore;
    let tmp = tempfile::tempdir().unwrap();
    let s = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    let interval = std::time::Duration::from_secs(s.interval);
    let mut ctx = Ctx::new(
        ProfileStore::new(tmp.path().join("root")),
        tmp.path().join("home"),
        s,
    );
    let start = std::time::Instant::now();
    assert!(!ctx.wait_all, "a new context is not stepped");
    assert_eq!(
        ctx.cycle_deadline(start),
        Some(cycle_deadline(start, interval))
    );
    ctx.wait_all = true;
    assert_eq!(ctx.cycle_deadline(start), None);
}
