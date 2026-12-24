//! Issue #1870: the `reread:` and `damp:` log lines of the freshness gate
//! and swap-back damping. Fixed text, a validated profile name and whole
//! percentages only; never an error string, Claude's output or an account.
//! Issue #3714: also the end of a `reject:` line that names the records of a
//! limit on one model, which adds model nouns and times.

use super::decide::target_confirm::Why;
use super::decide::{Probed, Reading};
use super::ledger::model_limit::{self, ModelLimits};
use super::log::Shown;
use super::log::msg::{self, pct, usage};
use super::settings::{HostModels, Settings};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;

/// Issue #3714: the end of the `reject:` line for `to`, whose confirming
/// read came back unknown (`why`): each record of a limit on one model whose
/// week is in `p`, the reading the decision used
/// ([`msg::no_room_records`]). Empty for any other reason.
pub fn named(why: &Why, limits: &ModelLimits, (to, p): &(ProfileName, Probed)) -> String {
    if !matches!(why, Why::Unknown(_)) {
        return String::new();
    }
    let records = model_limit::shown(limits, to.as_str(), &p.windows.week_models);
    msg::no_room_records(&records)
}

/// `reread: <name> reading stale s=<a>% w=<b>%; fresh s=<c>% w=<d>%`.
pub fn stale(name: &ProfileName, old: &Shown, new: &Shown) -> String {
    format!(
        "reread: {name} reading stale {}; fresh {}",
        usage(old, " "),
        usage(new, " ")
    )
}

/// Issue #2211: the live login's reading was frozen or old and is read
/// again. Fixed text, with no figures.
pub const STALE_LIVE: &str = "stale live reading; re-read";

/// Issue #3804: which source answered a live re-read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The stored direct reading (issue #3702).
    Stored,
    /// A direct re-read of the usage source.
    Direct,
}

/// Issue #3804: what a live re-read returned, before it is judged.
/// `reread: <name> live <stored direct reading|direct re-read> <figures>
/// observed <epoch|none>`. The figures are written as the other rotate
/// lines write them (`msg::usage`), rounded down: `s=<a>% w=<b>%` for a
/// measured reading, `exhausted s=<a>% w=<b>%` for a full (`Exhausted`) one,
/// `failed` for a failed one, and `unknown, still running` for a read that
/// had not finished.
pub fn answered(name: &ProfileName, source: Source, p: &Probed) -> String {
    let source = match source {
        Source::Stored => "stored direct reading",
        Source::Direct => "direct re-read",
    };
    let full = matches!(p.reading, Reading::Exhausted { .. });
    let figures = usage(&Shown::of(p), " ");
    let figures = if full {
        format!("exhausted {figures}")
    } else {
        figures
    };
    let observed = p.observed_at.map_or("none".to_string(), |t| t.to_string());
    format!("reread: {name} live {source} {figures} observed {observed}")
}

/// `reread: <name> failed; treated as unknown`.
pub fn failed(name: &ProfileName) -> String {
    format!("reread: {name} failed; treated as unknown")
}

/// Issue #3458: the live login's re-read failed, so the rotator keeps it
/// this cycle and decides no swap on a live side it could not read.
/// `reread: <name> live re-read failed; live login kept`.
pub fn kept_live(name: &ProfileName) -> String {
    format!("reread: {name} live re-read failed; live login kept")
}

/// `reread: <name> time limit reached; treated as unknown`: the gate's one
/// time limit for all its re-reads is spent.
pub fn time_limit(name: &ProfileName) -> String {
    format!("reread: {name} time limit reached; treated as unknown")
}

/// Issue #4026: `reread: <name> not read; the cycle's one confirming read
/// answered for another login`.
pub fn confirmation_used(name: &ProfileName) -> String {
    format!("reread: {name} not read; the cycle's one confirming read answered for another login")
}

/// Issue #4103: `reread: <name> goes before <first>, which was not read: a
/// read in this cycle confirmed it`.
pub fn confirmed_first(name: &ProfileName, first: &ProfileName) -> String {
    format!(
        "reread: {name} goes before {first}, which was not read: a read in this cycle confirmed it"
    )
}

/// Issue #4026: `reread: <name> model week read; w=<n>%(<model>)`, one
/// figure for each named model the `/usage` text showed.
pub fn model_read(name: &ProfileName, weeks: &[&UsageWindow]) -> String {
    let week = |w: &&UsageWindow| format!(" w={}%({})", pct(w.used_percentage), w.label);
    let weeks: String = weeks.iter().map(week).collect();
    format!("reread: {name} model week read;{weeks}")
}

/// Issue #4026: `reread: <name> gave no week for <models> in this cycle;
/// judged on its other figures`.
pub fn model_unread(name: &ProfileName, models: HostModels) -> String {
    format!("reread: {name} gave no week for {models} in this cycle; judged on its other figures")
}

/// Issue #4035: `reread: <name> gave no week for <models> in this cycle; its
/// last one can have reached <week-at>%, as the live login's; passed over`.
pub fn model_near(name: &ProfileName, s: &Settings) -> String {
    format!(
        "reread: {name} gave no week for {} in this cycle; its last one can have reached {}%, as the live login's; passed over",
        s.models, s.week_at
    )
}

/// `reread: <name> not read again after its own HTTP 429; treated as
/// unknown`: issue #3962, the login's own read in the cycle answered 429.
pub fn refused_own(name: &ProfileName) -> String {
    format!("reread: {name} not read again after its own HTTP 429; treated as unknown")
}

/// `stay: <name> left only for the age of its reading (<n>s old); no
/// candidate's last good reading is newer, so none is taken unconfirmed`:
/// issue #3962, review finding 1.
pub fn aged_stay(name: &ProfileName, age: i64) -> String {
    format!(
        "stay: {name} left only for the age of its reading ({age}s old); no candidate's last good reading is newer, so none is taken unconfirmed"
    )
}

/// Issue #4031: how a login's reset was seen (`reset_seen.rs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResetBy {
    TwoDirect,
    Text,
    /// One direct reading, when the ledger holds no peak above it.
    OneDirect,
}

/// Issue #4031: the allowance of `name` was reset before its window's stated
/// end, how that was seen, and what ended with it: the peaks, by window, the
/// records of a limit on one model that ended in the same cycle, and the
/// stored model figures when there were any.
pub fn reset_seen(
    name: &ProfileName,
    by: ResetBy,
    (session, week): (Option<f64>, Option<f64>),
    limits: &[LimitModel],
    models: bool,
) -> String {
    let by = match by {
        ResetBy::TwoDirect => "two direct readings",
        ResetBy::Text => "a usage text with a higher or later session",
        ResetBy::OneDirect => "one direct reading, with no peak recorded",
    };
    let peak = |window: &str, used: Option<f64>| Some(format!("{window} peak {}%", pct(used?)));
    let peaks = [peak("session", session), peak("week", week)];
    let limits = limits.iter().map(|m| format!("{} limit", m.noun()));
    let models = models.then(|| "stored model figures".to_string());
    let ended: Vec<String> = (peaks.into_iter().flatten().chain(limits).chain(models)).collect();
    let ended = if ended.is_empty() {
        "no record".to_string()
    } else {
        ended.join(", ")
    };
    format!(
        "reset: {name} allowance reset before its window's stated end, seen in {by}; ended: {ended}"
    )
}

/// Issue #4031: the stored model figures of `name` could not be removed, so
/// any peak of it stays and the next low reading tries again.
pub fn reset_not_kept(name: &ProfileName, cause: &ProfileError) -> String {
    format!(
        "note: {name} was reset, but its stored model figures were not removed ({cause}); the next low reading tries again"
    )
}

/// `damp: <name> swapped away exhausted; no later reading shows room`.
pub fn still_damped(name: &ProfileName) -> String {
    format!("damp: {name} swapped away exhausted; no later reading shows room")
}

/// `damp: <name> later reading shows room; swap-back allowed`.
pub fn lifted(name: &ProfileName) -> String {
    format!("damp: {name} later reading shows room; swap-back allowed")
}
