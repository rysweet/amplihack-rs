//! Parser for `claude -p /usage` output (issue #1578). Pure and
//! platform-neutral: every time is computed from the caller's `now` and the
//! IANA zone Claude printed, never the host's zone. Total: no input panics,
//! and a value that cannot be read is left out rather than guessed.

use chrono::{Datelike, LocalResult, NaiveDate, NaiveDateTime, NaiveTime, TimeZone};
use chrono_tz::Tz;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

/// Phrases meaning the profile is not signed in. Matched without regard to
/// case in stdout and stderr, and only when no usage line was read. Keep in
/// step with the phrase table in docs/reference/profile-command.md.
pub const NOT_LOGGED_IN: &[&str] = &[
    "not logged in",
    "run /login",
    "invalid api key",
    "login required",
    "authentication_error",
    "oauth token has expired",
];

/// Phrases meaning the organisation's spend limit was reached. Matched like
/// [`NOT_LOGGED_IN`], whatever else was read.
pub const SPEND_LIMIT: &[&str] = &[
    "spend limit",
    "spending limit",
    "usage limit for your organization",
    "organization has reached",
];

/// Issue #1700: the API-key errors handed on as a limit event, matched
/// without regard to case. Keep in step with the key-error table in
/// docs/reference/profile-command.md.
const KEY_EXHAUSTED_TEXT: &[&str] = &["credit balance is too low", "insufficient funds"];
const KEY_REVOKED_TEXT: &[&str] = &["invalid x-api-key", "authentication_error"];

static RETRY_AFTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"retry-after["']?\s*[:=]?\s*["']?(\d+)"#).expect("valid regex"));

/// The API-key limit reason in a failed session's output, and the
/// `retry-after` seconds a rate limit gives: `key_exhausted`,
/// `key_revoked` or `key_rate_limited` (`rate_limit_error`, or `429`
/// together with `rate limit`). `None` for anything else, a spend limit
/// included. A `retry-after` that does not fit is no value.
pub fn classify_key_error(text: &str) -> Option<(&'static str, Option<i64>)> {
    let lower = text.to_lowercase();
    let says = |phrases: &[&str]| phrases.iter().any(|p| lower.contains(p));
    if says(KEY_EXHAUSTED_TEXT) {
        return Some(("key_exhausted", None));
    }
    if says(KEY_REVOKED_TEXT) {
        return Some(("key_revoked", None));
    }
    if lower.contains("rate_limit_error") || (lower.contains("429") && lower.contains("rate limit"))
    {
        let retry = RETRY_AFTER
            .captures(&lower)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<i64>().ok());
        return Some(("key_rate_limited", retry));
    }
    None
}

/// A percentage above this is not a reading.
pub(super) const MAX_PCT: f64 = 1_000_000.0;
const DAY: i64 = 86_400;
/// How far in the past a time-only reset may be and still mean today.
/// Claude prints whole minutes, so a reset due in the current minute can
/// read as up to a minute ago; session windows last five hours, so a time
/// this recent never means tomorrow.
const TIME_ONLY_SLACK: i64 = 600;
const ALL_MODELS: &str = "all models";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UsageState {
    Ok,
    SessionExhausted,
    WeeklyExhausted,
    SpendLimit,
    NotLoggedIn,
    Timeout,
    Unparsed,
    Error,
}

impl UsageState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::SessionExhausted => "session_exhausted",
            Self::WeeklyExhausted => "weekly_exhausted",
            Self::SpendLimit => "spend_limit",
            Self::NotLoggedIn => "not_logged_in",
            Self::Timeout => "timeout",
            Self::Unparsed => "unparsed",
            Self::Error => "error",
        }
    }
}

/// One `Current …: N% used[ · resets …]` line. A week line may have no
/// reset clause. A session line at 0% with none, next to an all-models week
/// line, means the reading has no session limit (issue #1818); the parser
/// then keeps no session window at all, see [`settle_session`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct UsageWindow {
    /// `session`, `all models`, or the model name as printed.
    pub label: String,
    /// As read, not clamped.
    pub used_percentage: f64,
    /// The reset text exactly as printed (trimmed), or `None` when the line
    /// has no reset clause.
    pub resets_text: Option<String>,
    /// `resets_text` as Unix epoch seconds, when it could be resolved.
    pub resets_at: Option<i64>,
    /// When this window was observed, if it came from a stored reading.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub observed_at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct UsageReport {
    pub state: UsageState,
    pub session: Option<UsageWindow>,
    pub week_all: Option<UsageWindow>,
    pub week_models: Vec<UsageWindow>,
    /// `false` only when a plan reading showed no session window next to
    /// its all-models week (issue #1818); `true` otherwise, including rows
    /// that could not be read. When `false`, `session` is `None`, `week_all`
    /// is `Some` and the state is `Ok` or `WeeklyExhausted`. Issue #3847: a
    /// credit login's reading ([`parse_credit_usage`]) has no session or
    /// week window at all and keeps `true`, since nothing showed that no
    /// session limit applies; its `session` and `week_all` are both `None`.
    pub session_limit: bool,
    /// Issue #1797: when the reading was taken, epoch seconds, if that was
    /// before the read. Set only for a passive reading (issue #1844) or a
    /// kept endpoint reading served from the cache (issue #3726), either of
    /// which may be up to `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS` old;
    /// `None` for a reading taken by the read itself.
    pub observed_at: Option<i64>,
}

impl UsageReport {
    /// A report with no windows, for states decided outside the parser.
    pub fn empty(state: UsageState) -> Self {
        Self {
            state,
            session: None,
            week_all: None,
            week_models: Vec::new(),
            session_limit: true,
            observed_at: None,
        }
    }
}

/// Issue #1818: the one rule for whether a session limit applies, shared by
/// both readers. A plan with no session limit is known only on positive
/// evidence: the all-models week was read (`week_read`), no session reset
/// was shown (`reset_seen`), and the session window, if one was read, is at
/// 0%. Then the window is dropped and the result is `false`, which leaves
/// the state `Ok` or `WeeklyExhausted`. Otherwise the window is kept and the
/// result is `true`.
///
/// A session percentage above 0 keeps the limit even with no reset: a plan
/// with no session limit has nothing to count there, so a non-zero value
/// shows that a session window exists and may be exhausted.
pub(crate) fn settle_session(
    session: &mut Option<UsageWindow>,
    reset_seen: bool,
    week_read: bool,
) -> bool {
    let used = session.as_ref().is_some_and(|w| w.used_percentage != 0.0);
    if week_read && !reset_seen && !used {
        *session = None;
        return false;
    }
    true
}

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\s*Current (session|week \(([^)]+)\)):\s*([0-9]+(?:\.[0-9]+)?)%\s*used(?:\s*[·•\-]?\s*resets\s+(.+?))?\s*$",
    )
    .expect("usage line regex")
});

/// Issue #3847: the heading of a credit login's spend section in `/usage`:
/// `Extra usage` (Claude Code's panel) or `Usage credits`, at the start of a
/// line after any bullet, box or escape characters.
static CREDIT_HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[^a-z0-9$]*(?:extra usage|usage credits)\b").expect("credit heading regex")
});

/// Issue #3847: a spend figure, `$S / $L spent` or `$S of $L`, as an
/// amount against a limit (captures 1 and 2).
static CREDIT_AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\$\s*([0-9][0-9,]*(?:\.[0-9]+)?)\s*(?:/|of)\s*\$\s*([0-9][0-9,]*(?:\.[0-9]+)?)",
    )
    .expect("credit amount regex")
});

/// Issue #3847: a spend figure, `N% used` (capture 1).
static CREDIT_PCT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([0-9]+(?:\.[0-9]+)?)%\s*used").expect("credit percentage regex")
});

/// How many lines after a credit heading may hold its spend figure.
const CREDIT_FIGURE_LINES: usize = 3;

/// `[Mon D[, YYYY], ]H[:MM]am|pm (Zone)`.
static RESET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\s*(?:([a-z]{3})\s+([0-9]{1,2})\s*,\s*(?:([0-9]{4})\s*,\s*)?)?([0-9]{1,2})(?::([0-9]{2}))?\s*(am|pm)\s*\(([^()\s]+)\)\s*$",
    )
    .expect("reset regex")
});

/// Reads `/usage` output. Usage lines come from stdout only; the phrases are
/// looked for in both streams. The exit status is deliberately not an input:
/// output that parses counts even after a non-zero exit. A credit login's
/// spend section is not read here: see [`parse_credit_usage`].
pub fn parse_usage(stdout: &str, stderr: &str, now: i64) -> UsageReport {
    let mut report = UsageReport::empty(UsageState::Unparsed);
    // Issue #1818: whether any session line showed a reset. Any line that
    // mentions `Current session` but cannot be read counts as one (S2),
    // including one with a prefix such as a bullet or an escape code, so a
    // session line Claude prints in a new form keeps the session limit.
    let mut reset_seen = false;
    for line in stdout.lines() {
        let Some((week, w)) = parse_line(line, now) else {
            if line.contains("Current session") {
                reset_seen = true;
            }
            continue;
        };
        if !week && w.resets_text.is_some() {
            reset_seen = true;
        }
        // The first session and all-models lines count; repeats are ignored.
        let slot = match (week, w.label.as_str()) {
            (false, _) => &mut report.session,
            (true, ALL_MODELS) => &mut report.week_all,
            (true, _) => {
                report.week_models.push(w);
                continue;
            }
        };
        if slot.is_none() {
            *slot = Some(w);
        }
    }
    let text = format!("{stdout}\n{stderr}").to_lowercase();
    let says = |phrases: &[&str]| phrases.iter().any(|p| text.contains(p));
    let exhausted =
        |w: &Option<UsageWindow>| w.as_ref().is_some_and(|w| w.used_percentage >= 100.0);
    let any_line =
        report.session.is_some() || report.week_all.is_some() || !report.week_models.is_empty();
    let spend = says(SPEND_LIMIT);
    if !spend {
        let week_read = report.week_all.is_some();
        report.session_limit = settle_session(&mut report.session, reset_seen, week_read);
    }
    report.state = if spend {
        UsageState::SpendLimit
    } else if exhausted(&report.session) {
        UsageState::SessionExhausted
    } else if exhausted(&report.week_all) {
        UsageState::WeeklyExhausted
    } else if report.session.is_some() || report.week_all.is_some() {
        UsageState::Ok
    } else if !any_line && says(NOT_LOGGED_IN) {
        UsageState::NotLoggedIn
    } else {
        UsageState::Unparsed
    };
    report
}

/// Issue #3847: reads the `/usage` output of a login marked as overflow (a
/// credit login), which may show no session or week line, only its spend
/// against a limit. Output [`parse_usage`] reads as `Unparsed` with no usage
/// line at all, but with a spend section ([`credit_form`]), is `Ok`, or
/// `SpendLimit` when its figure shows the limit reached, with no window and
/// `session_limit` left `true`. Everything else is [`parse_usage`]'s answer.
///
/// Only a login marked as overflow is read this way. A plan login's output
/// that lost its usage lines stays `Unparsed` even with an `Extra usage`
/// panel, so a cut-short plan reading is never taken for room.
///
/// The spend-section form is unverified: no `/usage` text of a credit login
/// has been captured. Issue #3865 holds that check: capture a real credit
/// login's `/usage` text and confirm or correct this reader. The headings
/// and figures follow the wording of Claude Code's extra-usage panel. Text
/// in any other form stays `Unparsed`, as before this reader existed.
pub fn parse_credit_usage(stdout: &str, stderr: &str, now: i64) -> UsageReport {
    let mut report = parse_usage(stdout, stderr, now);
    let any_line =
        report.session.is_some() || report.week_all.is_some() || !report.week_models.is_empty();
    if report.state != UsageState::Unparsed || any_line {
        return report;
    }
    if let Some(used_up) = credit_form(stdout) {
        report.state = if used_up {
            UsageState::SpendLimit
        } else {
            UsageState::Ok
        };
    }
    report
}

/// Issue #3847: a credit login's spend section in `stdout`, as Claude Code
/// prints it for a login billed to usage credits: a [`CREDIT_HEADING`] line
/// with a spend figure on it or on one of the next [`CREDIT_FIGURE_LINES`]
/// lines, as an amount against a limit ([`CREDIT_AMOUNT`]) or a percentage
/// used ([`CREDIT_PCT`]). `Some(true)` when the figure shows the limit
/// reached, `Some(false)` when it shows room, `None` with no such section:
/// a heading without a figure, such as `Extra usage not enabled`, is not a
/// reading. A figure that does not fit is no figure.
fn credit_form(stdout: &str) -> Option<bool> {
    let lines: Vec<&str> = stdout.lines().collect();
    let start = lines.iter().position(|l| CREDIT_HEADING.is_match(l))?;
    lines
        .iter()
        .skip(start)
        .take(CREDIT_FIGURE_LINES + 1)
        .find_map(|l| credit_figure(l))
}

/// The spend figure on one line: whether it shows the limit reached.
fn credit_figure(line: &str) -> Option<bool> {
    let number = |m: Option<regex::Match<'_>>| -> Option<f64> {
        let v: f64 = m?.as_str().replace(',', "").parse().ok()?;
        v.is_finite().then_some(v)
    };
    if let Some(c) = CREDIT_AMOUNT.captures(line) {
        let (spent, limit) = (number(c.get(1))?, number(c.get(2))?);
        return (limit > 0.0).then_some(spent >= limit);
    }
    let pct = number(CREDIT_PCT.captures(line)?.get(1))?;
    (pct <= MAX_PCT).then_some(pct >= 100.0)
}

/// One usage line, and whether it is a week line.
fn parse_line(line: &str, now: i64) -> Option<(bool, UsageWindow)> {
    let caps = LINE.captures(line)?;
    let week = caps.get(2);
    let label = week.map_or("session", |m| m.as_str()).to_string();
    let pct: f64 = caps[3].parse().ok()?;
    if !pct.is_finite() || pct > MAX_PCT {
        return None;
    }
    let resets_text = caps.get(4).map(|m| m.as_str().to_string());
    let resets_at = resets_text.as_deref().and_then(|t| resolve_reset(t, now));
    let window = UsageWindow {
        observed_at: None,
        label,
        used_percentage: pct,
        resets_text,
        resets_at,
    };
    Some((week.is_some(), window))
}

/// Turns Claude's reset text into Unix epoch seconds, or `None` for an
/// unknown zone, a time that does not exist there (a daylight-saving gap), an
/// invalid date or any other form. A repeated time resolves to the earlier.
///
/// Without a year, the year chosen puts the time in `[now − 1 day, now + 366
/// days)`, trying this year, then next, then last. A time alone is the first
/// such time in that zone (yesterday, today or tomorrow) no more than
/// [`TIME_ONLY_SLACK`] ago.
pub fn resolve_reset(text: &str, now: i64) -> Option<i64> {
    let caps = RESET.captures(text)?;
    let tz: Tz = caps[7].parse().ok()?;
    let hour12: u32 = caps[4].parse().ok()?;
    let minute: u32 = caps.get(5).map_or(Some(0), |m| m.as_str().parse().ok())?;
    if !(1..=12).contains(&hour12) {
        return None;
    }
    let hour = hour12 % 12
        + if caps[6].eq_ignore_ascii_case("pm") {
            12
        } else {
            0
        };
    let time = NaiveTime::from_hms_opt(hour, minute, 0)?;
    let today = chrono::DateTime::from_timestamp(now, 0)?
        .with_timezone(&tz)
        .date_naive();

    let Some(month) = caps.get(1) else {
        // Yesterday too, for a reset just before midnight read just after.
        let earliest = now.saturating_sub(TIME_ONLY_SLACK);
        return [today.pred_opt(), Some(today), today.succ_opt()]
            .into_iter()
            .flatten()
            .filter_map(|d| instant(tz, d.and_time(time)))
            .find(|at| *at >= earliest);
    };
    let month = month_number(month.as_str())?;
    let day: u32 = caps[2].parse().ok()?;
    if let Some(year) = caps.get(3) {
        let year: i32 = year.as_str().parse().ok()?;
        return instant(
            tz,
            NaiveDate::from_ymd_opt(year, month, day)?.and_time(time),
        );
    }
    let (earliest, latest) = (now.saturating_sub(DAY), now.saturating_add(366 * DAY));
    let year = today.year();
    [year, year.checked_add(1)?, year.checked_sub(1)?]
        .into_iter()
        .filter_map(|y| instant(tz, NaiveDate::from_ymd_opt(y, month, day)?.and_time(time)))
        .find(|at| (earliest..latest).contains(at))
}

fn instant(tz: Tz, local: NaiveDateTime) -> Option<i64> {
    match tz.from_local_datetime(&local) {
        LocalResult::Single(t) => Some(t.timestamp()),
        LocalResult::Ambiguous(early, _) => Some(early.timestamp()),
        LocalResult::None => None,
    }
}

fn month_number(name: &str) -> Option<u32> {
    const MONTHS: [&str; 12] = [
        "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
    ];
    let name = name.to_ascii_lowercase();
    MONTHS.iter().position(|m| *m == name).map(|i| i as u32 + 1)
}
