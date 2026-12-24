//! #3628: a check with a conclusion and a completion time is finished, whatever
//! its status says. One test only: it replaces this process's PATH.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;

use amplihack_launcher::work_summary::{TodoExtractor, WorkSummaryGenerator};

struct NoTodos;

impl TodoExtractor for NoTodos {
    fn extract_todos(&self) -> Vec<serde_json::Value> {
        Vec::new()
    }
}

#[test]
fn a_concluded_check_left_in_progress_reports_its_conclusion() {
    let bin = tempfile::tempdir().unwrap();
    for (name, body) in [
        ("git", "#!/bin/sh\necho feature/parity\n"),
        (
            "gh",
            r#"#!/bin/sh
echo '[{"number":77,"state":"OPEN","statusCheckRollup":[{"status":"IN_PROGRESS","conclusion":"SUCCESS","completedAt":"2026-01-01T00:00:00Z"}]}]'
"#,
        ),
    ] {
        let path = bin.path().join(name);
        fs::write(&path, body).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }
    // SAFETY: the only test in this binary, so no other thread reads the
    // environment while it changes.
    unsafe { std::env::set_var("PATH", bin.path()) };

    let summary = WorkSummaryGenerator::new().generate(&NoTodos);

    assert_eq!(summary.github_state.ci_status.as_deref(), Some("SUCCESS"));
}
