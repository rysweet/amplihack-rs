//! Issue #1621: what an overflow attempt's final-message read makes of the
//! step's result (`attempt::final_result`).
//!
//! The file is created empty before the attempt starts. A success is the
//! step's only when it left a final message to report; a read that fails is
//! named whatever the exit code, so its error is never dropped.

use super::attempt::final_result;
use std::io;

fn file(bytes: &[u8]) -> io::Result<Option<(Vec<u8>, std::fs::Metadata)>> {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    std::fs::write(&path, bytes).unwrap();
    let meta = std::fs::metadata(&path).unwrap();
    Ok(Some((bytes.to_vec(), meta)))
}

#[test]
fn a_written_final_message_is_the_step_s_output() {
    assert_eq!(
        final_result(file(b"codex final 1\n"), true),
        (b"codex final 1\n".to_vec(), None)
    );
    assert_eq!(
        final_result(file(b"partial"), false),
        (b"partial".to_vec(), None)
    );
}

#[test]
fn a_success_with_an_empty_final_message_has_no_result() {
    assert_eq!(final_result(file(b""), true), (Vec::new(), Some("empty")));
}

#[test]
fn a_failure_with_an_empty_final_message_keeps_its_own_result() {
    assert_eq!(final_result(file(b""), false), (Vec::new(), None));
}

#[test]
fn a_final_message_that_is_gone_or_unreadable_is_named_whatever_the_exit_code() {
    for succeeded in [true, false] {
        assert_eq!(
            final_result(Ok(None), succeeded),
            (Vec::new(), Some("missing"))
        );
        let err = io::Error::new(io::ErrorKind::InvalidData, "is a symlink");
        assert_eq!(
            final_result(Err(err), succeeded),
            (Vec::new(), Some("unreadable"))
        );
    }
}
