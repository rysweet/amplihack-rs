//! The process that looks the latest release up (issue #3029).

use crate::update::check::start_detached;

// The launcher outlives the lookup, so it has to wait for it: an ended process
// that nobody waited for stays in the process table.
#[cfg(unix)]
#[test]
fn an_ended_lookup_is_waited_for() {
    let mut command = std::process::Command::new("/bin/sh");
    command.args(["-c", "exit 0"]);
    let (pid, waiter) = start_detached(&mut command).expect("start");
    if let Some(waiter) = waiter {
        waiter.join().expect("the waiting thread");
    }
    // Signal 0 still reaches an ended process until it has been waited for.
    // SAFETY: signal 0 sends nothing.
    let found = unsafe { libc::kill(pid as libc::pid_t, 0) };
    assert_eq!(found, -1, "process {pid} was not waited for");
}
