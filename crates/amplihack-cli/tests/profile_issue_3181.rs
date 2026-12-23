//! Issue #3181 end to end, through the `amplihack` binary. Every run uses the
//! rotate `Fixture` (temporary HOME and profile root, a fake `claude` whose
//! `/usage` output each test sets). No real login is read.
//!
//! Checked:
//! - The rotator leaves `work` at 91% of its session. A later reading of
//!   `work` at 70% in the same window (same reset time) is stale: the next
//!   cycle does not move back onto `work`, and `profile usage --json` shows
//!   `work` at 91, not 70.
//! - Control: the same 70% reading in a later window is believed, and the
//!   cycle moves onto `work`. So the refusal above comes from the window's
//!   highest reading, not from damping or the hold.

#![cfg(target_os = "linux")]

use crate::support::profile_rotate::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fs;
use std::os::unix::fs::PermissionsExt;

fn stdout(out: &std::process::Output) -> String {
    text(&out.stdout)
}

fn session_used(f: &Fixture, name: &str) -> f64 {
    let out = f.ok(&["profile", "usage", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let row = v
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["profile"] == name)
        .unwrap_or_else(|| panic!("no row for {name}: {v}"))
        .clone();
    let found = ["session", "five_hour"]
        .iter()
        .find_map(|k| row[*k]["used_percentage"].as_f64());
    found.unwrap_or_else(|| panic!("no session figure for {name}: {row}"))
}

/// `work` is left at 91%; `spare` takes over; `extra` is over the limit, so
/// later the only login that could look as if it had room is `work`.
fn leave_work_at_91(f: &Fixture) {
    f.usage_resetting("work", 91, 14, 3);
    f.usage_resetting("spare", 10, 20, 3);
    f.usage_resetting("extra", 96, 50, 3);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("swap work->spare"), "{s}");
    assert_eq!(ino(&f.home_login()), Some(f.spare_ino));
}

#[test]
fn a_stale_lower_reading_does_not_bring_back_a_login_left_near_its_limit() {
    let f = Fixture::new();
    leave_work_at_91(&f);

    // Same window: work now reads 70% (its figure before it was used), and
    // spare has risen to its swap point.
    f.usage_resetting("work", 70, 14, 3);
    f.usage_resetting("spare", 92, 25, 3);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(!s.contains("->work"), "moved back onto work: {s}");
    assert_ne!(
        ino(&f.home_login()),
        Some(f.live_ino),
        "~/.claude holds work again"
    );
    assert_eq!(session_used(&f, "work"), 91.0, "the stale 70% is shown");
}

#[test]
fn the_same_lower_reading_in_a_later_window_is_believed() {
    let f = Fixture::new();
    leave_work_at_91(&f);

    // Later window: work has reset and reads 70%.
    f.usage_resetting("work", 70, 14, 8);
    f.usage_resetting("spare", 92, 25, 3);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("swap spare->work"), "{s}");
    assert_eq!(ino(&f.home_login()), Some(f.live_ino));
    assert_eq!(session_used(&f, "work"), 70.0);
}

/// Writes the rotate ledger in an owner-only rotate folder, whatever the
/// umask: the rotator does not swap with a folder that others can read.
fn rotate_ledger(f: &Fixture, body: &str) {
    let dir = f.rotate_dir();
    fs::create_dir_all(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    private_file(&dir.join("ledger.json"), body);
}

fn seed_week_peak(f: &Fixture, reset: i64) {
    rotate_ledger(
        f,
        &json!({"version": 1, "high_water": {"spare": {
            "aggregate_week": {"used": 97.0, "resets_at": reset}
        }}})
        .to_string(),
    );
}

fn answer_usage(f: &Fixture, reset: i64, week: u32, model: u32) {
    let reset = chrono::DateTime::from_timestamp(reset, 0)
        .unwrap()
        .to_rfc3339();
    answer_rate_limits(
        f,
        json!({
            "five_hour": {"utilization": 15, "resets_at": reset},
            "seven_day": {"utilization": week, "resets_at": reset},
            "model_scoped": [
                {"display_name": "Model A", "utilization": model, "resets_at": reset},
                {"display_name": "Model B", "utilization": 12, "resets_at": reset}
            ]
        }),
    );
}

fn answer_rate_limits(f: &Fixture, rate_limits: Value) {
    fs::write(
        f.canned.join(format!("{}.json", email("spare"))),
        json!({"type": "control_response", "response": {
            "request_id": "amplihack-usage", "subtype": "success", "response": {
                "rate_limits_available": true,
                "rate_limits": rate_limits
            }
        }})
        .to_string(),
    )
    .unwrap();
}

fn seed_model_windows(f: &Fixture, now: i64, reset: i64) -> Value {
    let models = json!([
        {"label": "Expired", "used_percentage": 32.0, "resets_at": now - 1, "observed_at": now - 60},
        {"label": "Model A", "used_percentage": 60.0, "resets_at": reset, "observed_at": now - 30}
    ]);
    private_file(
        &f.root.join(".auto-switch.d/usage.json"),
        &json!({"version": 1, "accounts": {"spare": {
            "seven_day": {"used_percentage": 70.0, "resets_at": reset},
            "observed_at": now - 30,
            "source": "statusline",
            "week_models": models
        }}})
        .to_string(),
    );
    models
}

fn stored_usage(f: &Fixture) -> Value {
    let bytes = fs::read(f.root.join(".auto-switch.d/usage.json")).unwrap();
    let file: Value = serde_json::from_slice(&bytes).unwrap();
    file["accounts"]["spare"].clone()
}

/// `week` is the all-models week of the same reading (issue #4035).
fn observed_model(label: &str, used: f64, week: f64, reset: i64, at: &Value) -> Value {
    let login: [u8; 32] = Sha256::digest(b"\x01uuid-spare").into();
    let model = json!({
        "label": label, "used_percentage": used, "resets_at": reset,
        "observed_at": at, "login": login,
    });
    beside_week(&model, week, reset)
}

/// `model` as stored beside a reading whose all-models week is `week`.
fn beside_week(model: &Value, week: f64, reset: i64) -> Value {
    let mut model = model.clone();
    model["all_models"] = json!({"used_percentage": week, "resets_at": reset});
    model
}

#[test]
fn json_and_summary_mark_the_original_reading_before_display_flooring() {
    let f = Fixture::new();
    let reset = chrono::Utc::now().timestamp() + 3 * 3600;
    seed_week_peak(&f, reset);
    for (week, model, stale) in [
        (76, 20, true),
        (97, 20, false),
        (98, 20, false),
        (76, 98, false),
    ] {
        answer_usage(&f, reset, week, model);
        for mode in ["--json", "--summary-json"] {
            let out = f.ok(&["profile", "usage", mode, "spare"]);
            let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
            let rows = if mode == "--json" {
                &doc
            } else {
                &doc["profiles"]
            };
            assert_eq!(rows[0]["profile"], "spare");
            assert_eq!(
                rows[0]["week_all"]["used_percentage"],
                f64::from(week.max(97))
            );
            assert_eq!(rows[0]["stale"], stale);
        }
    }
}

#[test]
fn usage_preserves_existing_model_evidence_and_records_new_models_from_a_stale_read() {
    let f = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let reset = now + 3 * 3600;
    seed_week_peak(&f, reset);
    let seeded = seed_model_windows(&f, now, reset);

    answer_usage(&f, reset, 76, 20);
    f.ok(&["profile", "usage", "--json", "spare"]);
    let stale = stored_usage(&f);
    assert_eq!(stale["five_hour"]["used_percentage"], 15.0);
    assert_eq!(stale["seven_day"]["used_percentage"], 76.0);
    assert_eq!(stale["week_models"][0], seeded[0]);
    assert_eq!(
        stale["week_models"][1],
        beside_week(&seeded[1], 76.0, reset)
    );
    assert_eq!(
        stale["week_models"][2],
        observed_model("Model B", 12.0, 76.0, reset, &stale["observed_at"])
    );

    answer_usage(&f, reset, 98, 20);
    f.ok(&["profile", "usage", "--json", "spare"]);
    let current = stored_usage(&f);
    assert_eq!(current["seven_day"]["used_percentage"], 98.0);
    assert_eq!(
        current["week_models"],
        json!([
            observed_model("Model A", 20.0, 98.0, reset, &current["observed_at"]),
            observed_model("Model B", 12.0, 98.0, reset, &current["observed_at"]),
        ])
    );
    assert!(current["week_models"][0]["observed_at"].as_i64().unwrap() >= now);
}

#[test]
fn usage_records_a_model_increase_when_the_session_is_below_its_peak() {
    let f = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let reset = now + 3 * 3600;
    let seeded = seed_model_windows(&f, now, reset);
    rotate_ledger(
        &f,
        &json!({"version": 1, "high_water": {"spare": {
            "session": {"used": 20.0, "resets_at": reset}
        }}})
        .to_string(),
    );
    answer_usage(&f, reset, 80, 98);

    let out = f.ok(&["profile", "usage", "--json", "spare"]);
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["stale"], true);
    assert_eq!(rows[0]["session"]["used_percentage"], 20.0);
    let stored = stored_usage(&f);
    assert_eq!(stored["five_hour"]["used_percentage"], 15.0);
    assert_eq!(stored["week_models"][0], seeded[0]);
    assert_eq!(
        stored["week_models"][1],
        observed_model("Model A", 98.0, 80.0, reset, &stored["observed_at"])
    );
    assert!(stored["week_models"][1]["observed_at"].as_i64().unwrap() >= now);
}

#[test]
fn usage_preserves_models_when_the_rotate_ledger_is_unreadable() {
    let f = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let reset = now + 3 * 3600;
    let seeded = seed_model_windows(&f, now, reset);
    rotate_ledger(&f, "{");
    answer_usage(&f, reset, 76, 20);

    f.ok(&["profile", "usage", "--json", "spare"]);
    let stored = stored_usage(&f);
    assert_eq!(stored["five_hour"]["used_percentage"], 15.0);
    assert_eq!(stored["seven_day"]["used_percentage"], 76.0);
    assert_eq!(stored["week_models"], seeded);

    fs::remove_file(f.rotate_dir().join("ledger.json")).unwrap();
    f.ok(&["profile", "usage", "--json", "spare"]);
    let stored = stored_usage(&f);
    assert_eq!(stored["week_models"][0]["label"], "Model A");
    assert_eq!(stored["week_models"][0]["used_percentage"], 20.0);
}

#[test]
fn a_stale_probe_with_no_usable_windows_preserves_the_stored_observation() {
    let f = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let reset = now + 3 * 3600;
    seed_week_peak(&f, reset);
    seed_model_windows(&f, now, reset);
    let before = stored_usage(&f);
    let model_reset = chrono::DateTime::from_timestamp(reset, 0)
        .unwrap()
        .to_rfc3339();
    answer_rate_limits(
        &f,
        json!({
            "seven_day": {"utilization": 76},
            "model_scoped": [
                {"display_name": "Model A", "utilization": 20, "resets_at": model_reset}
            ]
        }),
    );

    let out = f.ok(&["profile", "usage", "--json", "spare"]);
    let rows: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["stale"], true);
    assert_eq!(rows[0]["session"], Value::Null);
    assert_eq!(rows[0]["week_all"]["resets_at"], Value::Null);
    assert_eq!(rows[0]["week_models"][0]["resets_at"], reset);
    assert_eq!(stored_usage(&f), before);
}

#[test]
fn rotator_429_fallback_records_aggregates_and_preserves_models() {
    let f = Fixture::new();
    let now = chrono::Utc::now().timestamp();
    let reset = now + 3 * 3600;
    seed_week_peak(&f, reset);
    let seeded = seed_model_windows(&f, now, reset);
    answer_usage(&f, reset, 76, 20);
    f.usage_retry_after("spare", Some(""));
    f.usage_direct("work", 10, 30);
    f.usage_direct("extra", 90, 95);

    f.ok(&["profile", "rotate"]);
    assert!(f.direct_usage_requests("spare") > 0);
    let stored = stored_usage(&f);
    assert_eq!(stored["source"], "statusline");
    assert_eq!(stored["five_hour"]["used_percentage"], 15.0);
    assert_eq!(stored["seven_day"]["used_percentage"], 76.0);
    assert_eq!(stored["week_models"][0], seeded[0]);
    assert_eq!(
        stored["week_models"][1],
        beside_week(&seeded[1], 76.0, reset)
    );
    assert_eq!(
        stored["week_models"][2],
        observed_model("Model B", 12.0, 76.0, reset, &stored["observed_at"])
    );
}
