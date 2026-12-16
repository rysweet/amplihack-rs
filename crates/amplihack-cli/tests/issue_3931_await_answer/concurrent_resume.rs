//! Two `recipe resume` processes for one paused run, both inside the window
//! between the alive check and the reopen of `run.json`. Exactly one starts
//! the run; the other exits 1 with "already being resumed" and starts
//! nothing.
//!
//! The event is a source registered in configuration. Its command holds the
//! first resume inside the event check: it opens the FIFO `entered` (the
//! test is blocked reading it), then reads the FIFO `release` until the test
//! writes it. The second resume is run to its end while the first is held
//! there. Nothing sleeps, polls or reads a clock.

#![cfg(target_os = "linux")]

use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use super::fixture::Paused;
use crate::support::recipe_guide::{private_file, show, stdout};

/// The source. Every call is logged. Only the first call after `hold`
/// exists is held; the answer is there from the start.
const HOLDING_SOURCE: &str = r#"#!/bin/sh
cat > /dev/null
echo call >> "$RECORD_DIR/source.calls"
if [ -f "$RECORD_DIR/hold" ]; then
  rm -f "$RECORD_DIR/hold"
  echo in > "$RECORD_DIR/entered"
  cat "$RECORD_DIR/release" > /dev/null
fi
[ -f "$RECORD_DIR/chat.answer" ] || exit 1
printf '{"reply":"%s"}\n' "$(cat "$RECORD_DIR/chat.answer")"
"#;

fn mkfifo(path: &std::path::Path) {
    let status = Command::new("mkfifo")
        .arg("-m")
        .arg("600")
        .arg(path)
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo {}", path.display());
}

fn source_calls(p: &Paused) -> usize {
    p.f.record_opt("source.calls")
        .map_or(0, |s| s.lines().count())
}

#[test]
fn two_resumes_of_one_run_start_it_once() {
    let p = Paused::new("chat", &json!({"channel": "ops"}).to_string());
    let source = p.f.tools.join("chat-source");
    crate::support::exec_stub::write_executable(&source, HOLDING_SOURCE, 0o755);
    private_file(
        &p.f.home.join(".amplihack").join("config.toml"),
        format!(
            "[await.sources.chat]\ncommand = [{:?}]\n",
            source.display().to_string()
        ),
    );
    let dir = p.run_to_pause(&[]);
    let run_id = dir.file_name().unwrap().to_str().unwrap().to_string();
    let calls_at_pause = source_calls(&p);

    // The answer is there, so either resume would start the run.
    private_file(&p.f.records.join("chat.answer"), "ship it");
    let entered = p.f.records.join("entered");
    let release = p.f.records.join("release");
    mkfifo(&entered);
    mkfifo(&release);
    private_file(&p.f.records.join("hold"), "");

    let mut first = p.resume_command(&run_id);
    first
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let first = first.spawn().expect("start the first resume");
    // Should the first resume end without reaching the source, open
    // `entered` read-write so the read below ends (at EOF) instead of
    // blocking forever. A FIFO opened read-write never blocks.
    let watcher = {
        let entered = entered.clone();
        std::thread::spawn(move || {
            let out = first.wait_with_output().unwrap();
            let _ = OpenOptions::new().read(true).write(true).open(&entered);
            out
        })
    };
    let mut said = String::new();
    fs::File::open(&entered)
        .unwrap()
        .read_to_string(&mut said)
        .unwrap();
    assert_eq!(
        said.trim(),
        "in",
        "the first resume ended before its event check: {}",
        show(&watcher.join().unwrap())
    );

    // The first resume is inside its event check: it passed the alive check
    // and has not reopened run.json. The second runs to its end now.
    let second = p.f.run_with_stdin(p.resume_command(&run_id), None);
    let calls_by_second = source_calls(&p) - calls_at_pause - 1;

    // Let the first go on.
    OpenOptions::new()
        .write(true)
        .open(&release)
        .unwrap()
        .write_all(b"go\n")
        .unwrap();
    let first = watcher.join().unwrap();

    assert_eq!(second.status.code(), Some(1), "{}", show(&second));
    assert!(
        String::from_utf8_lossy(&second.stderr).contains("already being resumed"),
        "{}",
        show(&second)
    );
    assert!(stdout(&second).trim().is_empty(), "{}", show(&second));
    assert_eq!(calls_by_second, 0, "the second resume checked nothing");

    assert!(first.status.success(), "{}", show(&first));
    let line: Value = serde_json::from_str(stdout(&first).lines().next().unwrap())
        .unwrap_or_else(|e| panic!("{e}: {}", show(&first)));
    assert_eq!(line["event"], "occurred", "{}", show(&first));
    assert_eq!(line["result"]["reply"], "ship it");
    assert_eq!(p.attempts(), 2, "exactly one resume started the run");
    assert_eq!(p.run_dir(2), dir, "in the same run folder");
    assert_eq!(p.agent_calls(), 1);
    assert!(p.record_bytes(&dir).is_none(), "the record is consumed");

    // With the claim released, a later resume finds nothing to resume.
    let late = p.resume(&run_id);
    assert!(!late.status.success(), "{}", show(&late));
    assert_eq!(p.attempts(), 2, "{}", show(&late));
}
