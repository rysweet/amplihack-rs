//! Issue #3769: `amplihack profile switch NAME` for a credit login (marked
//! `overflow=`) with a running session moved no login and set no pin; it
//! wrote only the default pointer. Issue #3988 widened that: where the host
//! can make the credit link (as this fixture's can), a running session
//! keeps nothing out. The switch and the rotator move the login, plan or
//! credit, and leave a link in its folder. The pointer-only route stays for
//! a host that cannot make the link, which the lib tests cover
//! (`rotate::tests_switch_candidates`). A parked login is still refused.
//!
//! End to end against the rotate fixture's private HOME and stand-in profile
//! root. The stand-in session is a child the test starts, named `claude`
//! with `CLAUDE_CONFIG_DIR` set to the profile's folder, blocked on a piped
//! stdin. It is linked into the fixture's fake process table, so the scan
//! never reads the host's other processes. Linux-only, as the swap is.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

/// A stand-in session on profile `p`. Kept alive until [`Session::end`] or
/// drop, which kill and reap the child.
struct Session {
    child: Child,
    _proc: FakeProc,
}

impl Session {
    fn start(f: &Fixture, p: &str) -> Self {
        let child = Command::new("cat")
            .arg0("claude")
            .env("CLAUDE_CONFIG_DIR", f.root.join(p))
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start the stand-in session");
        let proc = FakeProc::new();
        proc.link_own(child.id());
        f.with_proc(&proc);
        Self { child, _proc: proc }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn pin(f: &Fixture) -> PathBuf {
    f.rotate_dir().join("pin")
}

fn default_of(f: &Fixture) -> Option<String> {
    fs::read_to_string(f.root.join(".default")).ok()
}

fn credit(f: &Fixture, p: &str) {
    f.ok(&["profile", "overflow", "add", p]);
}

fn assert_log_clean(f: &Fixture) {
    for l in f.log().lines() {
        assert_log_grammar(l, true);
    }
}

#[test]
fn a_credit_login_with_a_session_moves_and_leaves_a_link() {
    let f = Fixture::new();
    credit(&f, "spare");
    let session = Session::start(&f, "spare");

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(ino(&f.home_login()), Some(f.spare_ino), "spare is live");
    assert!(is_link(&f.slot("spare")), "spare's folder holds the link");
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "spare\n");
    assert_eq!(default_of(&f).as_deref(), Some("spare\n"));
    f.assert_each_login_once();
    assert_log_clean(&f);
    assert_no_secrets(&out);
    drop(session);
}

#[test]
fn a_plan_login_with_a_session_moves_and_leaves_a_link() {
    let f = Fixture::new();
    let session = Session::start(&f, "spare");

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(ino(&f.home_login()), Some(f.spare_ino), "spare is live");
    assert!(is_link(&f.slot("spare")), "spare's folder holds the link");
    f.assert_each_login_once();
    drop(session);
}

#[test]
fn a_credit_login_with_no_session_still_moves_and_pins() {
    let f = Fixture::new();
    credit(&f, "spare");

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(ino(&f.home_login()), Some(f.spare_ino), "spare is live");
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "spare\n");
    assert_eq!(default_of(&f).as_deref(), Some("spare\n"));
    assert!(
        f.rotate_dir().join("swap.json").exists(),
        "a switch that moves a login writes the swap record"
    );
}

#[test]
fn the_rotator_moves_onto_a_credit_login_with_a_session() {
    let f = Fixture::new();
    credit(&f, "spare");
    f.usage("work", 100, 100);
    f.usage("extra", 100, 100);
    let session = Session::start(&f, "spare");

    // No reading here states a reset, so the overflow rule takes a credit
    // login only with `--overflow-unknown-reset 1`.
    let out = f.run(&["profile", "rotate", "--overflow-unknown-reset", "1"]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.spare_ino),
        "the rotator moved onto spare:\n{}\nstderr: {}",
        f.log(),
        text(&out.stderr)
    );
    assert!(is_link(&f.slot("spare")), "spare's folder holds the link");
    assert_eq!(default_of(&f), None, "no pointer is written");
    f.assert_each_login_once();
    drop(session);
}

/// A running session hides auto-switch's hold in the snapshot's one skip
/// reason; the pointer-only switch still refuses a parked login. The leased
/// and hosting cases, which need a consistent auto-switch lease, are in
/// `rotate::tests_switch_candidates`.
#[test]
fn a_parked_credit_login_with_a_session_is_still_refused() {
    let f = Fixture::new();
    credit(&f, "spare");
    private_file(
        &f.root
            .join(".auto-switch.d")
            .join("parked")
            .join("spare")
            .join(".credentials.json"),
        "{}",
    );
    let session = Session::start(&f, "spare");
    let before = f.logins();

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert!(
        text(&out.stderr).contains("profile spare is not a rotate candidate (parked)"),
        "{}",
        text(&out.stderr)
    );
    assert_eq!(default_of(&f), None, "no pointer");
    assert!(!pin(&f).exists());
    assert_eq!(f.logins(), before);
    drop(session);
}

/// A switch onto a credit login with a session moves it and takes the hold
/// from an earlier switch, as any switch does.
#[test]
fn a_switch_onto_a_credit_login_with_a_session_takes_the_hold() {
    let f = Fixture::new();
    credit(&f, "spare");
    f.ok(&["profile", "switch", "extra"]);
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "extra\n");
    let session = Session::start(&f, "spare");

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "spare\n");
    assert_eq!(default_of(&f).as_deref(), Some("spare\n"));
    assert!(is_link(&f.slot("spare")), "spare's folder holds the link");
    f.assert_each_login_once();
    drop(session);
}
