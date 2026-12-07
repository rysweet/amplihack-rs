//! Issue #3679: a `claude` launch made from inside an agent step that has a
//! hooked launch is not a new step. It writes no `guidance_step_unhooked`
//! and no `guidance_dropped`, and the entry the hooked step took stays
//! reported as read. A real interactive step with no hook still records its
//! drop.
//!
//! Real `amplihack` launcher and `amplihack-hooks` binary, with the #3435
//! harness for the hooked step: its stand-in runs the step's PostToolUse
//! handler once, which delivers the entry, then blocks on a FIFO. The nested
//! launches run while it is blocked, with the step's id inherited in
//! `AMPLIHACK_GUIDANCE_STEP_ID` and a stand-in `claude` that exits at once.
//! There is no sleep, poll or timer.
//!
//! The assertions read record kinds, counts, step ids and JSON fields. None
//! compares the wording of a message.

#![cfg(unix)]

use crate::issue_3435_running_step_guidance::{
    MARKER, Step, executable, standin_claude, start_with,
};
use crate::support::fifo_release;
use crate::support::recipe_guide::{GuideFixture, drop_lines, show, stdout};
use std::path::{Path, PathBuf};
use std::process::Output;

const RUN: &str = "r-3435";
const RUN_ID: &str = "c-3435";

/// A stand-in `claude` that saves the step id it was given, one line per
/// launch, and exits at once.
const QUICK_CLAUDE: &str = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
printf '%s\n' "${AMPLIHACK_GUIDANCE_STEP_ID:-none}" >> "$RECORD_DIR/nested.stepids"
exit 0
"#;

/// A fixture with run [`RUN`] made and one entry appended, and the name of
/// that entry.
fn fixture_with_entry() -> (GuideFixture, String) {
    let f = GuideFixture::new();
    f.make_run(RUN, RUN_ID);
    let o = f.guide_text(&[RUN], MARKER);
    assert!(o.status.success(), "{}", show(&o));
    let entry = Step::entry_name(&o);
    (f, entry)
}

/// An interactive `amplihack claude` launch in run [`RUN`] with the caller's
/// own `--settings`, so amplihack passes no hooks file and the launch is
/// unhooked. `step_id` is the inherited step id, if any.
fn unhooked_launch(f: &GuideFixture, guidance: &Path, step_id: Option<&str>) -> Output {
    let own = f.root.join("own-settings.json");
    std::fs::write(&own, "{}").unwrap();
    let quick = f.root.join("quick-claude");
    executable(&quick, QUICK_CLAUDE);
    let mut c = f.amplihack(&[
        "claude",
        "--subprocess-safe",
        "--",
        "--settings",
        own.to_str().unwrap(),
    ]);
    c.env("AMPLIHACK_AGENT_BINARY", "claude")
        .env("AMPLIHACK_RUN_GUIDANCE_DIRS", guidance)
        .env("AMPLIHACK_RECIPE_RUN_ID", RUN_ID)
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", &quick);
    match step_id {
        Some(id) => c.env("AMPLIHACK_GUIDANCE_STEP_ID", id),
        None => c.env_remove("AMPLIHACK_GUIDANCE_STEP_ID"),
    };
    let o = f.run_with_stdin(c, None);
    assert!(o.status.success(), "{}", show(&o));
    o
}

fn guidance_of(f: &GuideFixture) -> PathBuf {
    f.runs().join(RUN).join("guidance")
}

fn events_of(log: &[serde_json::Value], event: &str) -> Vec<serde_json::Value> {
    log.iter()
        .filter(|l| l["event"] == event)
        .cloned()
        .collect()
}

/// `recipe guidance show <run> --json`: the `read` field of entry `name`.
fn entry_read(f: &GuideFixture, name: &str) -> bool {
    let o = f.run_with_stdin(
        f.amplihack(&["recipe", "guidance", "show", RUN, "--json"]),
        None,
    );
    assert!(o.status.success(), "{}", show(&o));
    let shown: serde_json::Value =
        serde_json::from_str(stdout(&o).trim()).unwrap_or_else(|e| panic!("{e}: {}", show(&o)));
    let entries = shown["entries"].as_array().expect("entries is an array");
    let found: Vec<_> = entries.iter().filter(|e| e["name"] == name).collect();
    assert_eq!(found.len(), 1, "one entry named {name}: {shown}");
    found[0]["read"].as_bool().expect("read is a boolean")
}

#[test]
fn nested_claude_launches_in_a_hooked_step_record_no_drop_and_leave_the_entry_read() {
    let (f, entry) = fixture_with_entry();
    // The hooked step's first hook run delivers the entry, then it blocks.
    let mut step = start_with(
        f,
        "claude",
        &standin_claude(),
        &["--add-dir", "."],
        None,
        &[],
    );
    let id = step.step_id();
    assert!(!id.is_empty());
    let hooked = step.records("guidance_step_hooked");
    assert_eq!(hooked.len(), 1, "{hooked:?}");
    assert_eq!(hooked[0]["step_id"], id.as_str());
    let injected = step.records("guidance_injected");
    assert_eq!(injected.len(), 1, "{injected:?}");
    assert_eq!(injected[0]["step_id"], id.as_str());
    assert_eq!(injected[0]["entry_names"], serde_json::json!([entry]));
    let before = step.f.log(&step.guidance).len();

    // Three nested launches under the same step id, while the step runs.
    for _ in 0..3 {
        let o = unhooked_launch(&step.f, &step.guidance, Some(&id));
        assert!(
            !String::from_utf8_lossy(&o.stderr).contains("launch_form_unsupported"),
            "{}",
            show(&o)
        );
    }
    // Each nested launch passed the inherited id on to its child.
    let passed = step.f.record("nested.stepids");
    assert_eq!(passed.lines().count(), 3, "{passed:?}");
    assert!(passed.lines().all(|l| l == id), "{passed:?}");

    let after: Vec<serde_json::Value> = step.f.log(&step.guidance)[before..].to_vec();
    for event in [
        "guidance_dropped",
        "guidance_step_unhooked",
        "guidance_step_hooked",
    ] {
        assert!(events_of(&after, event).is_empty(), "{event}: {after:?}");
    }
    assert!(entry_read(&step.f, &entry));

    // A later append names no unhooked step and no drop.
    let o = step.guide();
    assert!(drop_lines(&o).is_empty(), "{}", show(&o));
    assert!(!stdout(&o).contains(&id), "{}", show(&o));

    let run = step.live.finish();
    assert!(run.status.success(), "{}", fifo_release::describe(&run));
    let log = step.f.log(&step.guidance);
    assert!(events_of(&log, "guidance_dropped").is_empty(), "{log:?}");
    assert!(
        events_of(&log, "guidance_step_unhooked").is_empty(),
        "{log:?}"
    );
    // Delivered stays delivered.
    assert!(entry_read(&step.f, &entry));
}

/// A real unhooked interactive step records one `guidance_step_unhooked`
/// with its own new step id and one `launch_form_unsupported` drop.
fn assert_unhooked_step_records_its_drop(inherited: Option<&str>) {
    let (f, entry) = fixture_with_entry();
    let guidance = guidance_of(&f);
    unhooked_launch(&f, &guidance, inherited);
    let log = f.log(&guidance);
    let unhooked = events_of(&log, "guidance_step_unhooked");
    assert_eq!(unhooked.len(), 1, "{log:?}");
    let own_id = unhooked[0]["step_id"].as_str().unwrap().to_string();
    assert!(!own_id.is_empty());
    assert_ne!(Some(own_id.as_str()), inherited);
    let dropped = events_of(&log, "guidance_dropped");
    assert_eq!(dropped.len(), 1, "{log:?}");
    assert_eq!(dropped[0]["reason"], "launch_form_unsupported");
    assert!(events_of(&log, "guidance_injected").is_empty(), "{log:?}");
    assert!(!entry_read(&f, &entry));
    // The step's own id, not the inherited one, reaches its child.
    assert_eq!(f.record("nested.stepids").trim(), own_id);
}

#[test]
fn an_unhooked_interactive_step_with_no_inherited_id_still_records_its_drop() {
    assert_unhooked_step_records_its_drop(None);
}

#[test]
fn an_unhooked_interactive_step_whose_inherited_id_has_no_hooked_record_still_records_its_drop() {
    assert_unhooked_step_records_its_drop(Some("c-3435-0123456789abcdef0123456789abcdef"));
}
