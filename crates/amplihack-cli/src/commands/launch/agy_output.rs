//! Issue #3827: the stop report of a headless agy launch.
//!
//! agy 1.6.1 prints its reply to stdout under `-p`, and when a turn ends on
//! a model or agent error it prints one `AGY_ERROR: {...}` line on stderr
//! and exits with code 3. A headless `amplihack agy` launch leaves stdout to
//! the caller and reads stderr: every line is passed on as it arrives and the
//! tail is kept. Once agy exits, the last `AGY_ERROR` report in that tail is
//! read, and for a quota stop the line
//! `limit_patterns::agy_limit_line` builds is printed after it, which the
//! limit readers recognise. Any other report, or none, prints nothing more.
//!
//! The pipe is read for at most [`PIPE_GRACE`] after agy exits, so a process
//! agy started that holds stderr open cannot hang the step.

use serde_json::Value;

use super::gemini_pipes::{PIPE_GRACE, Reader};
use crate::commands::recipe::run::limit_patterns::agy_limit_line;

/// What agy writes before its JSON stop report on stderr.
const REPORT_PREFIX: &str = "AGY_ERROR: ";

/// The limit line for the last `AGY_ERROR` report in a stderr tail, or
/// `None` when there is none, it is not JSON, or it is not a quota stop. A
/// relative reset is counted from `now`, in Unix seconds.
pub(crate) fn limit_line_from_stderr(tail: &[u8], now: i64) -> Option<String> {
    let text = String::from_utf8_lossy(tail);
    let report = text.lines().rev().find_map(|line| {
        let body = line.trim_start().strip_prefix(REPORT_PREFIX)?;
        serde_json::from_str::<Value>(body.trim())
            .ok()
            .filter(Value::is_object)
    })?;
    agy_limit_line(&report, now)
}

/// After agy has exited: wait for stderr to close (bounded by
/// [`PIPE_GRACE`]) and print the limit line for a quota stop.
pub(crate) fn finish(reader: Reader) {
    // agy has just exited, so this is when its stop's reset counts from.
    let stopped = chrono::Utc::now().timestamp();
    let collected = reader.gather(PIPE_GRACE);
    if !collected.still_open.is_empty() {
        eprintln!(
            "amplihack: agy: {} still open {}s after agy exited, held by a process it \
             started; going on with what was read",
            collected.still_open.join(" and "),
            PIPE_GRACE.as_secs()
        );
    }
    if let Some(line) = limit_line_from_stderr(&collected.stderr_tail, stopped) {
        eprintln!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::limit_line_from_stderr;

    const NOW: i64 = 1_797_854_400;

    #[test]
    fn the_last_report_in_the_tail_is_read() {
        let tail = b"AGY_ERROR: {\"status\":\"UNAVAILABLE\"}\n\
            progress\n\
            AGY_ERROR: {\"status\":\"RESOURCE_EXHAUSTED\",\"short_error\":\"Usage limit reached\"}\n";
        let line = limit_line_from_stderr(tail, NOW).expect("a limit line");
        assert!(line.starts_with("agy usage limit (session)"), "{line}");
    }

    #[test]
    fn a_later_non_quota_report_wins_over_an_earlier_quota_one() {
        let tail = b"AGY_ERROR: {\"status\":\"RESOURCE_EXHAUSTED\",\"short_error\":\"Usage limit reached\"}\n\
            AGY_ERROR: {\"status\":\"UNAVAILABLE\",\"code\":503}\n";
        assert_eq!(limit_line_from_stderr(tail, NOW), None);
    }

    #[test]
    fn no_report_or_a_broken_one_gives_nothing() {
        assert_eq!(limit_line_from_stderr(b"", NOW), None);
        assert_eq!(limit_line_from_stderr(b"usage limit reached\n", NOW), None);
        assert_eq!(limit_line_from_stderr(b"AGY_ERROR: {not json\n", NOW), None);
        assert_eq!(limit_line_from_stderr(b"AGY_ERROR: \"text\"\n", NOW), None);
    }

    #[test]
    fn the_short_error_form_is_read() {
        let tail = b"AGY_ERROR: {\"short_error\":\"Out of credits\"}\n";
        let line = limit_line_from_stderr(tail, NOW).expect("a limit line");
        assert!(line.starts_with("agy usage limit (credits)"), "{line}");
    }
}
