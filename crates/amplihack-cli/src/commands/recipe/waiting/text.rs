//! Issue #3364: the text lines of `recipe waiting`.

use super::field;
use crate::run_guidance::sanitize::sanitize_line;
use serde_json::Value;

/// `2h13m`, `5m`, `3d4h`, or `-` when the age is not known.
pub(super) fn compact_age(seconds: Option<i64>) -> String {
    let Some(s) = seconds else {
        return "-".to_string();
    };
    let (d, h, m) = (s / 86_400, (s % 86_400) / 3_600, (s % 3_600) / 60);
    match (d, h) {
        (0, 0) => format!("{m}m"),
        (0, _) => format!("{h}h{m}m"),
        _ => format!("{d}d{h}h"),
    }
}

/// The event that ends a wait of `class` that no owner answers.
fn class_event(class: &str) -> &'static str {
    match class {
        "service_connection" => "an agent step on this service makes a tool call",
        "usage_limit" => "a login change or the limit's stated reset",
        _ => "",
    }
}

/// One tab-separated line: kind, class, age, owner, question, run id. For a
/// wait that no owner answers (#3599), the owner column shows the service
/// and account, and the question column the event that ends the wait, or
/// guidance or the owner's stop. Every field is sanitised and holds no tab;
/// an empty one is `-`.
pub(super) fn text_line(item: &Value) -> String {
    let cell = |s: &str| {
        let s = sanitize_line(s).replace('\t', " ");
        if s.trim().is_empty() {
            "-".to_string()
        } else {
            s
        }
    };
    let question = if item["kind"] == "open-decisions" {
        let questions = item["questions"].as_array().cloned().unwrap_or_default();
        match questions.first().and_then(Value::as_str) {
            Some(first) => format!("{first} ({} open)", questions.len()),
            None => String::new(),
        }
    } else {
        field(item, "question").to_string()
    };
    let class = field(item, "class");
    let (owner, question) = match class {
        "github-rate-limit" => (
            match field(item, "resource") {
                "" => "GitHub".to_string(),
                resource => format!("GitHub ({resource})"),
            },
            "guidance or the owner's stop".to_string(),
        ),
        _ => match class_event(class) {
            "" => (field(item, "owner").to_string(), question),
            event => {
                let service = match (field(item, "service"), field(item, "account")) {
                    ("", _) => "unknown service".to_string(),
                    (s, "") => s.to_string(),
                    (s, a) => format!("{s} (account {a})"),
                };
                (service, format!("{event}, guidance or the owner's stop"))
            }
        },
    };
    [
        cell(field(item, "kind")),
        cell(class),
        compact_age(item["age_seconds"].as_i64()),
        cell(&owner),
        cell(&question),
        cell(field(item, "run_id")),
    ]
    .join("\t")
}
