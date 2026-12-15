//! Issue #3791: whether the Claude Code session that ran a hook is
//! interactive. In print mode (`claude -p`) Claude Code does not exit until
//! its async hooks end, so a hook that waits there holds the step open; a
//! print-mode session also has no screen to answer.
//!
//! The session's Claude process is the nearest process of the hook's own
//! user, from the hook's parent up at most [`MAX_ANCESTRY`] processes, that
//! the repository's one Claude rule
//! ([`amplihack_utils::claude_names::is_claude`]) accepts: `comm` or argv[0]
//! basename `claude`, or a `node` process running Claude Code's `cli.js`.
//! The walk stops at pid 0 or 1, at a pid already visited and at the first
//! process of another user.
//!
//! The session is interactive only when that process is found, its
//! `cmdline` can be read, no argument after argv[0] is exactly `-p` or
//! `--print`, and the hook's own `CLAUDE_CODE_ENTRYPOINT` does not start
//! with `sdk`. The entry point is read from the hook's environment, not
//! from the Claude process's `/proc/<pid>/environ`: that file holds only
//! the environment the process was started with, and Claude Code sets the
//! variable at run time when its launcher did not (amplihack's pane
//! launcher removes it), so only the hook, which inherits the run-time
//! value, sees it. Anything else counts as not interactive. Only `/proc`
//! is read: nothing is spawned, and nothing waits or retries.
//!
//! Issue #3896: the same Claude process decides whether the session is the
//! attempt a step supervisor's launch started ([`session_launched_by`]).

use super::keys::{MAX_ANCESTRY, ProcFs, ProcView};
use amplihack_utils::claude_names::is_claude;
use std::ffi::OsStr;
use std::path::Path;

/// The seam over `/proc` the session check reads through: [`ProcFs`] in
/// the hook, an injected tree in tests.
pub trait SessionView: ProcView {
    /// The process's `comm`, or `None` when it cannot be read.
    fn comm(&self, pid: u32) -> Option<Vec<u8>>;
    /// The process's NUL-separated `cmdline`, or `None` when it cannot be
    /// read.
    fn cmdline(&self, pid: u32) -> Option<Vec<u8>>;
}

impl SessionView for ProcFs {
    fn comm(&self, pid: u32) -> Option<Vec<u8>> {
        std::fs::read(Path::new("/proc").join(pid.to_string()).join("comm")).ok()
    }

    fn cmdline(&self, pid: u32) -> Option<Vec<u8>> {
        std::fs::read(Path::new("/proc").join(pid.to_string()).join("cmdline")).ok()
    }
}

/// Whether the session whose hook has parent `parent` is interactive, read
/// through `view` with the hook's effective uid `euid` and the hook's own
/// `CLAUDE_CODE_ENTRYPOINT`, `entrypoint`.
pub fn session_interactive<V: SessionView + ?Sized>(
    view: &V,
    parent: u32,
    euid: u32,
    entrypoint: Option<&OsStr>,
) -> bool {
    let Some(pid) = claude_ancestor(view, parent, euid) else {
        return false;
    };
    let Some(cmdline) = view.cmdline(pid) else {
        return false;
    };
    interactive(&cmdline, entrypoint)
}

/// Issue #3896: whether the session whose hook has parent `parent` is the
/// supervised attempt that the `amplihack` launch `launcher` started: its
/// Claude process, found as for [`session_interactive`], is a child of
/// `launcher`. The launcher names itself in `AMPLIHACK_STEP_SUPERVISED`
/// ([`step_supervisor`](amplihack_utils::rotator_status::note_limit::step_supervisor)).
/// A `claude` started from inside that session inherits the variable, but
/// its parent is the shell of a tool call, Claude Code or the program that
/// spawned it, so it is not the attempt. With no Claude process found, the
/// session is not supervised.
///
/// A pid that is reused cannot pass. The launcher waits for its child, so
/// while the session runs its Claude process's parent is the launcher; were
/// the launcher gone, that process would have been reparented to a reaper.
pub fn session_launched_by<V: SessionView + ?Sized>(
    view: &V,
    parent: u32,
    euid: u32,
    launcher: u32,
) -> bool {
    launcher > 1
        && claude_ancestor(view, parent, euid)
            .and_then(|pid| view.entry(pid))
            .is_some_and(|claude| claude.ppid == launcher)
}

/// The nearest same-user process from `parent` upward that is Claude Code,
/// or `None` when the walk ends without one.
pub fn claude_ancestor<V: SessionView + ?Sized>(view: &V, parent: u32, euid: u32) -> Option<u32> {
    let mut pid = parent;
    let mut visited: Vec<u32> = Vec::with_capacity(MAX_ANCESTRY);
    for _ in 0..MAX_ANCESTRY {
        if pid <= 1 || visited.contains(&pid) {
            return None;
        }
        visited.push(pid);
        let entry = view.entry(pid)?;
        if entry.uid != euid {
            return None;
        }
        if claude_process(view.comm(pid).as_deref(), view.cmdline(pid).as_deref()) {
            return Some(pid);
        }
        pid = entry.ppid;
    }
    None
}

/// Whether a process with this `comm` and `cmdline` is Claude Code, by the
/// shared rule. `comm` covers a process that rewrote its argv.
fn claude_process(comm: Option<&[u8]>, cmdline: Option<&[u8]>) -> bool {
    let comm = comm.map_or_else(String::new, |c| {
        String::from_utf8_lossy(c.strip_suffix(b"\n").unwrap_or(c)).into_owned()
    });
    let argv = cmdline.map_or_else(Vec::new, split_args);
    is_claude(&comm, &argv)
}

/// A NUL-separated `cmdline` as arguments, without the empty piece after
/// the final NUL.
fn split_args(cmdline: &[u8]) -> Vec<String> {
    let body = cmdline.strip_suffix(b"\0").unwrap_or(cmdline);
    if body.is_empty() {
        return Vec::new();
    }
    body.split(|&b| b == 0)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
}

/// Whether Claude Code with this NUL-separated `cmdline`, run with the
/// hook's `CLAUDE_CODE_ENTRYPOINT` `entrypoint`, is interactive. Argv
/// decides first, since a print step can inherit an interactive session's
/// entry point; with no print flag, an `sdk` entry point decides.
fn interactive(cmdline: &[u8], entrypoint: Option<&OsStr>) -> bool {
    let mut args = cmdline.split(|&b| b == 0);
    if args.next().is_none_or(<[u8]>::is_empty) {
        return false;
    }
    if args.any(|a| a == b"-p" || a == b"--print") {
        return false;
    }
    !entrypoint.is_some_and(|e| e.as_encoded_bytes().starts_with(b"sdk"))
}

#[cfg(test)]
mod tests {
    use super::{claude_process, interactive};
    use std::ffi::OsStr;

    #[test]
    fn print_flags_and_sdk_entrypoints_are_not_interactive() {
        let cli = Some(OsStr::new("cli"));
        let sdk = Some(OsStr::new("sdk-cli"));
        assert!(interactive(b"claude\0--resume\0x\0", None));
        assert!(interactive(b"claude\0", cli));
        assert!(!interactive(b"claude\0-p\0do it\0", None));
        assert!(!interactive(b"claude\0--print\0", cli));
        assert!(!interactive(b"claude\0", sdk));
        assert!(!interactive(b"", None));
    }

    #[test]
    fn claude_is_matched_by_the_shared_rule() {
        assert!(claude_process(Some(b"claude\n"), None));
        assert!(claude_process(
            Some(b"sh\n"),
            Some(b"/usr/bin/claude\0-p\0")
        ));
        assert!(claude_process(
            Some(b"node\n"),
            Some(b"node\0/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js\0")
        ));
        assert!(!claude_process(Some(b"node\n"), Some(b"node\0server.js\0")));
        assert!(!claude_process(None, None));
    }
}
