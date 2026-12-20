//! Issue #3988: the credit link's steps stopped at each new abort point,
//! then settled by the next `profile rotate`. `spare` is the named credit
//! fallback and a stand-in session runs on its folder, so `profile switch
//! spare` takes the link move in and `profile switch work` the move off the
//! linked login, which leaves `work`'s folder its own link (every move in
//! leaves one).
//! Each check is by inode at each path, without following links, and by
//! what a reader of each path reads.

#![cfg(target_os = "linux")]

use crate::support::fake_proc::{FAKE_PID_BASE, FakeProc};
use crate::support::profile_rotate::*;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

const FALLBACK_VAR: &str = "AMPLIHACK_ROTATE_CREDIT_FALLBACK";
const RECORD: &str = "credit-link.json";

/// A stand-in session on `spare`, started with its folder as the config
/// folder, in the fixture's own process table.
fn session_on_spare(f: &Fixture) -> FakeProc {
    let fake = FakeProc::new();
    fake.process(FAKE_PID_BASE)
        .cmdline(&["claude"])
        .status('S')
        .environ(&[("CLAUDE_CONFIG_DIR", f.root.join("spare").to_str().unwrap())]);
    f.with_proc(&fake);
    fake
}

fn command(f: &Fixture, args: &[&str], abort: Option<&str>) -> std::process::Output {
    let mut c = f.cmd(args);
    c.env(FALLBACK_VAR, "spare");
    if let Some(step) = abort {
        c.env(ABORT_ENV, step);
    }
    let out = c.output().unwrap();
    assert_no_secrets(&out);
    out
}

fn abort_at(f: &Fixture, args: &[&str], step: &str) {
    let out = command(f, args, Some(step));
    assert_eq!(
        out.status.code(),
        Some(86),
        "abort at {step}: {}\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert!(
        f.rotate_dir().join("journal.json").exists(),
        "journal left at {step}"
    );
}

fn ok(f: &Fixture, args: &[&str]) -> String {
    let out = command(f, args, None);
    assert!(
        out.status.success(),
        "{args:?}: {}\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    text(&out.stdout)
}

/// The inode at `p` itself, not following a link.
fn own(p: &Path) -> Option<u64> {
    fs::symlink_metadata(p)
        .ok()
        .filter(|m| m.is_file())
        .map(|m| m.ino())
}

/// The inode a reader of `p` reaches, following a link as the agent CLI does.
fn reads(p: &Path) -> Option<u64> {
    fs::metadata(p).ok().map(|m| m.ino())
}

fn link_target(p: &Path) -> Option<PathBuf> {
    fs::read_link(p).ok()
}

/// No temporary name the link steps make is left in any folder.
fn no_temporary_names(f: &Fixture) {
    for dir in [
        f.home.join(".claude"),
        f.root.join("spare"),
        f.root.join("work"),
    ] {
        for e in fs::read_dir(&dir).unwrap() {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            assert!(
                !name.starts_with(".credentials.json.amplihack-"),
                "{name} left in {}",
                dir.display()
            );
        }
    }
}

/// The link standing: the credit login at the host path with one name,
/// a link to it in spare's folder, and the plan login back in work's.
fn assert_link_stands(f: &Fixture, credit: u64) {
    assert_eq!(own(&f.home_login()), Some(credit));
    assert_eq!(fs::metadata(f.home_login()).unwrap().nlink(), 1);
    assert_eq!(link_target(&f.slot("spare")), Some(f.home_login()));
    assert_eq!(reads(&f.slot("spare")), Some(credit));
    assert_eq!(own(&f.slot("work")), Some(f.live_ino));
    assert_eq!(fs::metadata(f.slot("work")).unwrap().nlink(), 1);
    assert_eq!(own(&f.slot("extra")), Some(f.extra_ino));
    assert!(f.rotate_dir().join(RECORD).exists(), "the link is recorded");
    assert!(!f.rotate_dir().join("journal.json").exists());
    no_temporary_names(f);
}

/// Before the move in, or after the move away: every login a plain file in
/// one place, `work` at the host path, and no record.
fn assert_unlinked(f: &Fixture, spare: u64) {
    assert_eq!(own(&f.home_login()), Some(f.live_ino));
    assert_eq!(fs::metadata(f.home_login()).unwrap().nlink(), 1);
    assert_eq!(own(&f.slot("spare")), Some(spare));
    assert_eq!(fs::metadata(f.slot("spare")).unwrap().nlink(), 1);
    assert_eq!(own(&f.slot("work")), None);
    assert_eq!(own(&f.slot("extra")), Some(f.extra_ino));
    assert!(!f.rotate_dir().join(RECORD).exists(), "no link record");
    assert!(!f.rotate_dir().join("journal.json").exists());
    no_temporary_names(f);
}

/// After the move off the linked `spare` onto `work`: `spare`'s login back
/// in its folder with one name, `work`'s at the host path, and a recorded
/// link to it in `work`'s folder.
fn assert_work_linked(f: &Fixture, spare: u64) {
    assert_eq!(own(&f.home_login()), Some(f.live_ino));
    assert_eq!(fs::metadata(f.home_login()).unwrap().nlink(), 1);
    assert_eq!(own(&f.slot("spare")), Some(spare));
    assert_eq!(fs::metadata(f.slot("spare")).unwrap().nlink(), 1);
    assert_eq!(link_target(&f.slot("work")), Some(f.home_login()));
    assert_eq!(reads(&f.slot("work")), Some(f.live_ino));
    assert_eq!(own(&f.slot("extra")), Some(f.extra_ino));
    assert!(f.rotate_dir().join(RECORD).exists(), "the link is recorded");
    assert!(!f.rotate_dir().join("journal.json").exists());
    no_temporary_names(f);
}

/// Usage under which the recovering cycle moves nothing from `live`.
fn hold(f: &Fixture, live: &str) {
    for p in PROFILES {
        if p == live {
            f.usage(p, 10, 10);
        } else {
            f.usage(p, 99, 99);
        }
    }
}

#[test]
fn a_hand_switch_onto_the_fallback_with_a_session_leaves_a_link() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    ok(&f, &["profile", "switch", "spare"]);
    assert_link_stands(&f, f.spare_ino);
    ok(&f, &["profile", "switch", "work"]);
    assert_work_linked(&f, f.spare_ino);
}

#[test]
fn stopped_after_the_plan_logins_second_name_rolls_back() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    abort_at(&f, &["profile", "switch", "spare"], "rotate-link-in-source");
    // Both readers still read their own login.
    assert_eq!(reads(&f.home_login()), Some(f.live_ino));
    assert_eq!(reads(&f.slot("spare")), Some(f.spare_ino));
    hold(&f, "work");
    let out = ok(&f, &["profile", "rotate"]);
    assert!(
        out.contains("recovery: rolled back an interrupted swap work->spare"),
        "{out}"
    );
    assert_unlinked(&f, f.spare_ino);
}

#[test]
fn stopped_after_the_link_is_made_goes_forward_and_records_it() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    abort_at(&f, &["profile", "switch", "spare"], "rotate-link-in-link");
    assert_eq!(reads(&f.home_login()), Some(f.spare_ino));
    assert_eq!(reads(&f.slot("spare")), Some(f.spare_ino));
    hold(&f, "spare");
    let out = ok(&f, &["profile", "rotate"]);
    assert!(
        out.contains("recovery: finished an interrupted swap work->spare"),
        "{out}"
    );
    assert_link_stands(&f, f.spare_ino);
    assert_eq!(f.ledger().unwrap()["live"], "spare");
}

#[test]
fn stopped_after_the_credit_login_gets_its_name_back_makes_the_link_again() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    ok(&f, &["profile", "switch", "spare"]);
    abort_at(
        &f,
        &["profile", "switch", "work"],
        "rotate-link-through-source",
    );
    // The fallback's folder holds the credit login itself, with the host's
    // inode; the host still reads it.
    assert_eq!(own(&f.slot("spare")), Some(f.spare_ino));
    assert_eq!(reads(&f.home_login()), Some(f.spare_ino));
    hold(&f, "spare");
    let out = ok(&f, &["profile", "rotate"]);
    assert!(
        out.contains("recovery: rolled back an interrupted swap spare->work"),
        "{out}"
    );
    assert_link_stands(&f, f.spare_ino);
}

#[test]
fn stopped_after_a_move_off_the_link_makes_the_incoming_link_goes_forward() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    ok(&f, &["profile", "switch", "spare"]);
    abort_at(&f, &["profile", "switch", "work"], "rotate-link-in-link");
    // The host reads the plan login, through its link too, and spare's
    // folder holds its own login again.
    assert_eq!(reads(&f.home_login()), Some(f.live_ino));
    assert_eq!(reads(&f.slot("work")), Some(f.live_ino));
    assert_eq!(own(&f.slot("spare")), Some(f.spare_ino));
    hold(&f, "work");
    let out = ok(&f, &["profile", "rotate"]);
    assert!(
        out.contains("recovery: finished an interrupted swap spare->work"),
        "{out}"
    );
    assert_work_linked(&f, f.spare_ino);
}

#[test]
fn a_put_back_stopped_after_the_host_step_keeps_the_newer_login_and_links_again() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    ok(&f, &["profile", "switch", "spare"]);
    // The session on spare's folder renews: a temporary file beside the
    // path, renamed over it, which replaces the link with a plain file.
    let tmp = f.root.join("spare").join(".credentials.json.tmp.qa");
    fs::copy(f.home_login(), &tmp).unwrap();
    fs::rename(&tmp, f.slot("spare")).unwrap();
    let newer = own(&f.slot("spare")).unwrap();
    assert_ne!(newer, f.spare_ino);
    hold(&f, "spare");
    abort_at(&f, &["profile", "rotate"], "rotate-link-back-host");
    // The host already reads the newer login.
    assert_eq!(reads(&f.home_login()), Some(newer));
    assert_eq!(reads(&f.slot("spare")), Some(newer));
    ok(&f, &["profile", "rotate"]);
    assert_link_stands(&f, newer);
}

/// Review finding 1: the line a switch and `rotate status` give while the
/// link stands and no rotator runs.
fn needs_rotator(name: &str) -> String {
    format!(
        "credit link: the {name} link's renewal ahead needs a running rotator, and none is running; 'amplihack profile rotate start' starts one"
    )
}

/// Review finding 1: a hand switch that leaves a link with no rotator
/// running and autostart off (the fixture's setting) says on stderr that
/// the renewal ahead needs a rotator, and `rotate status` says the same.
/// A switch that leaves no link says nothing of it.
#[test]
fn a_hand_switch_leaving_a_link_with_autostart_off_says_a_rotator_is_needed() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    let out = command(&f, &["profile", "switch", "spare"], None);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_link_stands(&f, f.spare_ino);
    let err = text(&out.stderr);
    assert!(
        err.contains(&format!("warning: {}", needs_rotator("spare"))),
        "stderr: {err}"
    );
    assert!(!err.contains("started Claude login rotator"), "{err}");
    let status = ok(&f, &["profile", "rotate", "status"]);
    assert!(
        status.contains("credit link: spare folder links to the host sign-in"),
        "{status}"
    );
    assert!(status.contains(&needs_rotator("spare")), "{status}");
    let status_end = status.find(&needs_rotator("spare")).unwrap();
    let linked_end = status
        .find("credit link: spare folder links to the host sign-in")
        .unwrap();
    assert!(linked_end < status_end, "beside the credit link line");
}

/// Review finding 1: with autostart on, a test process still starts no real
/// rotator (the test guard is the autostart route's first gate), so the
/// switch takes the same route as a launch and, starting none, warns.
#[test]
fn a_hand_switch_leaving_a_link_with_autostart_on_takes_the_launch_route() {
    let f = Fixture::new();
    let _fake = session_on_spare(&f);
    let mut c = f.cmd(&["profile", "switch", "spare"]);
    c.env(FALLBACK_VAR, "spare")
        .env("AMPLIHACK_ROTATE_AUTOSTART", "1");
    let out = c.output().unwrap();
    assert_no_secrets(&out);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_link_stands(&f, f.spare_ino);
    let err = text(&out.stderr);
    assert!(
        err.contains(&format!("warning: {}", needs_rotator("spare"))),
        "stderr: {err}"
    );
    assert!(
        !f.rotate_dir().join("rotate.pid").exists(),
        "no rotator was started"
    );
}
