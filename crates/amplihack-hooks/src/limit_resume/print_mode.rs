//! Issue #3791: whether the Claude Code session that ran a hook is
//! interactive. In print mode (`claude -p`) Claude Code does not exit until
//! its async hooks end, so a hook that waits there holds the step open; a
//! print-mode session also has no screen to answer.
//!
//! The session's Claude process is the nearest process of the hook's own
//! user, from the hook's parent up at most [`MAX_ANCESTRY`] processes, whose
//! `comm` or argv[0] basename is `claude`. The walk stops at pid 0 or 1, at
//! a pid already visited and at the first process of another user. The
//! session is interactive only when that process is found, its `cmdline`
//! can be read, no argument after argv[0] is exactly `-p` or `--print`, and
//! its environment, when readable, has no `CLAUDE_CODE_ENTRYPOINT` that
//! starts with `sdk`. Anything else counts as not interactive. Only
//! `/proc` is read: nothing is spawned, and nothing waits or retries.

use super::keys::{MAX_ANCESTRY, ProcFs, ProcView};
use std::path::Path;

/// Whether the session whose hook has parent `parent` is interactive, read
/// from `/proc` with the hook's effective uid `euid`.
pub(crate) fn session_interactive(parent: u32, euid: u32) -> bool {
    let Some(pid) = claude_ancestor(parent, euid) else {
        return false;
    };
    let dir = Path::new("/proc").join(pid.to_string());
    let Ok(cmdline) = std::fs::read(dir.join("cmdline")) else {
        return false;
    };
    let environ = std::fs::read(dir.join("environ")).ok();
    interactive(&cmdline, environ.as_deref())
}

/// The nearest same-user process from `parent` upward that is Claude Code.
fn claude_ancestor(parent: u32, euid: u32) -> Option<u32> {
    let mut pid = parent;
    let mut visited: Vec<u32> = Vec::with_capacity(MAX_ANCESTRY);
    for _ in 0..MAX_ANCESTRY {
        if pid <= 1 || visited.contains(&pid) {
            return None;
        }
        visited.push(pid);
        let entry = ProcFs.entry(pid)?;
        if entry.uid != euid {
            return None;
        }
        let dir = Path::new("/proc").join(pid.to_string());
        let comm = std::fs::read(dir.join("comm")).ok();
        let cmdline = std::fs::read(dir.join("cmdline")).ok();
        if is_claude(comm.as_deref(), cmdline.as_deref()) {
            return Some(pid);
        }
        pid = entry.ppid;
    }
    None
}

/// Whether a process with this `comm` and `cmdline` is Claude Code: its
/// `comm` is `claude`, or its argv[0] basename is. `comm` covers a process
/// that rewrote its argv.
fn is_claude(comm: Option<&[u8]>, cmdline: Option<&[u8]>) -> bool {
    const NAME: &[u8] = b"claude";
    let by_comm = comm.is_some_and(|c| c.strip_suffix(b"\n").unwrap_or(c) == NAME);
    let by_argv0 = cmdline
        .and_then(|c| c.split(|&b| b == 0).next())
        .is_some_and(|a0| a0.rsplit(|&b| b == b'/').next() == Some(NAME));
    by_comm || by_argv0
}

/// Whether Claude Code with this NUL-separated `cmdline` and `environ` runs
/// interactively. Argv decides first, since a print step can inherit an
/// interactive session's `CLAUDE_CODE_ENTRYPOINT`; an unreadable `environ`
/// leaves argv to decide alone.
fn interactive(cmdline: &[u8], environ: Option<&[u8]>) -> bool {
    let mut args = cmdline.split(|&b| b == 0);
    if args.next().is_none_or(<[u8]>::is_empty) {
        return false;
    }
    if args.any(|a| a == b"-p" || a == b"--print") {
        return false;
    }
    let sdk = environ.is_some_and(|e| {
        e.split(|&b| b == 0).any(|v| {
            v.strip_prefix(b"CLAUDE_CODE_ENTRYPOINT=")
                .is_some_and(|x| x.starts_with(b"sdk"))
        })
    });
    !sdk
}

#[cfg(test)]
mod tests {
    use super::{interactive, is_claude};

    #[test]
    fn print_flags_and_sdk_entrypoints_are_not_interactive() {
        assert!(interactive(b"claude\0--resume\0x\0", Some(b"A=1\0")));
        assert!(interactive(b"claude\0", None));
        assert!(!interactive(b"claude\0-p\0do it\0", None));
        assert!(!interactive(
            b"claude\0--print\0",
            Some(b"CLAUDE_CODE_ENTRYPOINT=cli\0")
        ));
        assert!(!interactive(
            b"claude\0",
            Some(b"CLAUDE_CODE_ENTRYPOINT=sdk-ts\0")
        ));
        assert!(interactive(
            b"claude\0",
            Some(b"CLAUDE_CODE_ENTRYPOINT=cli\0")
        ));
        assert!(!interactive(b"", None));
    }

    #[test]
    fn claude_is_named_by_comm_or_argv0() {
        assert!(is_claude(Some(b"claude\n"), None));
        assert!(is_claude(Some(b"sh\n"), Some(b"/usr/bin/claude\0-p\0")));
        assert!(!is_claude(Some(b"node\n"), Some(b"node\0claude\0")));
        assert!(!is_claude(None, None));
    }
}
