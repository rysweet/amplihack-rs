//! Issue #3769: `amplihack profile switch NAME` for a credit login (marked
//! `overflow=`) with a running session moves no login and sets no pin. It
//! writes only the default pointer and the switch record, prints one line
//! and exits 0. A plan login with a running session is still refused, a
//! credit login with no session still moves, and the rotator still does not
//! move onto a credit login with a running session.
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
fn a_credit_login_with_a_session_gets_the_pointer_and_nothing_moves() {
    let f = Fixture::new();
    credit(&f, "spare");
    let session = Session::start(&f, "spare");
    let before = f.logins();

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert_eq!(
        text(&out.stdout).lines().count(),
        1,
        "{}",
        text(&out.stdout)
    );
    assert_eq!(default_of(&f).as_deref(), Some("spare\n"));
    assert!(!pin(&f).exists(), "no rotation pin");
    assert_eq!(f.logins(), before, "no login moved");
    assert!(
        !f.rotate_dir().join("swap.json").exists(),
        "a pointer-only switch writes no swap record"
    );
    let ledger = f.ledger().expect("the switch record");
    assert_eq!(ledger["last_cycle"]["outcome"], "switched");
    assert_log_clean(&f);
    assert_no_secrets(&out);

    // `switch --none` clears the pointer written above.
    f.ok(&["profile", "switch", "--none"]);
    assert_eq!(default_of(&f), None);
    assert_eq!(f.logins(), before);
    drop(session);
}

#[test]
fn a_plan_login_with_a_session_is_still_refused() {
    let f = Fixture::new();
    let session = Session::start(&f, "spare");
    let before = f.logins();

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(1), "{}", text(&out.stdout));
    assert_eq!(default_of(&f), None);
    assert!(!pin(&f).exists());
    assert_eq!(f.logins(), before);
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
fn the_rotator_does_not_move_onto_a_credit_login_with_a_session() {
    let f = Fixture::new();
    credit(&f, "spare");
    f.usage("work", 100, 100);
    f.usage("extra", 100, 100);
    let session = Session::start(&f, "spare");
    let before = f.logins();

    // No reading here states a reset, so the overflow rule takes a credit
    // login only with `--overflow-unknown-reset 1`; the pointer follows that
    // same rule (#3733).
    let out = f.run(&["profile", "rotate", "--overflow-unknown-reset", "1"]);
    // The cycle reached the target choice and skipped `spare` for its
    // session, rather than stopping earlier for some other reason: with the
    // live login spent, it points new launches at `spare` instead (#3733).
    assert_eq!(
        default_of(&f).as_deref(),
        Some("spare\n"),
        "the cycle did not reach the credit choice:\n{}\nstderr: {}",
        f.log(),
        text(&out.stderr)
    );
    assert_eq!(f.logins(), before, "the rotator moved a login");
    assert_eq!(ino(&f.home_login()), Some(f.live_ino));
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

/// An earlier pin is neither cleared nor kept silently: the switch prints
/// that rotation is still held.
#[test]
fn a_pointer_only_switch_names_an_earlier_pin() {
    let f = Fixture::new();
    credit(&f, "spare");
    f.ok(&["profile", "switch", "extra"]);
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "extra\n");
    let session = Session::start(&f, "spare");
    let before = f.logins();

    let out = f.run(&["profile", "switch", "spare"]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    assert_eq!(stdout.lines().count(), 2, "{stdout}");
    assert!(
        stdout.contains("Rotation is still held on extra"),
        "{stdout}"
    );
    assert_eq!(fs::read_to_string(pin(&f)).unwrap(), "extra\n");
    assert_eq!(default_of(&f).as_deref(), Some("spare\n"));
    assert_eq!(f.logins(), before);
    drop(session);
}
