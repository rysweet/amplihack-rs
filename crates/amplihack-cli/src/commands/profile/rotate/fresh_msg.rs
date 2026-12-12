//! Issue #1870: the `reread:` and `damp:` log lines of the freshness gate
//! and swap-back damping. Fixed text, a validated profile name and whole
//! percentages only; never an error string, Claude's output or an account.
//! Issue #3714: also the end of a `reject:` line that names the records of a
//! limit on one model, which adds model nouns and times.

use super::decide::target_confirm::Why;
use super::decide::{Probed, Reading};
use super::ledger::model_limit::{self, ModelLimits};
use super::log::Shown;
use super::log::msg::{self, usage};
use crate::commands::profile::name::ProfileName;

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
/// `reread: <name> live <stored direct reading|direct re-read> s=<a>% w=<b>%
/// observed <epoch|none>`, or `unknown` in place of the figures.
pub fn answered(name: &ProfileName, source: Source, p: &Probed) -> String {
    let source = match source {
        Source::Stored => "stored direct reading",
        Source::Direct => "direct re-read",
    };
    let figures = match p.reading {
        Reading::Measured { session, week } if !p.unknown => {
            let week = p.windows.week.map_or(week, |w| w.used);
            format!("s={session:.0}% w={week:.0}%")
        }
        _ => "unknown".to_string(),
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

/// `reread: <name> limit reached; treated as unknown`.
pub fn limit(name: &ProfileName) -> String {
    format!("reread: {name} limit reached; treated as unknown")
}

/// `reread: <name> time limit reached; treated as unknown`: the gate's one
/// time limit for all its re-reads is spent.
pub fn time_limit(name: &ProfileName) -> String {
    format!("reread: {name} time limit reached; treated as unknown")
}

/// `damp: <name> swapped away exhausted; no later reading shows room`.
pub fn still_damped(name: &ProfileName) -> String {
    format!("damp: {name} swapped away exhausted; no later reading shows room")
}

/// `damp: <name> later reading shows room; swap-back allowed`.
pub fn lifted(name: &ProfileName) -> String {
    format!("damp: {name} later reading shows room; swap-back allowed")
}
