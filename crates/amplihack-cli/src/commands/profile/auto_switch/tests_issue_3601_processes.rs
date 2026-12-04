//! Probe children and command helpers use private process tables here.

use super::*;
use crate::commands::profile::probe_sandbox::{NO_PERSIST, PROBE_CHILD_ENV};
use std::io::Write;

#[test]
fn probe_children_do_not_make_a_profile_live() {
    let calls: &[&[&str]] = &[
        &["claude", "-p", "/usage", NO_PERSIST],
        &[
            "claude",
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            NO_PERSIST,
        ],
        &[
            "claude",
            "-p",
            "Reply with the single word ok.",
            "--max-turns",
            "1",
            "--tools",
            "",
            NO_PERSIST,
        ],
    ];
    for argv in calls {
        let t = Table::new();
        t.process(100, "claude", argv, "X");
        let env = t.proc_root.join("100/environ");
        let mut file = fs::OpenOptions::new().append(true).open(env).unwrap();
        write!(file, "{PROBE_CHILD_ENV}=1\0").unwrap();
        let l = t.scan();
        assert!(!l.is_live(&n("X")));
        assert!(l.counted().unwrap().is_empty());
    }
}

#[test]
fn unmarked_non_interactive_work_still_protects_its_login() {
    for argv in [
        vec!["claude", "-p", "Complete the work.", NO_PERSIST],
        vec![
            "claude",
            "-p",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--verbose",
            NO_PERSIST,
        ],
        vec![],
    ] {
        let t = Table::new();
        t.process(100, "claude", &argv, "X");
        assert!(t.scan().is_live(&n("X")));
    }
}

#[test]
fn profile_readers_are_helpers_but_launchers_and_unknown_commands_remain_protected() {
    for command in [
        "usage",
        "statusline",
        "list",
        "show",
        "run",
        "login",
        "unrecognised",
    ] {
        let t = Table::new();
        t.process(100, "amplihack", &["amplihack", "profile", command], "X");
        assert_eq!(
            t.scan().is_live(&n("X")),
            matches!(command, "run" | "login" | "unrecognised")
        );
    }
}

#[test]
fn an_unreadable_reader_does_not_protect_a_profile_from_its_arguments() {
    let t = Table::new();
    let dir = t.root.join("X").display().to_string();
    t.process(
        100,
        "amplihack",
        &["amplihack", "profile", "usage", &dir],
        "X",
    );
    fs::remove_file(t.proc_root.join("100/environ")).unwrap();
    fs::create_dir(t.proc_root.join("100/environ")).unwrap();
    let l = t.scan();
    assert!(!l.is_live(&n("X")));
    assert!(l.unreadable().is_empty());
}

#[test]
fn an_unreadable_control_invocation_with_session_evidence_remains_protected() {
    let t = Table::new();
    t.process(
        100,
        "claude",
        &["claude", "-p", "--input-format", "stream-json"],
        "X",
    );
    t.session_file("X", 100);
    fs::remove_file(t.proc_root.join("100/environ")).unwrap();
    fs::create_dir(t.proc_root.join("100/environ")).unwrap();
    assert!(t.scan().is_live(&n("X")));
}
