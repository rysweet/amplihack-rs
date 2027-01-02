//! The one place that holds usage-limit patterns (issue #1618).
//!
//! Each agent harness has one table: the markers the recipe runner's
//! classifier matches (lowercased), and whichever message shapes that
//! harness prints. Claude Code states a reset, in an epoch form and a text
//! form; Codex states none and prints one whole line of its own, and Gemini
//! (issue #3819) a whole line `amplihack gemini` prints for it, as agy
//! (issue #3827) a whole line `amplihack agy` prints. Every shape field is
//! optional, so a row carries only the shapes its harness has and a reader
//! skips a row that has none (issue #2911). Copilot gets its own row later.
//!
//! The classifier (`failure_class`) and the auto-switch rerun supervisor
//! decide *whether* an attempt hit a limit from the markers. The usage-limit
//! wait is stricter: it needs the harness's own message shape
//! ([`limit_message`]), so model output that merely talks about a usage limit
//! never starts a wait. `epoch_marker` is the auto-switch ledger's reading.

use super::limit_reset;

/// An agent CLI whose usage-limit messages are recognised.
///
/// The order of [`Harness::ALL`] is the order every reader here tries the
/// rows in, and Claude comes first: output carrying both harnesses' messages
/// is reported by Claude's, which is the one that states a reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Harness {
    Claude,
    /// OpenAI Codex. It states no reset and has no epoch form; its shapes
    /// are the whole-line messages in [`CODEX`] (issues #2911 and #2952).
    Codex,
    /// Gemini CLI (issue #3819). Its stop reaches stderr as JSON, which
    /// `amplihack gemini` turns into one whole line of its own
    /// ([`gemini_limit_line`]); the shapes are those lines, in [`GEMINI`].
    Gemini,
    /// Google's Antigravity CLI (issue #3827). A headless turn that ends on
    /// a model error prints `AGY_ERROR: {...}` on stderr, which `amplihack
    /// agy` turns into one whole line of its own ([`agy_limit_line`]); the
    /// shapes are those lines, in [`AGY`].
    Agy,
}

impl Harness {
    pub(crate) const ALL: &'static [Harness] = &[
        Harness::Claude,
        Harness::Codex,
        Harness::Gemini,
        Harness::Agy,
    ];

    /// The name written in log lines.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Harness::Claude => "claude",
            Harness::Codex => "codex",
            Harness::Gemini => "gemini",
            Harness::Agy => "agy",
        }
    }

    fn patterns(self) -> &'static Patterns {
        match self {
            Harness::Claude => &CLAUDE,
            Harness::Codex => &CODEX,
            Harness::Gemini => &GEMINI,
            Harness::Agy => &AGY,
        }
    }
}

struct Patterns {
    /// Lowercase substrings that mean an account usage or session limit.
    markers: &'static [&'static str],
    /// A line starting with this, then `|` and Unix seconds, states the
    /// reset. `None` for a harness with no epoch form.
    ///
    /// It is an [`Option`] and not an empty string because
    /// [`last_line_starting`] accepts an empty prefix on every line: an
    /// empty marker would make [`epoch_marker`] answer `Some(None)` for any
    /// output at all, and the auto-switch ledger would then record a reading
    /// no harness made (issue #2911).
    epoch_marker: Option<&'static str>,
    /// The text form of the reset follows the first occurrence of this.
    /// `None` for a harness whose message states no reset.
    anchor: Option<&'static str>,
    /// Whether the line is one [`gemini_limit_line`] or [`agy_limit_line`]
    /// built, whose reset is the instant [`stated_instant`] reads (issues
    /// #3819 and #3827).
    instant: bool,
    /// A line starting with this (either apostrophe) that also contains
    /// `limit` and the middle dot is the harness's own limit message. `None`
    /// for a harness that prints no such line.
    message_prefix: Option<&'static str>,
    /// The harness's own whole-line limit messages, each naming its kind.
    /// Empty for a harness whose message has a prefix shape instead. See
    /// [`WholeLine`].
    whole_lines: &'static [WholeLine],
    /// Lowercase prefixes of the harness's own rate-limit (429) envelope,
    /// matched at the start of a line only. See [`rate_limit`].
    rate_limit: &'static [&'static str],
}

/// The organisation spend-limit phrase. `profile usage` also reads it, from
/// Claude's `/usage` screen, so it is named once here.
pub(crate) const SPEND_LIMIT: &str = "spend limit";

/// The seven-day window's phrase, named once for the same reason.
const WEEKLY_LIMIT: &str = "weekly limit";

/// Codex's own words when a workspace has no credits left (issue #2911). It
/// states no reset, so a step that meets it waits for capacity rather than
/// for a time.
const CODEX_CREDITS: &str = "your workspace is out of credits";

/// Codex's own words when an account's usage limit is reached (issue #2952).
/// It states no reset either.
const CODEX_USAGE: &str = "usage limit reached. you've reached your usage limit";

/// The words codex-cli prints for the same stop in the versions looked at,
/// 0.140.0 and 0.166.0 (issue #2005). A reset may follow them, in a form
/// that is not read: the account's live reading states it.
const CODEX_USAGE_HIT: &str = "you've hit your usage limit";

/// The words a failed Codex `exec` step ends with when the service refuses
/// it for its rate or quota (issue #2952). The recipe runner prints them
/// after its own `Codex exec failed with status ...` wrapper.
const CODEX_SERVICE_RATE: &str = "service rate limit; retry later or check account quota";

/// The classifier's marker for [`CODEX_SERVICE_RATE`]: its tail, without the
/// words "rate limit". A bare "rate limit" belongs to the short-lived 429
/// envelopes, and no usage-limit marker may contain it (see
/// [`CLAUDE_RATE_LIMIT`]).
const CODEX_QUOTA: &str = "retry later or check account quota";

/// The runner's wrappers in front of [`CODEX_SERVICE_RATE`]: the line opens
/// with one of these and ends with `": "` and that phrase.
const CODEX_EXEC_FAILED: &[&str] = &[
    "agent step failed: codex exec failed with status ",
    "codex exec failed with status ",
];

/// The log-level prefixes a harness may print in front of its own whole-line
/// message, as Codex prints `ERROR: ` (issue #2952). Matched in this case
/// only, with exactly one space after the colon, and at most one is removed.
/// A lowercase `error: ` is not one: it is how other tools, and models, open
/// a sentence about an error.
const LOG_LEVELS: &[&str] = &["ERROR: ", "WARN: ", "WARNING: "];

/// One whole-line limit message (issues #2911 and #2952).
///
/// After at most one [`LOG_LEVELS`] prefix, the trimmed line, lowercased,
/// must open with one of `opens`. With no `ends`, what follows must be a
/// delimiter or nothing, so the harness's own sentence may continue ("...
/// out of credits. Add credits to continue."). With `ends`, the line must
/// end with it, which is how a wrapper line carries the harness's words.
struct WholeLine {
    opens: &'static [&'static str],
    ends: Option<&'static str>,
    kind: LimitKind,
}

/// The anchor the text form of a reset follows, in any case.
const RESETS: &str = "resets ";

/// Which window or budget a limit message names (issue #2911).
///
/// A closed set read from the message's own words and never a copy of them.
/// It is what `rotate::step_block` records for the login a step ran under,
/// and what the wait names when it says why it is waiting, so no harness
/// text reaches a log line or the rotate ledger through it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitKind {
    /// The rolling session window ("session limit", "5-hour limit"), and the
    /// fallback for wording this table does not recognise: it is the
    /// shortest window, so a malformed or forged message buys the least.
    Session,
    /// The seven-day window.
    Weekly,
    /// An organisation or individual spend limit. No usage window's reset
    /// lifts it, so it takes precedence over any window the same line names.
    Spend,
    /// Codex workspace credits, which state no reset at all.
    Credits,
}

impl LimitKind {
    /// The one word a log line's `limit=` or `kind=` field names this kind
    /// with.
    pub(crate) fn token(self) -> &'static str {
        match self {
            LimitKind::Session => "session",
            LimitKind::Weekly => "weekly",
            LimitKind::Spend => "spend",
            LimitKind::Credits => "credits",
        }
    }

    /// The words a log line names this kind with: fixed text, one per
    /// variant. `Spend`'s wording is what 1.2.193 wrote, so the spend ALERT
    /// line is unchanged byte for byte.
    pub(crate) fn noun(self) -> &'static str {
        match self {
            LimitKind::Session => "session limit",
            LimitKind::Weekly => "weekly limit",
            LimitKind::Spend => "spend limit",
            LimitKind::Credits => "credit limit",
        }
    }

    /// The kind a prefix-shaped `line` states. A spend limit wins over any
    /// window the same line names, because no window reset lifts one.
    fn of(line: &str) -> Self {
        let lower = line.to_ascii_lowercase();
        if lower.contains(SPEND_LIMIT) {
            LimitKind::Spend
        } else if lower.contains(WEEKLY_LIMIT) {
            LimitKind::Weekly
        } else {
            LimitKind::Session
        }
    }
}

/// Claude Code's patterns.
///
/// These are deliberately not transient markers: a 429 or an overload clears
/// in seconds, a usage limit when its stated reset arrives, typically hours
/// away. A bare "rate limit" is absent because it belongs to those
/// short-lived envelopes. "weekly limit" and "spend limit" are listed
/// because "monthly limit" does not match "monthly spend limit" (#1546).
/// "daily limit" is absent: provider and GitHub API daily quotas use it and
/// clear on their own. "hourly limit" is absent for the same reason.
/// "5-hour limit" is the session window's newer name (#2230).
///
/// The per-model caps are matched only in the stopping form "hit your <model>
/// limit", never as a bare "opus limit". Claude Code 2.1.322 names its limit
/// windows in one table (`five_hour` "5-hour limit", `seven_day` "weekly
/// limit", `seven_day_opus` "Opus limit", `seven_day_sonnet` "Sonnet limit",
/// `seven_day_overage_included` "Fable limit") and prints a stop as
/// "You've hit your <name> · resets <time>". The same names also appear in
/// notices that do not stop work, such as "Fable limit reached · continuing
/// on <model>" or a model fallback of the form "Opus limit reached · now
/// using Sonnet"; a bare marker would class those as `usage_limit`, and
/// auto-drive would then stop as USAGE_LIMIT. Both apostrophes match because
/// the marker starts after it. "fast limit" is absent because fast mode falls
/// back to normal mode and does not block the account. A bare "hit your
/// limit" is absent because model prose and tool output also use it; the
/// harness's own messages always name the limit.
/// List order does not pick the reported signal; the classifier reports the
/// marker that appears earliest in the text.
const CLAUDE: Patterns = Patterns {
    markers: &[
        "session limit",
        "5-hour limit",
        "usage limit",
        "usage_limit_reached",
        "quota exceeded",
        "monthly limit",
        WEEKLY_LIMIT,
        "hit your opus limit",
        "hit your sonnet limit",
        "hit your fable limit",
        SPEND_LIMIT,
    ],
    epoch_marker: Some("Claude AI usage limit reached"),
    anchor: Some(RESETS),
    instant: false,
    message_prefix: Some("You've hit your "),
    whole_lines: &[],
    rate_limit: CLAUDE_RATE_LIMIT,
};

/// Codex's patterns (issue #2911).
///
/// Codex carries neither shape Claude's row carries: its messages have no
/// middle dot, and a reset that one states has a form that is not read. Whole
/// lines ([`WholeLine`]) are the shape they do have.
/// `rate_limit` is empty because nothing reads Codex's own 429 envelope yet,
/// and an empty list matches nothing.
///
/// Over the 72 hours to 21 November 2026, 36 runs ended as `indeterminate`
/// on the credits message and were reported as authentication rejections
/// (#2876). On 27 November Codex printed it after `ERROR: `, and printed the
/// usage-limit and service rate-limit lines, and none waited (#2952). Each
/// is a limit, so it classifies as one and waits like one. The usage-limit
/// line needs no marker of its own: Claude's "usage limit" already matches
/// it. The usage and rate lines are [`LimitKind::Session`], the existing
/// fallback kind: neither names a budget.
const CODEX: Patterns = Patterns {
    markers: &[CODEX_CREDITS, CODEX_QUOTA],
    epoch_marker: None,
    anchor: None,
    instant: false,
    message_prefix: None,
    whole_lines: &[
        WholeLine {
            opens: &[CODEX_CREDITS],
            ends: None,
            kind: LimitKind::Credits,
        },
        WholeLine {
            opens: &[CODEX_USAGE, CODEX_USAGE_HIT],
            ends: None,
            kind: LimitKind::Session,
        },
        WholeLine {
            opens: &[CODEX_SERVICE_RATE],
            ends: None,
            kind: LimitKind::Session,
        },
        WholeLine {
            opens: CODEX_EXEC_FAILED,
            ends: Some(CODEX_SERVICE_RATE),
            kind: LimitKind::Session,
        },
    ],
    rate_limit: &[],
};

/// The line `amplihack gemini` prints for a Gemini spend stop (issue #3819).
const GEMINI_SPEND: &str = "gemini usage limit (spend)";

/// The line `amplihack gemini` prints for every other Gemini quota stop.
const GEMINI_SESSION: &str = "gemini usage limit (session)";

/// The words a relative reset follows in a Gemini quota message, lower case.
///
/// - `reset after `: the server's own text ("Your quota will reset after
///   2h30m15s.").
/// - `retry after `: what Gemini CLI appends to the server's message when
///   the response carries a `RetryInfo` delay ("Suggested retry after
///   3600s."), in `packages/core/src/utils/googleQuotaErrors.ts`. A delay
///   over its five-minute ceiling makes the stop a `TerminalQuotaError`.
/// - `retry in `: the server text Gemini CLI falls back to reading when there
///   is no `RetryInfo` ("Please retry in 34.07s"), passed on unchanged.
const GEMINI_RESET_ANCHORS: &[&str] = &["reset after ", "retry after ", "retry in "];

/// What every line [`gemini_limit_line`] builds opens with.
const GEMINI_OPENS: &str = "Gemini usage limit (";

/// What the instant of a reset follows at the end of such a line.
const GEMINI_RESETS: &str = " \u{b7} resets ";

/// The form of that instant: UTC, to the second.
const INSTANT: &str = "%Y-%m-%dT%H:%M:%SZ";

/// The length of an [`INSTANT`], in bytes.
const INSTANT_LEN: usize = 20;

/// Gemini CLI's patterns (issue #3819).
///
/// Gemini CLI 0.74.0 run with `-o json` reports a stop on stderr as bare
/// pretty-printed JSON, `{"session_id": ..., "error": {"type": ...,
/// "message": ..., "code": ...}}`, after retrying a 429 itself (see
/// `launch/fixtures/gemini-json-output-0.74.0.ts.txt`). No line of that is a message a reader here
/// can hold to a position, so `amplihack gemini` reads the JSON and prints
/// one whole line of its own, built by [`gemini_limit_line`]. These shapes
/// are those lines. Both contain "usage limit", which the classifier
/// already matches in [`CLAUDE`]'s markers, so this row adds no marker and
/// the generic 429 envelopes stay transient (#2857).
const GEMINI: Patterns = Patterns {
    markers: &[],
    epoch_marker: None,
    anchor: None,
    instant: true,
    message_prefix: None,
    whole_lines: &[
        WholeLine {
            opens: &[GEMINI_SPEND],
            ends: None,
            kind: LimitKind::Spend,
        },
        WholeLine {
            opens: &[GEMINI_SESSION],
            ends: None,
            kind: LimitKind::Session,
        },
    ],
    rate_limit: &[],
};

/// The longest Gemini message, in characters, a limit line carries.
const GEMINI_MESSAGE_CHARS: usize = 400;

/// Issue #3819: the one line `amplihack gemini` prints when Gemini CLI
/// stopped on a quota, or `None` when its error is not one.
///
/// `error_type` and `message` are the `error.type` and `error.message` of
/// Gemini's JSON error report. Only Gemini's two quota error types count:
/// `TerminalQuotaError` and `RetryableQuotaError`, the second reaching here
/// only once Gemini's own retries are spent.
///
/// Gemini CLI raises a server capacity shortage as a `TerminalQuotaError`
/// too, so that it falls back to another model at once. Treating such a stop
/// as not a limit of the account is amplihack's decision, not Gemini's: a
/// message with Gemini's capacity words ("exhausted your capacity",
/// "capacity exceeded", `MODEL_CAPACITY_EXHAUSTED`) that states no reset
/// gives `None`, so nothing waits on a login that is not spent; it is a
/// [`gemini_short_stop`] instead. Gemini also raises one from the response's
/// `ErrorInfo` reason (`MODEL_CAPACITY_EXHAUSTED`, `MODEL_CAPACITY_EXCEEDED`)
/// with the server's message, which need not hold those words. The JSON
/// report under `-o json` carries only the error's type, message and code,
/// not the reason, so such a stop cannot be told apart here and reads as a session
/// stop; its wait then ends at a stated reset, a change of login or
/// guidance.
///
/// A message naming a spend or spending cap, which is Gemini's own test, is
/// a spend stop; every other quota stop is a session one.
///
/// The line is `Gemini usage limit (<kind>): <message>`, with the message on
/// one line, control characters removed and cut to
/// [`GEMINI_MESSAGE_CHARS`]. Gemini states a reset only as a time from its
/// stop, after one of [`GEMINI_RESET_ANCHORS`] ("reset after 2h30m15s",
/// "Suggested retry after 3600s", "Please retry in 34.07s"), which means
/// nothing to a reader that comes later, so a session stop that states one
/// ends with ` \u{b7} resets <instant>`, counted from `now` (Unix seconds).
/// [`stated_instant`] reads it back for the verdict and for the wait. A spend
/// stop gets none: no window's reset lifts it.
pub(crate) fn gemini_limit_line(error_type: &str, message: &str, now: i64) -> Option<String> {
    if !matches!(error_type, "TerminalQuotaError" | "RetryableQuotaError") {
        return None;
    }
    let one_line: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = one_line.to_ascii_lowercase();
    let reset = gemini_relative_reset(&lower, now);
    if reset.is_none() && names_capacity(&lower) {
        return None;
    }
    let spend = names_spend_cap(&lower);
    let label = if spend { "spend" } else { "session" };
    let shown: String = one_line.chars().take(GEMINI_MESSAGE_CHARS).collect();
    let resets = reset
        .filter(|_| !spend)
        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
        .map(|at| format!("{GEMINI_RESETS}{}", at.format(INSTANT)))
        .unwrap_or_default();
    Some(format!("{GEMINI_OPENS}{label}): {shown}{resets}"))
}

/// Whether a lower-case Gemini message has Gemini's capacity words.
fn names_capacity(lower: &str) -> bool {
    [
        "exhausted your capacity",
        "capacity exceeded",
        "model_capacity_exhausted",
    ]
    .iter()
    .any(|p| lower.contains(p))
}

/// Whether a lower-case Gemini message names a spend or spending cap.
fn names_spend_cap(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    words
        .windows(2)
        .any(|pair| matches!(pair[0], "spend" | "spending") && pair[1] == "cap")
}

/// The longest stated reset, in seconds, of a Gemini stop that is still
/// short-lived: Gemini CLI's own ceiling, above which it raises a
/// `RetryInfo` delay as a `TerminalQuotaError`.
const GEMINI_SHORT_RESET_SECS: i64 = 300;

/// A Gemini stop that is expected to lift within minutes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct GeminiShortStop {
    /// The instant its message says it lifts, in Unix seconds.
    pub(crate) reset: Option<i64>,
}

/// Issue #3819: whether a Gemini stop is short-lived, so that starting
/// Gemini again within minutes may succeed. `None` for any other stop.
///
/// Short-lived are: a stop that states a reset of at most
/// [`GEMINI_SHORT_RESET_SECS`], and, with no reset stated, a server capacity
/// shortage or a `RetryableQuotaError`, the type Gemini CLI itself gives a
/// 429 it retries. A spend stop never is. The arguments are those of
/// [`gemini_limit_line`].
pub(crate) fn gemini_short_stop(
    error_type: &str,
    message: &str,
    now: i64,
) -> Option<GeminiShortStop> {
    if !matches!(error_type, "TerminalQuotaError" | "RetryableQuotaError") {
        return None;
    }
    let lower = message.to_ascii_lowercase();
    if names_spend_cap(&lower) {
        return None;
    }
    let reset = gemini_relative_reset(&lower, now);
    let short = match reset {
        Some(at) => at.saturating_sub(now) <= GEMINI_SHORT_RESET_SECS,
        None => error_type == "RetryableQuotaError" || names_capacity(&lower),
    };
    short.then_some(GeminiShortStop { reset })
}

/// The instant of the first relative reset `lower` (a message in lower case)
/// states after one of [`GEMINI_RESET_ANCHORS`], counted from `now`. A
/// fragment that does not parse is passed over for a later one.
fn gemini_relative_reset(lower: &str, now: i64) -> Option<i64> {
    let mut found: Vec<(usize, &str)> = GEMINI_RESET_ANCHORS
        .iter()
        .flat_map(|anchor| lower.match_indices(anchor))
        .collect();
    found.sort_unstable();
    found
        .into_iter()
        .find_map(|(at, anchor)| limit_reset::parse_relative(&lower[at + anchor.len()..], now))
}

/// What every line [`agy_limit_line`] builds opens with (issue #3827).
const AGY_OPENS: &str = "agy usage limit (";

/// The lines `amplihack agy` prints for agy's stops, one per kind, lower
/// case as the whole-line reader compares them.
const AGY_SESSION: &str = "agy usage limit (session)";
const AGY_WEEKLY: &str = "agy usage limit (weekly)";
const AGY_SPEND: &str = "agy usage limit (spend)";
const AGY_CREDITS: &str = "agy usage limit (credits)";

/// agy's patterns (issue #3827).
///
/// agy 1.6.1 reports a headless turn that ends on a model or agent error as
/// one `AGY_ERROR: {...}` line on stderr and exits with code 3; the object
/// carries a canonical status, an HTTP or gRPC code, whether the error is
/// retryable, an error id, and a short message. `amplihack agy` reads it and
/// prints one whole line of its own, built by [`agy_limit_line`]. These
/// shapes are those lines. Each contains "usage limit", which the classifier
/// already matches in [`CLAUDE`]'s markers, so this row adds no marker.
const AGY: Patterns = Patterns {
    markers: &[],
    epoch_marker: None,
    anchor: None,
    instant: true,
    message_prefix: None,
    whole_lines: &[
        WholeLine {
            opens: &[AGY_SPEND],
            ends: None,
            kind: LimitKind::Spend,
        },
        WholeLine {
            opens: &[AGY_CREDITS],
            ends: None,
            kind: LimitKind::Credits,
        },
        WholeLine {
            opens: &[AGY_WEEKLY],
            ends: None,
            kind: LimitKind::Weekly,
        },
        WholeLine {
            opens: &[AGY_SESSION],
            ends: None,
            kind: LimitKind::Session,
        },
    ],
    rate_limit: &[],
};

/// agy's own words for a spent quota, lower case: the stops its 1.6.1
/// binary names ("Usage limit reached", "5-hour usage limit reached",
/// "Model quota exhausted", "Model quota reached", "Out of credits"). A
/// report whose status is not `RESOURCE_EXHAUSTED` and whose code is not
/// 429 is a quota stop only when its message has one of them.
const AGY_LIMIT_WORDS: &[&str] = &[
    "usage limit reached",
    "quota exhausted",
    "quota reached",
    "quota exceeded",
    "out of credits",
];

/// The longest agy message, in characters, a limit line carries.
const AGY_MESSAGE_CHARS: usize = 400;

/// The first of `keys` in `report` (or its `error` object) that is a string.
fn agy_text<'a>(report: &'a serde_json::Value, keys: &[&str]) -> Option<&'a str> {
    let inner = report.get("error").filter(|e| e.is_object());
    [Some(report), inner].into_iter().flatten().find_map(|obj| {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_str))
    })
}

/// The first of `keys` in `report` (or its `error` object) that is an
/// integer.
fn agy_number(report: &serde_json::Value, keys: &[&str]) -> Option<i64> {
    let inner = report.get("error").filter(|e| e.is_object());
    [Some(report), inner].into_iter().flatten().find_map(|obj| {
        keys.iter()
            .find_map(|k| obj.get(*k).and_then(serde_json::Value::as_i64))
    })
}

/// Issue #3827: the one line `amplihack agy` prints when agy stopped on a
/// quota, or `None` when its error is not one.
///
/// `report` is the JSON object after `AGY_ERROR: `. Its field names are read
/// loosely, at the top level or in an `error` object, because agy documents
/// what the report holds and not its keys: the message from `short_error`,
/// `message` or `error_message`; the status from `status`,
/// `canonical_status` or a string `code`; the code from `code`,
/// `http_status`, `http_code` or `status_code`; `retryable`; and a reset
/// from `reset_time` or `quota_reset_time` (RFC 3339) or
/// `retry_after_seconds`.
///
/// A quota stop is a `RESOURCE_EXHAUSTED` status, a 429 code, or a message
/// in [`AGY_LIMIT_WORDS`]. As for Gemini, two such stops are left to the
/// runner's transient handling instead, because nothing about the account is
/// spent: a capacity shortage, and a stop agy marks retryable, when either
/// states no reset. agy retries short per-minute rate limits itself and
/// marks a hard quota as not retryable.
///
/// The kind is read from the message: credits, then a spend or spending cap,
/// then a weekly window, else the session window. The line is `agy usage
/// limit (<kind>): <message>`, on one line and cut to [`AGY_MESSAGE_CHARS`].
/// A session or weekly stop that states a reset ends with ` \u{b7} resets
/// <instant>`, counted from `now` when the reset is relative; credits and
/// spend get none, because no window's reset lifts them.
pub(crate) fn agy_limit_line(report: &serde_json::Value, now: i64) -> Option<String> {
    if !report.is_object() {
        return None;
    }
    let message = agy_text(report, &["short_error", "message", "error_message"]).unwrap_or("");
    let one_line = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let lower = one_line.to_ascii_lowercase();
    let status = agy_text(report, &["status", "canonical_status", "code"]).unwrap_or("");
    let code = agy_number(report, &["code", "http_status", "http_code", "status_code"]);
    let quota = status.eq_ignore_ascii_case("RESOURCE_EXHAUSTED")
        || code == Some(429)
        || AGY_LIMIT_WORDS.iter().any(|w| lower.contains(w));
    if !quota {
        return None;
    }
    let kind = if lower.contains("credit") {
        LimitKind::Credits
    } else if names_spend_cap(&lower) || lower.contains(SPEND_LIMIT) {
        LimitKind::Spend
    } else if lower.contains("weekly") || lower.contains("7-day") {
        LimitKind::Weekly
    } else {
        LimitKind::Session
    };
    let reset = agy_text(report, &["reset_time", "quota_reset_time"])
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp())
        .or_else(|| {
            agy_number(report, &["retry_after_seconds"])
                .filter(|s| *s >= 0)
                .map(|s| now.saturating_add(s))
        })
        .or_else(|| gemini_relative_reset(&lower, now));
    let retryable = report
        .get("retryable")
        .or_else(|| report.get("error").and_then(|e| e.get("retryable")))
        .and_then(serde_json::Value::as_bool)
        == Some(true);
    if reset.is_none() && kind == LimitKind::Session && (retryable || names_capacity(&lower)) {
        return None;
    }
    let label = match kind {
        LimitKind::Session => "session",
        LimitKind::Weekly => "weekly",
        LimitKind::Spend => "spend",
        LimitKind::Credits => "credits",
    };
    let shown: String = if one_line.is_empty() {
        status.chars().filter(|c| !c.is_control()).collect()
    } else {
        one_line
    }
    .chars()
    .take(AGY_MESSAGE_CHARS)
    .collect();
    let resets = reset
        .filter(|_| matches!(kind, LimitKind::Session | LimitKind::Weekly))
        .and_then(|at| chrono::DateTime::from_timestamp(at, 0))
        .map(|at| format!("{GEMINI_RESETS}{}", at.format(INSTANT)))
        .unwrap_or_default();
    Some(format!("{AGY_OPENS}{label}): {shown}{resets}"))
}

/// Issue #3819: the reset instant of the last line in `text` that
/// [`gemini_limit_line`] or [`agy_limit_line`] (issue #3827) built, as Unix
/// seconds and as it is written. `None` when there is no such line or it
/// states no reset.
///
/// The line may sit inside another, as it does when an outer step quotes a
/// nested one's error, so it is found by its opening words and not held to a
/// position. This reads when a stop the classifier has already named ends; it
/// never decides that there was one.
pub(crate) fn stated_instant(text: &str) -> Option<(i64, &str)> {
    let opens = [GEMINI_OPENS, AGY_OPENS]
        .iter()
        .filter_map(|o| text.rfind(o))
        .max()?;
    let line = text[opens..].lines().next()?;
    let at = line.find(GEMINI_RESETS)? + GEMINI_RESETS.len();
    let written = line.get(at..at + INSTANT_LEN)?;
    let instant = chrono::NaiveDateTime::parse_from_str(written, INSTANT).ok()?;
    Some((instant.and_utc().timestamp(), written))
}

/// The 429 envelopes Claude Code prints: the one definition of the phrases
/// (issue #2857).
///
/// Two readers share it and read it differently. [`rate_limit`] matches these
/// at the start of one line only, for the one decision #2857 names: whether
/// the retry a limit wait earned was rejected at once. The recipe runner's
/// `failure_markers::TRANSIENT_MARKERS` is composed from this list, so a 429
/// anywhere in a failure's evidence is still a transient transport fault
/// there, and in auto-drive's terminal decisions.
///
/// They are never added to [`CLAUDE`]`.markers`: the classifier reads the
/// markers, and a 429 added there would turn every transient rate limit into
/// a usage limit that waits for hours.
pub(super) const CLAUDE_RATE_LIMIT: &[&str] = &[
    "api error: 429",
    "429 too many requests",
    "rate_limit_error",
    "rate limit exceeded",
];

/// Every harness's markers, for the classifier.
pub(crate) fn all_markers() -> Vec<&'static str> {
    Harness::ALL
        .iter()
        .flat_map(|h| h.patterns().markers.iter().copied())
        .collect()
}

/// `None` when no line of stderr or stdout starts with an epoch marker.
/// Otherwise the reset that line states, `None` inside when it states none.
/// The last such line of stderr wins, then the last of stdout. The marker
/// must start the line: `model: <marker>|1` states nothing.
pub(crate) fn epoch_marker(stderr: &[u8], stdout: &[u8]) -> Option<Option<i64>> {
    Harness::ALL.iter().find_map(|h| {
        // A row with no epoch form is skipped whole: an empty prefix would
        // match every line and claim a reset no harness stated (#2911).
        let marker = h.patterns().epoch_marker?.as_bytes();
        let line =
            last_line_starting(stderr, marker).or_else(|| last_line_starting(stdout, marker))?;
        Some(epoch_digits(&line[marker.len()..]))
    })
}

fn last_line_starting<'a>(bytes: &'a [u8], prefix: &[u8]) -> Option<&'a [u8]> {
    bytes
        .split(|&b| b == b'\n')
        .rfind(|l| l.starts_with(prefix))
}

fn epoch_digits(rest: &[u8]) -> Option<i64> {
    let digits = rest.strip_prefix(b"|")?;
    let n = digits.iter().take_while(|b| b.is_ascii_digit()).count();
    if n == 0 || n > 19 {
        return None;
    }
    digits[..n].iter().try_fold(0i64, |acc, d| {
        acc.checked_mul(10)?.checked_add(i64::from(d - b'0'))
    })
}

/// A harness's own usage-limit message, as the usage-limit wait reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LimitMessage {
    pub(crate) harness: Harness,
    /// Which window or budget the message names (issue #2911). A spend
    /// limit's line may also say when the session or weekly window resets,
    /// which `reset` then holds, and the kind stays [`LimitKind::Spend`].
    pub(crate) kind: LimitKind,
    /// The reset the message states, not clamped; `None` when it states
    /// none that parses.
    pub(crate) reset: Option<i64>,
}

impl LimitMessage {
    /// Whether this is a spend limit, which no usage window's reset lifts.
    /// Derived from [`Self::kind`] rather than stored beside it, so the two
    /// cannot disagree.
    pub(crate) fn spend(self) -> bool {
        self.kind == LimitKind::Spend
    }
}

/// The harness's own limit message in an attempt's output: the last stderr
/// line that has its shape, else the last non-empty line of the stdout tail
/// when that line has it. In `-p` mode stdout is the model's answer, so
/// only a whole line in the message's shape counts there. The shape is a
/// line starting with the epoch marker and `|`, a line opening with the
/// harness's whole-line message, or one starting with the message prefix and
/// also containing `limit` and the middle dot.
pub(crate) fn limit_message(stderr: &[u8], stdout: &[u8], now: i64) -> Option<LimitMessage> {
    let err = String::from_utf8_lossy(stderr);
    let out = String::from_utf8_lossy(stdout);
    Harness::ALL.iter().find_map(|&h| {
        let p = h.patterns();
        let line = positioned(&err, &out, |l| shaped(p, l))?;
        let reset = match p.epoch_marker.and_then(|m| line.strip_prefix(m)) {
            Some(rest) => epoch_digits(rest.as_bytes()),
            None => p
                .anchor
                .and_then(|anchor| {
                    line.to_ascii_lowercase()
                        .find(anchor)
                        .and_then(|at| limit_reset::parse(&line[at + anchor.len()..], now))
                })
                .or_else(|| {
                    p.instant
                        .then(|| stated_instant(line))
                        .flatten()
                        .map(|(at, _)| at)
                }),
        };
        Some(LimitMessage {
            harness: h,
            // A whole-line message names its own kind outright.
            kind: whole_line_kind(p, line).unwrap_or_else(|| LimitKind::of(line)),
            reset,
        })
    })
}

/// One model whose own limit a Claude message states (issue #3537): the
/// per-model names in Claude Code's limit table (see [`CLAUDE`]). Issue
/// #3706: one definition, in `amplihack_utils::limit_model`, which the
/// rotator's per-model record and the limit-resume hook also read. A closed
/// set read from the message's words and never a copy of them, so the line
/// that states the model takes its fixed noun from there.
pub(crate) use amplihack_utils::limit_model::LimitModel;

/// Issue #3537: the model whose own limit the message [`limit_message`]
/// reads names, or `None` when it names the login's limit. The same line is
/// read, chosen by the same rule, and only a prefix-shaped Claude line can
/// name a model: an epoch line and a whole-line message never do.
pub(crate) fn limit_model(stderr: &[u8], stdout: &[u8]) -> Option<LimitModel> {
    let err = String::from_utf8_lossy(stderr);
    let out = String::from_utf8_lossy(stdout);
    let (p, line) = Harness::ALL.iter().find_map(|&h| {
        let p = h.patterns();
        positioned(&err, &out, |l| shaped(p, l)).map(|line| (p, line))
    })?;
    let prefix = p.message_prefix?;
    let curly = prefix.replace('\'', "\u{2019}");
    (line.starts_with(prefix) || line.starts_with(curly.as_str()))
        .then(|| LimitModel::of(line))
        .flatten()
}

/// Issue #3702: the usage window whose reset a spend-limit message states,
/// or `None`. Claude Code's spend message on a plan login ends with "your
/// session limit resets ..." or "your weekly limit resets ...": the plan's
/// own window is full and no spend is left to continue past it. The kind
/// stays [`LimitKind::Spend`], which a credit login needs (issue #3627);
/// `rotate::step_block` uses this to name the window for a plan login. The
/// same line [`limit_message`] reads is read, and the window must be named
/// before the reset anchor.
pub(crate) fn spend_window(stderr: &[u8], stdout: &[u8]) -> Option<LimitKind> {
    let err = String::from_utf8_lossy(stderr);
    let out = String::from_utf8_lossy(stdout);
    let (p, line) = Harness::ALL.iter().find_map(|&h| {
        let p = h.patterns();
        positioned(&err, &out, |l| shaped(p, l)).map(|line| (p, line))
    })?;
    let lower = line.to_ascii_lowercase();
    if whole_line_kind(p, line).is_some() || LimitKind::of(line) != LimitKind::Spend {
        return None;
    }
    let reset_at = lower.find(p.anchor?)?;
    let named = |w: &str| lower[..reset_at].rfind(w);
    let session = ["session limit", "5-hour limit"]
        .iter()
        .filter_map(|w| named(w))
        .max();
    match (session, named(WEEKLY_LIMIT)) {
        (Some(s), Some(w)) if w > s => Some(LimitKind::Weekly),
        (Some(_), _) => Some(LimitKind::Session),
        (None, Some(_)) => Some(LimitKind::Weekly),
        (None, None) => None,
    }
}

/// The one line an attempt's output may be judged by: the last stderr line
/// that `is_it` accepts, else the last non-empty line of the stdout tail when
/// that line is accepted. Lines are trimmed first.
///
/// The position is the whole rule. In `-p` mode stdout is the model's answer,
/// so a phrase inside a sentence, or in a line the model wrote before its
/// closing one, is the model talking about a limit and not the harness
/// reporting one. Shared by [`limit_message`] and [`rate_limit`] so the two
/// readings cannot drift apart, and by the rejected-login reading of harness
/// overflow (issue #1621) for the same reason.
pub(crate) fn positioned<'a>(
    err: &'a str,
    out: &'a str,
    is_it: impl Fn(&str) -> bool,
) -> Option<&'a str> {
    err.lines().map(str::trim).rfind(|l| is_it(l)).or_else(|| {
        out.lines()
            .map(str::trim)
            .rfind(|l| !l.is_empty())
            .filter(|l| is_it(l))
    })
}

fn shaped(p: &Patterns, line: &str) -> bool {
    if p.epoch_marker
        .and_then(|m| line.strip_prefix(m))
        .is_some_and(|rest| rest.starts_with('|'))
    {
        return true;
    }
    if whole_line_kind(p, line).is_some() {
        return true;
    }
    let Some(prefix) = p.message_prefix else {
        return false;
    };
    let curly = prefix.replace('\'', "\u{2019}");
    (line.starts_with(prefix) || line.starts_with(curly.as_str()))
        && line.to_ascii_lowercase().contains("limit")
        && line.contains('\u{b7}')
}

/// The kind the first of the row's whole-line messages that `line` is
/// states, or `None` when it is none of them (issues #2911 and #2952).
fn whole_line_kind(p: &Patterns, line: &str) -> Option<LimitKind> {
    p.whole_lines
        .iter()
        .find(|w| whole_line(line, w))
        .map(|w| w.kind)
}

/// The limit that `error`, the one error a Codex run ended with, states
/// (issue #2005). A limit is one line, so a longer error states none.
pub(crate) fn codex_limit(error: &str) -> Option<LimitKind> {
    (!error.contains('\n'))
        .then(|| whole_line_kind(&CODEX, error))
        .flatten()
}

/// `line` without the one [`LOG_LEVELS`] prefix it may open with.
pub(crate) fn without_log_level(line: &str) -> &str {
    LOG_LEVELS
        .iter()
        .find_map(|level| line.strip_prefix(level))
        .unwrap_or(line)
}

/// Whether `line` is the whole-line message `w`.
///
/// The line, already trimmed by [`positioned`], may start with one
/// [`LOG_LEVELS`] prefix, and must then *open* with one of the message's
/// phrases. Without `ends`, what follows must be a delimiter rather than
/// more of a word: the harness prints its own sentence after it ("... out of
/// credits. Add credits to continue."), while a model writing about the
/// phrase puts words in front of it. With `ends`, the line must end with
/// `": "` and that phrase. A bare `contains` would match a phrase anywhere
/// in a sentence, which is the weaker rule this deliberately is not. The
/// comparison is case-insensitive, as every other reading here is, and a
/// curly apostrophe reads as a straight one.
fn whole_line(line: &str, w: &WholeLine) -> bool {
    let line = without_log_level(line);
    let lower = line.to_ascii_lowercase().replace('\u{2019}', "'");
    w.opens.iter().any(|phrase| {
        let Some(rest) = lower.strip_prefix(phrase) else {
            return false;
        };
        match w.ends {
            Some(end) => rest
                .strip_suffix(end)
                .is_some_and(|middle| middle.ends_with(": ")),
            None => rest.chars().next().is_none_or(|c| !c.is_alphanumeric()),
        }
    })
}

/// The reset a usage-limit message states, quoted verbatim for the
/// operator: the instant on a Gemini stop's line ([`stated_instant`]), else
/// the rest of the line after the first anchor, in any case. The second is
/// never parsed into a timestamp, so no zone is invented.
pub(crate) fn reset_hint(text: &str) -> Option<String> {
    if let Some((_, written)) = stated_instant(text) {
        return Some(written.to_string());
    }
    let at = text.to_ascii_lowercase().find(RESETS)?;
    let hint: String = text[at + RESETS.len()..]
        .chars()
        .take_while(|c| *c != '\n' && *c != '\r')
        .collect();
    let hint = hint.trim();
    (!hint.is_empty()).then(|| hint.to_string())
}

/// Whether an attempt's output carries a harness 429 envelope, read at the
/// one position [`limit_message`] reads a usage-limit message at (issue
/// #2857): a whole line of stderr, or the last non-empty line of the stdout
/// tail.
///
/// The launcher's supervisor asks it in two places: the retry a limit wait
/// earned came back rejected at once, so the signal that ended that wait was
/// wrong; and a recipe step with the wait off failed, which is then reported
/// as turned away. The runner's own classifier does not read it. A 429 stays what the
/// classifier calls it, a transient transport fault that clears in seconds,
/// and the wait's own reader of limit messages still ignores it.
///
/// The envelope must start the line, in any case: `429 Too Many Requests`
/// counts, `got a 429 Too Many Requests from the proxy` does not. A prefix
/// ending in a digit must not be followed by another, so `API Error: 4290`
/// is not `API Error: 429`.
pub(crate) fn rate_limit(stderr: &[u8], stdout: &[u8]) -> bool {
    let err = String::from_utf8_lossy(stderr).to_ascii_lowercase();
    let out = String::from_utf8_lossy(stdout).to_ascii_lowercase();
    Harness::ALL.iter().any(|h| {
        let p = h.patterns();
        positioned(&err, &out, |l| p.rate_limit.iter().any(|m| envelope(l, m))).is_some()
    })
}

/// Whether the lowercased `line` opens with the lowercase envelope `marker`.
fn envelope(line: &str, marker: &str) -> bool {
    let Some(rest) = line.strip_prefix(marker) else {
        return false;
    };
    !(marker.ends_with(|c: char| c.is_ascii_digit())
        && rest.starts_with(|c: char| c.is_ascii_digit()))
}
