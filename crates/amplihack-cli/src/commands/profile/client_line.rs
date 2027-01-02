//! Where a client's unterminated last stderr line leaves a supervised run.
//!
//! The supervisor ends that line before a line of its own. The next attempt is
//! a child amplihack, whose lines and whose client's bytes arrive on one pipe:
//! the child writes a mark as it starts its client, and the supervisor, which
//! removes the mark, ends the line only if other bytes come before it.

use std::io::Write;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

/// Whether the client's last stderr line so far is unterminated.
static LINE_OPEN: AtomicBool = AtomicBool::new(false);

/// Set, to the supervisor's pid, on an attempt that starts on an open line. A
/// launch nested further down only inherits it and writes no mark.
const ENV: &str = "AMPLIHACK_CLIENT_LINE_OPEN";

/// What the child writes just before its client starts.
const MARK: &[u8] = b"\0amplihack.client_start\n";

/// Ends the open line, so a line the supervisor writes next starts a line of
/// its own. Called only where the supervisor writes one: with nothing to
/// write, the client's bytes are passed on as they are.
pub(crate) fn end_client_line() {
    if LINE_OPEN.swap(false, Ordering::Relaxed) {
        eprintln!();
    }
}

/// Records how the stderr an attempt passed on ended. An attempt that passed
/// nothing on leaves the line as it was.
pub(super) fn passed_on(tail: &[u8]) {
    if let Some(last) = tail.last() {
        LINE_OPEN.store(*last != b'\n', Ordering::Relaxed);
    }
}

/// Asks the attempt `cmd` starts for the mark, if the line is open.
pub(super) fn ask_for_mark(cmd: &mut Command) -> Option<Opening> {
    LINE_OPEN.load(Ordering::Relaxed).then(|| {
        cmd.env(ENV, std::process::id().to_string());
        Opening::default()
    })
}

/// Writes the mark, if the supervisor that started this launch asked for it.
/// Returns whether it did.
pub(crate) fn mark_client_start() -> bool {
    let parent = std::os::unix::process::parent_id().to_string();
    let asked = std::env::var_os(ENV).is_some_and(|by| by == parent.as_str());
    asked && std::io::stderr().write_all(MARK).is_ok()
}

/// An attempt's stderr from its start, while the line before it is open.
#[derive(Default)]
pub(super) struct Opening {
    /// Bytes that may be the start of the mark.
    held: Vec<u8>,
    /// Whether the open line has been ended.
    ended: bool,
}

impl Opening {
    /// What to pass on for `chunk`, and whether the mark has now been seen,
    /// after which the stream is passed on as it is.
    pub(super) fn pass(&mut self, chunk: &[u8]) -> (Vec<u8>, bool) {
        let mut data = std::mem::take(&mut self.held);
        data.extend_from_slice(chunk);
        let found = data.windows(MARK.len()).position(|w| w == MARK);
        let after = match found {
            Some(at) => data.split_off(at).split_off(MARK.len()),
            None => {
                let part = (1..MARK.len())
                    .rev()
                    .find(|n| data.ends_with(&MARK[..*n]))
                    .unwrap_or(0);
                self.held = data.split_off(data.len() - part);
                Vec::new()
            }
        };
        if !data.is_empty() && !self.ended {
            self.ended = true;
            data.insert(0, b'\n');
        }
        data.extend(after);
        (data, found.is_some())
    }

    /// What is still held when the stream ends without the mark.
    pub(super) fn rest(mut self) -> Vec<u8> {
        if !self.held.is_empty() && !self.ended {
            self.held.insert(0, b'\n');
        }
        self.held
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn passed(chunks: &[&[u8]]) -> Vec<u8> {
        let mut opening = Some(Opening::default());
        let mut out = Vec::new();
        for chunk in chunks {
            let Some(open) = opening.as_mut() else {
                out.extend_from_slice(chunk);
                continue;
            };
            let (bytes, marked) = open.pass(chunk);
            out.extend(bytes);
            if marked {
                opening = None;
            }
        }
        out.extend(opening.map(Opening::rest).unwrap_or_default());
        out
    }

    #[test]
    fn the_line_is_ended_only_for_bytes_before_the_mark() {
        assert_eq!(passed(&[MARK, b"client"]), b"client");
        assert_eq!(passed(&[b"note\n", MARK, b"client"]), b"\nnote\nclient");
        assert_eq!(passed(&[b"one\n", b"two\n"]), b"\none\ntwo\n");
        assert_eq!(passed(&[MARK]), b"");
    }

    #[test]
    fn a_mark_split_across_reads_is_removed() {
        let (start, end) = MARK.split_at(5);
        assert_eq!(passed(&[start, end, b"client"]), b"client");
        let first = [b"note\n", start].concat();
        assert_eq!(passed(&[&first, end]), b"\nnote\n");
        assert_eq!(passed(&[start]), [b"\n", start].concat());
    }
}
