//! Issue #3691: `InFlight::wait_key` blocks on the jobs' channel with no
//! timeout. Its bound is the job's own end: the job's result, its own
//! deadline, a panic or a cancellation. These tests pin each of those ends
//! and that results for other keys are kept for the next `collect`.
//! Wired from `prelude.rs`.

use crate::commands::profile::rotate::inflight::{InFlight, Job};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

const SLOW: Duration = Duration::from_millis(300);

fn fl() -> InFlight<&'static str, &'static str> {
    InFlight::with_cancel(Duration::from_secs(60), Arc::new(AtomicBool::new(false)))
}

#[test]
fn wait_key_ends_at_the_jobs_own_deadline_and_keeps_other_results() {
    let mut fl = fl();
    // The job waits for an answer that never comes, up to its own deadline,
    // as a read does on its HTTP or probe deadline.
    let (never_tx, never_rx) = channel::<()>();
    let slow: Job<&'static str> = Box::new(move || match never_rx.recv_timeout(SLOW) {
        Ok(()) => "answered",
        Err(_) => "deadline",
    });
    let fast: Job<&'static str> = Box::new(|| "other");
    let start = Instant::now();
    fl.start_all(vec![("target", slow), ("other", fast)], 2);
    assert_eq!(fl.wait_key(&"target"), Some("deadline"));
    assert!(start.elapsed() >= SLOW, "{:?}", start.elapsed());
    assert!(!fl.busy(&"target"));
    assert_eq!(
        fl.collect(),
        vec![("other", "other")],
        "a result taken while waiting is kept for the next collect"
    );
    drop(never_tx);
}

#[test]
fn wait_key_returns_none_when_the_job_panics() {
    let mut fl = fl();
    let boom: Job<&'static str> = Box::new(|| panic!("read failed"));
    fl.start_all(vec![("target", boom)], 1);
    assert_eq!(fl.wait_key(&"target"), None);
    assert_eq!(fl.take_panicked(), vec!["target"]);
}

#[test]
fn wait_key_returns_none_when_the_job_is_cancelled() {
    let mut fl = InFlight::with_cancel(Duration::from_secs(60), Arc::new(AtomicBool::new(true)));
    let job: Job<&'static str> = Box::new(|| "ran");
    fl.start_all(vec![("target", job)], 1);
    assert_eq!(fl.wait_key(&"target"), None);
    assert!(!fl.busy(&"target"));
}

#[test]
fn wait_key_returns_at_once_for_a_key_not_in_flight() {
    let mut fl = fl();
    let start = Instant::now();
    assert_eq!(fl.wait_key(&"target"), None);
    assert!(start.elapsed() < SLOW);
}
