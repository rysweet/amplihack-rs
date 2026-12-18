//! Issue #3977, part 4, at the process boundary: the real
//! `amplihack-hooks limit-resume` under a stand-in `claude -p` that no step
//! supervisor started, on `~/.claude`, after a spend-limit 429 on the live
//! login.
//!
//! The hook hands the stop to a stand-in `amplihack profile note-limit`,
//! which records its call in a file. The test waits for that file with an
//! inotify watch, checks that the hook is still running, and only then
//! writes the swap record the rotator writes after a move. The hook must
//! then end with exit 2 and `RESUME_MSG`, the wake that continues the turn.
//! On main the hook ended at once with `not-interactive` after the hand-off,
//! so the session ended instead of continuing on the next login.
//!
//! Nothing here sleeps or polls. The waits are inotify and pidfd waits with
//! a generous deadline that only a broken hook reaches, and the hook's own
//! wait is the existing one, ended here by the record's write.
#![cfg(target_os = "linux")]

#[path = "support/limit_resume_harness.rs"]
mod harness;
#[path = "../../../tests/support/isolated_hook.rs"]
mod isolated_hook;

use amplihack_hooks::limit_resume::RESUME_MSG;
use amplihack_hooks::limit_resume::move_resume::NOT_INTERACTIVE;
use amplihack_utils::file_event::{Waiter, Watch, Woke};
use harness::{
    StandInRotator, exec_stub, field, now, private_dir, private_file, rfc3339, write_ledger,
};
use isolated_hook::HookSandbox;
use serde_json::json;
use std::fs;
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::{Duration, Instant};

/// Far below the hook's own wait; only a hook that never hands the stop on
/// or never wakes reaches it.
const LIMIT: Duration = Duration::from_secs(60);

/// `IN_CLOSE_WRITE`: a file opened for writing was closed.
const IN_CLOSE_WRITE: u32 = 0x0000_0008;

const STOP: &str = "API Error: 429 You have reached your specified API usage limits.";

/// A stand-in `amplihack` that answers the lookup's `--version` probe, and
/// answers `profile note-limit -- <login>` by writing its arguments and the
/// stop text it was given to `noted`. Only
/// built-ins: the hook's `PATH` is an empty directory.
fn stand_in_amplihack(dir: &Path) -> std::path::PathBuf {
    let bin = dir.join("amplihack");
    let noted = dir.join("noted");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = --version ]; then echo 'amplihack 0.0.0'; exit 0; fi\n\
         out=''; for a in \"$@\"; do out=\"$out[$a]\"; done\n\
         stop=''; while IFS= read -r l || [ -n \"$l\" ]; do stop=\"$stop$l\"; done\n\
         printf '%s\\n%s\\n' \"$out\" \"$stop\" > '{noted}'\n\
         exit 0\n",
        noted = noted.display(),
    );
    exec_stub::write_executable(&bin, script, 0o700);
    bin
}

/// Starts the hook under a `/bin/sh` named `claude` with `-p` in its
/// arguments, as Claude Code in print mode runs a hook command.
fn spawn_print_session(sandbox: &HookSandbox, amplihack: &Path, payload: &[u8]) -> Child {
    let home = sandbox.home();
    let empty_path = sandbox.root().join("empty-path");
    private_dir(&empty_path);
    let mut claude = sandbox.command("/bin/sh");
    claude
        .arg0("claude")
        .args(["-c", "\"$HOOK\" limit-resume; exit $?", "claude"])
        .args(["-p", "step-prompt"])
        .env("HOOK", env!("CARGO_BIN_EXE_amplihack-hooks"))
        .env("HOME", &home)
        .env("PATH", &empty_path)
        .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", sandbox.profiles())
        .env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "1")
        .env("AMPLIHACK_AMPLIHACK_BINARY_PATH", amplihack)
        .env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("AMPLIHACK_STEP_SUPERVISED")
        .env_remove("TMUX")
        .env_remove("TMUX_PANE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = claude.spawn().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    stdin.write_all(payload).unwrap();
    drop(stdin);
    child
}

#[test]
fn a_print_mode_session_waits_for_the_move_and_is_woken_by_its_swap_record() {
    let sandbox = HookSandbox::new();
    let home = sandbox.home();
    private_dir(&home);
    let root = sandbox.profiles();
    private_dir(&root);
    // The ledger names `spare` live; the rotator runs.
    write_ledger(&root, "stayed", -30);
    let _rotator = StandInRotator::start(&root);
    let rotate = root.join(".auto-switch.d/rotate");
    // No record yet, so the hook's snapshot is "none".
    private_file(&rotate.join("swap.json"), b"{}");

    let stub = sandbox.root().join("stand-in-amplihack");
    private_dir(&stub);
    let amplihack = stand_in_amplihack(&stub);

    // The session stopped five seconds ago: its transcript's last entry.
    let stopped = now() - 5;
    let transcript = sandbox.project().join("transcript.jsonl");
    let line = json!({"type": "assistant", "timestamp": rfc3339(stopped)});
    private_file(&transcript, format!("{line}\n").as_bytes());
    let payload = json!({
        "hook_event_name": "StopFailure",
        "session_id": "3977-print-mode",
        "transcript_path": transcript,
        "error": "rate_limit",
        "error_details": "429",
        "last_assistant_message": STOP
    })
    .to_string();

    let mut noted = Waiter::new(
        &[Watch {
            dir: stub.clone(),
            name: Some("noted"),
            mask: IN_CLOSE_WRITE,
        }],
        std::process::id(),
    )
    .unwrap();
    let start = Instant::now();
    let mut claude = spawn_print_session(&sandbox, &amplihack, payload.as_bytes());

    // The hand-off: the hook started `amplihack profile note-limit -- spare`.
    let woke = noted.wait(start + LIMIT).unwrap();
    assert_eq!(woke, Woke::File(0), "the stop was never handed on");
    let call = fs::read_to_string(stub.join("noted")).unwrap();
    let mut lines = call.lines();
    assert_eq!(
        lines.next(),
        Some("[profile][note-limit][--][spare]"),
        "{call}"
    );
    assert!(lines.next().is_some_and(|s| s.contains("429")), "{call}");

    // After the hand-off the session is still there, waiting for the move.
    // On main it had already ended with `not-interactive`, or ends with exit
    // 0 below whatever is written.
    assert!(
        claude.try_wait().unwrap().is_none(),
        "the session ended before the move"
    );
    let log = root.join(".auto-switch.d/resume/resume.log");
    assert!(
        fs::read_to_string(&log).unwrap_or_default().is_empty(),
        "the hook logged an end before the move"
    );

    // The move: the rotator's swap record, written as it writes it.
    let at = now();
    let record = json!({
        "seq": 1,
        "live_login": "work",
        "from_login": "spare",
        "swapped_at": at,
        "reading": {"session": 10, "week": 20, "measured_at": at}
    });
    let tmp = rotate.join(".swap.json.tmp");
    private_file(&tmp, record.to_string().as_bytes());
    fs::rename(&tmp, rotate.join("swap.json")).unwrap();

    // Ended by the write: the stand-in session exits with the hook's status.
    let mut gone = Waiter::new(&[], claude.id()).unwrap();
    let woke = gone.wait(start + LIMIT).unwrap();
    assert_eq!(woke, Woke::ProcessGone, "the hook did not end on the move");
    let out = claude.wait_with_output().unwrap();
    assert_eq!(
        out.status.code(),
        Some(2),
        "stderr: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stdout.is_empty());
    assert_eq!(out.stderr, format!("{RESUME_MSG}\n").into_bytes());

    let log = fs::read_to_string(&log).unwrap();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 1, "{log}");
    assert_eq!(field(lines[0], "outcome"), Some("not-resumed"), "{log}");
    assert_eq!(field(lines[0], "detail"), Some(NOT_INTERACTIVE), "{log}");
    assert_eq!(field(lines[0], "swap_seq"), Some("1"), "{log}");
    assert_eq!(field(lines[0], "swap_live"), Some("work"), "{log}");
    // No screen to type into: no pane is named and no keys are sent.
    assert_eq!(field(lines[0], "pane"), None, "{log}");
    assert_eq!(field(lines[0], "keys_sent"), None, "{log}");
}
