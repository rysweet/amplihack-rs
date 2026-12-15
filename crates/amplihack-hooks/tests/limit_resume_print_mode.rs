//! Issue #3791: the real session reader, `print_mode::session_interactive`
//! and `print_mode::claude_ancestor`, against a stand-in process tree.
//!
//! Covers the fail-closed paths the `Deps` stand-ins cannot reach: no
//! Claude ancestor, a process of another user part-way up, an unreadable
//! `/proc` entry, an unreadable Claude `cmdline` and a looping chain. The
//! entry point is the hook's own `CLAUDE_CODE_ENTRYPOINT`, passed in, so a
//! Claude process started without it but running with `sdk-cli` is still
//! seen as a print step.
//!
//! Issue #3896: `print_mode::session_launched_by`, which counts a session
//! as a supervised step attempt only when its Claude process is a child of
//! the launch named by `AMPLIHACK_STEP_SUPERVISED`, against the same trees.

use amplihack_hooks::limit_resume::keys::{MAX_ANCESTRY, ProcEntry, ProcView};
use amplihack_hooks::limit_resume::print_mode::{
    SessionView, claude_ancestor, session_interactive, session_launched_by,
};
use std::collections::HashMap;
use std::ffi::OsStr;

const ME: u32 = 1000;
const OTHER: u32 = 1001;
const NODE_CLAUDE: &[u8] = b"node\0/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js\0";

struct Proc {
    ppid: u32,
    uid: u32,
    comm: Option<&'static [u8]>,
    cmdline: Option<&'static [u8]>,
}

#[derive(Default)]
struct Tree(HashMap<u32, Proc>);

impl Tree {
    fn with(
        mut self,
        pid: u32,
        ppid: u32,
        uid: u32,
        comm: Option<&'static [u8]>,
        cmdline: Option<&'static [u8]>,
    ) -> Self {
        self.0.insert(
            pid,
            Proc {
                ppid,
                uid,
                comm,
                cmdline,
            },
        );
        self
    }

    /// The hook's parent shell, pid 100, under `claude` at pid 50 with
    /// `cmdline`, under init.
    fn claude(cmdline: &'static [u8]) -> Self {
        Tree::default()
            .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
            .with(50, 1, ME, Some(b"claude\n"), Some(cmdline))
    }
}

impl ProcView for Tree {
    fn entry(&self, pid: u32) -> Option<ProcEntry> {
        self.0.get(&pid).map(|p| ProcEntry {
            ppid: p.ppid,
            pgrp: 0,
            tpgid: -1,
            uid: p.uid,
            stdin: None,
        })
    }
}

impl SessionView for Tree {
    fn comm(&self, pid: u32) -> Option<Vec<u8>> {
        self.0.get(&pid)?.comm.map(<[u8]>::to_vec)
    }

    fn cmdline(&self, pid: u32) -> Option<Vec<u8>> {
        self.0.get(&pid)?.cmdline.map(<[u8]>::to_vec)
    }
}

fn reads(tree: &Tree, entrypoint: Option<&str>) -> bool {
    session_interactive(tree, 100, ME, entrypoint.map(OsStr::new))
}

#[test]
fn an_interactive_claude_ancestor_is_interactive() {
    let tree = Tree::claude(b"claude\0--resume\0abc\0");
    assert_eq!(claude_ancestor(&tree, 100, ME), Some(50));
    assert!(reads(&tree, None));
    assert!(reads(&tree, Some("cli")));
}

#[test]
fn print_flags_on_the_claude_ancestor_are_not_interactive() {
    assert!(!reads(&Tree::claude(b"claude\0-p\0do it\0"), None));
    assert!(!reads(&Tree::claude(b"claude\0--print\0"), Some("cli")));
}

#[test]
fn the_hooks_own_sdk_entrypoint_is_not_interactive() {
    // The Claude process's argv carries no print flag and its start-up
    // environment is never read; the hook's run-time value decides.
    assert!(!reads(&Tree::claude(b"claude\0"), Some("sdk-cli")));
    assert!(!reads(&Tree::claude(b"claude\0"), Some("sdk-ts")));
}

#[test]
fn node_hosted_claude_code_is_the_session_process() {
    let tree = Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, 1, ME, Some(b"node\n"), Some(NODE_CLAUDE));
    assert_eq!(claude_ancestor(&tree, 100, ME), Some(50));
    assert!(reads(&tree, None));
}

#[test]
fn a_chain_with_no_claude_ancestor_is_not_interactive() {
    let tree = Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, 1, ME, Some(b"bash\n"), Some(b"bash\0"));
    assert_eq!(claude_ancestor(&tree, 100, ME), None);
    assert!(!reads(&tree, None));
}

#[test]
fn a_process_of_another_user_part_way_up_ends_the_walk() {
    let tree = Tree::default()
        .with(100, 70, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(70, 50, OTHER, Some(b"sudo\n"), Some(b"sudo\0"))
        .with(50, 1, ME, Some(b"claude\n"), Some(b"claude\0"));
    assert_eq!(claude_ancestor(&tree, 100, ME), None);
    assert!(!reads(&tree, None));
}

#[test]
fn an_unreadable_entry_part_way_up_ends_the_walk() {
    // Pid 70 is the shell's parent but has no readable entry.
    let tree = Tree::default()
        .with(100, 70, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, 1, ME, Some(b"claude\n"), Some(b"claude\0"));
    assert_eq!(claude_ancestor(&tree, 100, ME), None);
    assert!(!reads(&tree, None));
}

#[test]
fn an_unreadable_claude_cmdline_is_not_interactive() {
    // Found by `comm`, but its argv cannot be checked for a print flag.
    let tree = Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, 1, ME, Some(b"claude\n"), None);
    assert_eq!(claude_ancestor(&tree, 100, ME), Some(50));
    assert!(!reads(&tree, None));
}

#[test]
fn a_looping_or_overlong_chain_is_not_interactive() {
    let looping = Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"sh\0"))
        .with(50, 100, ME, Some(b"sh\n"), Some(b"sh\0"));
    assert_eq!(claude_ancestor(&looping, 100, ME), None);
    assert!(!reads(&looping, None));

    // Claude sits one step past the walk's limit.
    let mut long = Tree::default();
    let depth = u32::try_from(MAX_ANCESTRY).unwrap();
    for i in 0..depth {
        long = long.with(100 + i, 101 + i, ME, Some(b"sh\n"), Some(b"sh\0"));
    }
    long = long.with(100 + depth, 1, ME, Some(b"claude\n"), Some(b"claude\0"));
    assert_eq!(claude_ancestor(&long, 100, ME), None);
}

/// The supervised attempt's `amplihack` launch.
const LAUNCHER: u32 = 40;

/// The hook's shell, pid 100, under a print-mode `claude` at pid 50, which
/// the launch at [`LAUNCHER`] started.
fn attempt() -> Tree {
    Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, LAUNCHER, ME, Some(b"claude\n"), Some(b"claude\0-p\0"))
        .with(
            LAUNCHER,
            1,
            ME,
            Some(b"amplihack\n"),
            Some(b"amplihack\0claude\0"),
        )
}

#[test]
fn the_attempt_the_launch_started_is_supervised() {
    let tree = attempt();
    assert!(session_launched_by(&tree, 100, ME, LAUNCHER));
    assert!(!session_launched_by(&tree, 100, ME, LAUNCHER + 1));
}

#[test]
fn a_claude_started_inside_the_attempt_is_not_supervised() {
    // A tool call's shell (pid 60) under the attempt's Claude runs `claude
    // -p` (pid 70), whose hook has the shell at pid 100 as its parent. It
    // inherits the marker naming the launch, but its own parent is the tool
    // call's shell.
    let through_a_shell = attempt()
        .with(
            60,
            50,
            ME,
            Some(b"bash\n"),
            Some(b"bash\0-c\0claude -p x\0"),
        )
        .with(70, 60, ME, Some(b"claude\n"), Some(b"claude\0-p\0x\0"))
        .with(100, 70, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"));
    assert_eq!(claude_ancestor(&through_a_shell, 100, ME), Some(70));
    assert!(!session_launched_by(&through_a_shell, 100, ME, LAUNCHER));

    // A shell that execs `claude` leaves the attempt's Claude as its
    // parent, which is still not the launch.
    let exec_from_claude = attempt()
        .with(70, 50, ME, Some(b"claude\n"), Some(b"claude\0-p\0x\0"))
        .with(100, 70, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"));
    assert!(!session_launched_by(&exec_from_claude, 100, ME, LAUNCHER));

    // A program the attempt runs that spawns a bare `claude` itself.
    let from_a_program = attempt()
        .with(60, 50, ME, Some(b"orchestrate\n"), Some(b"orchestrate\0"))
        .with(70, 60, ME, Some(b"claude\n"), Some(b"claude\0-p\0x\0"))
        .with(100, 70, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"));
    assert!(!session_launched_by(&from_a_program, 100, ME, LAUNCHER));
}

#[test]
fn a_session_with_no_claude_process_found_is_not_supervised() {
    let tree = Tree::default()
        .with(
            100,
            LAUNCHER,
            ME,
            Some(b"sh\n"),
            Some(b"/bin/sh\0-c\0hook\0"),
        )
        .with(LAUNCHER, 1, ME, Some(b"amplihack\n"), Some(b"amplihack\0"));
    assert_eq!(claude_ancestor(&tree, 100, ME), None);
    assert!(!session_launched_by(&tree, 100, ME, LAUNCHER));
}

#[test]
fn pid_one_and_zero_never_name_a_launch() {
    let tree = Tree::default()
        .with(100, 50, ME, Some(b"sh\n"), Some(b"/bin/sh\0-c\0hook\0"))
        .with(50, 1, ME, Some(b"claude\n"), Some(b"claude\0-p\0"));
    assert!(!session_launched_by(&tree, 100, ME, 1));
    assert!(!session_launched_by(&tree, 100, ME, 0));
}
