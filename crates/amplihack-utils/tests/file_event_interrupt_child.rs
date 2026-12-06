//! `Waiter::with_interrupt` duplicates the interrupt descriptor with
//! close-on-exec, so the waiter's copy is not visible to a child process.
//!
//! This test starts a child process, so it runs in its own binary. Between
//! fork and exec the child holds a copy of every descriptor open in the test
//! process, and in a shared binary that would include the socket peer of a
//! closed-peer test on a parallel thread. That peer would then not hang up
//! when its test drops it. `file_event_interrupt.rs` holds those tests and
//! starts no process.

#![cfg(target_os = "linux")]

use amplihack_utils::file_event::{SWAP_MASK, Waiter, Watch};
use std::fs;
use std::os::fd::AsFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

fn private_dir() -> tempfile::TempDir {
    let t = tempfile::tempdir().unwrap();
    fs::set_permissions(t.path(), fs::Permissions::from_mode(0o700)).unwrap();
    t
}

fn watch(dir: &std::path::Path) -> Vec<Watch> {
    vec![Watch {
        dir: dir.to_path_buf(),
        name: Some("ledger.json"),
        mask: SWAP_MASK,
    }]
}

fn waiter(dir: &std::path::Path, rx: &UnixStream) -> Waiter {
    Waiter::with_interrupt(&watch(dir), std::process::id(), rx.as_fd()).expect("with_interrupt")
}

#[test]
fn the_waiters_copy_of_the_interrupt_is_not_inherited_by_a_child() {
    let d = private_dir();
    let (_tx, rx) = UnixStream::pair().unwrap();
    let socket = fs::read_link(format!(
        "/proc/self/fd/{}",
        std::os::fd::AsRawFd::as_raw_fd(&rx)
    ))
    .unwrap()
    .to_string_lossy()
    .into_owned();
    let _w = waiter(d.path(), &rx);
    let out = Command::new("sh")
        .args(["-c", "ls -l /proc/self/fd"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let listing = String::from_utf8_lossy(&out.stdout);
    assert!(
        !listing.contains(&socket),
        "child inherited {socket}: {listing}"
    );
}
