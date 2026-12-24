//! #3628: a check with a conclusion and a completion time is finished, whatever
//! its status says; a CI wait records which checks keep it waiting.

#![cfg(target_os = "linux")]

use std::fs;

use serde_json::json;

use super::ci_wait::{fake_sleep, read_and_decide, wait};
use super::support::Harness;

#[test]
fn a_concluded_check_left_in_progress_is_finished() {
    for (conclusion, completed_at, state) in [
        (json!("success"), json!("2026-01-01T00:00:00Z"), "passed"),
        (json!("failure"), json!("2026-01-01T00:00:00Z"), "failed"),
        (json!(null), json!(null), "pending"),
    ] {
        let h = Harness::new();
        fs::write(
            h.gh.join("check-runs.json"),
            json!({"check_runs":[{"name":"build","status":"in_progress",
                "conclusion":conclusion,"completed_at":completed_at}]})
            .to_string(),
        )
        .unwrap();
        let reading = read_and_decide(&h, false);
        assert_eq!(reading["checks"]["state"], state, "{reading}");
        if state != "pending" {
            // A finished record ends the wait on its first reading.
            fake_sleep(&h, "exit 1");
            let result = wait(&h, "37");
            assert_eq!(result["checks_state"], state, "{result}");
        }
    }
}

#[test]
fn a_wait_records_that_no_check_is_reported_yet() {
    let h = Harness::new();
    h.set_checks("");
    read_and_decide(&h, false);
    fake_sleep(
        &h,
        r#"[ "$(wc -l < "$GH_STATE/sleeps")" -lt 3 ] ||
printf 'quartz-check\tpass\t0\n' > "$GH_STATE/checks""#,
    );
    let result = wait(&h, "37");
    assert_eq!(result["checks_state"], "passed", "{result}");
    let log = fs::read_to_string(h.state.join("turns/001/wait.err")).unwrap();
    let said = log.matches("no check is reported yet").count();
    assert_eq!(said, 1, "{log}");
}

#[test]
fn a_wait_records_the_pending_names_each_time_the_set_changes() {
    let h = Harness::new();
    h.set_checks("quartz-check\tpending\t0\nbasalt-check\tpending\t0\n");
    read_and_decide(&h, false);
    fake_sleep(
        &h,
        r#"case "$(wc -l < "$GH_STATE/sleeps")" in
2) printf 'quartz-check\tpending\t0\nbasalt-check\tpass\t0\n' > "$GH_STATE/checks" ;;
4) printf 'quartz-check\tpass\t0\nbasalt-check\tpass\t0\n' > "$GH_STATE/checks" ;;
esac"#,
    );
    let result = wait(&h, "37");
    assert_eq!(result["checks_state"], "passed", "{result}");
    let log = fs::read_to_string(h.state.join("turns/001/wait.err")).unwrap();
    let named: Vec<&str> = log
        .lines()
        .filter(|line| line.contains("quartz-check"))
        .collect();
    assert_eq!(named.len(), 2, "{log}");
    assert!(named[0].contains("basalt-check"), "{log}");
    assert!(!named[1].contains("basalt-check"), "{log}");
}
