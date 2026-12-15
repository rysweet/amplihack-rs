//! Issue #3914: unit tests for `step.rs`, the test-only step pipes that let
//! a test drive a watching rotator one cycle at a time.
//!
//! Every ordering here is a byte already in a pipe or a pipe end already
//! dropped before `next` is called, so no test waits on another thread and
//! none sleeps or sets a process-wide environment variable.

use super::{Next, Step};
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
    assert!(Step::arm().is_none());
}
