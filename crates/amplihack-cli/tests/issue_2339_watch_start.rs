//! Issue #2339: a running rotator re-executes the installed binary as
//! `profile rotate watch` when an install replaces it. That start must not
//! run the start-up self-heal. An install switches the binary before it
//! writes the version stamp, so a self-heal there would wait for the install
//! lock with no time limit, run an install inside the rotator, or exit.
//!
//! The built binary is started as a watch under the fixture's temporary
//! HOME, whose stamp names another version, while this test holds the
//! install lock. The watch must record a cycle and leave the stamp and the
//! staged framework as they were. Nothing here reads the host's HOME, its
//! process table or a real rotator.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use crate::support::wait::wait_until_explained;
use std::fs;
use std::os::fd::AsRawFd;
use std::process::{Child, Stdio};

/// A watch this test started, killed and reaped on drop.
struct Watch(Child);

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_watch_neither_installs_nor_waits_for_the_install_lock() {
    let f = Fixture::new();
    // Below every threshold, so the cycle never swaps.
    f.usage("work", 10, 10);
    let amp = f.home.join(".amplihack");
    fs::create_dir_all(&amp).unwrap();
    let stamp = amp.join(".installed-version");
    // Older than any build, so a self-heal would re-stage.
    fs::write(&stamp, "0.0.1\n").unwrap();
    let lock = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(amp.join(".install.lock"))
        .unwrap();
    // SAFETY: flock(2) on a descriptor this test owns; released on drop.
    let held = unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    assert_eq!(held, 0, "the test holds the install lock");

    let fake = FakeProc::new();
    f.with_proc(&fake);
    let err = f.tmp.path().join("watch.err");
    let mut cmd = f.cmd(&["profile", "rotate", "watch", "--interval", "3600"]);
    // The fixture turns self-heal off for every command; this test needs it
    // as an installed binary would have it.
    cmd.env_remove("AMPLIHACK_SKIP_AUTO_INSTALL")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(&err).unwrap());
    let mut watch = Watch(cmd.spawn().unwrap());
    fake.link_own(watch.0.id());

    let mut exited = None;
    wait_until_explained(
        "a cycle recorded by the watch while the install lock is held",
        || {
            if let Ok(Some(status)) = watch.0.try_wait() {
                exited = Some(status);
                return true;
            }
            f.ledger().is_some_and(|l| !l["last_cycle"].is_null())
        },
        || fs::read_to_string(&err).unwrap_or_default(),
    );
    assert!(
        exited.is_none(),
        "the watch ended ({exited:?}): {}",
        fs::read_to_string(&err).unwrap_or_default()
    );
    assert_eq!(fs::read_to_string(&stamp).unwrap(), "0.0.1\n");
    assert!(!amp.join(".claude").exists(), "no framework was staged");
    drop(watch);
    drop(lock);
}
