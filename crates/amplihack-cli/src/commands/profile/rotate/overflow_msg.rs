//! The rotate log lines for overflow profiles (issue #1606) and the
//! no-capacity ALERT (issue #1721). Re-exported
//! from `log::msg` with the other lines, and kept here to hold `log.rs`
//! within its line budget.

use super::log::timestamp;
use super::overflow::Hold;
use super::spend_blocks::{SPEND_LIMIT, kind_label};
use crate::commands::profile::name::ProfileName;
#[path = "overflow_names.rs"]
mod names;
use names::unread_names;
pub use names::{
    PlanNames, Unmeasured, model_counted, model_declined, model_way, not_measured, serve_way,
    stay_on_credit,
};

/// After `profile switch` onto API-key profile `name` (issue #1700).
pub fn switch_platform_note(name: &ProfileName) -> String {
    format!(
        "note: {name} is an API-key profile; work in ~/.claude is billed per token \
         until you run: amplihack profile switch --none"
    )
}

/// What a per-token profile passed, for [`per_token_reason`].
#[derive(Clone, Copy)]
pub enum CheckNote {
    /// An API-key profile's login check, with its fixed detail.
    Key(&'static str),
    /// A credit profile's probe.
    Credit,
    /// A credit profile auto-switch chose. It has no probe of its own, so
    /// all it knows is that the profile is marked overflow.
    Marked,
}

/// Why a move onto per-token profile `to` was allowed (issue #1804), written
/// before the swap line. `earliest` is the earliest plan reset, `None` when
/// no reading reports one, and `unmeasured` names the plan logins it could
/// not see (issue #3689), so the line claims only what was checked.
/// Everything here is fixed text, a profile name, a number or a time, so
/// nothing from a profile file can reach the log.
pub fn per_token_reason(
    to: &ProfileName,
    tier: u8,
    earliest: Option<i64>,
    unmeasured: &[&ProfileName],
    check: CheckNote,
) -> String {
    per_token_near(to, tier, (earliest, &[]), unmeasured, check)
}

/// [`per_token_reason`] with the eligible plan logins at or above
/// `--session-at` that the move passed over (issue #3538, [`no_plan_room`]).
pub fn per_token_near<T: std::fmt::Display>(
    to: &ProfileName,
    tier: u8,
    (earliest, near): (Option<i64>, &[ProfileName]),
    unmeasured: &[T],
    check: CheckNote,
) -> String {
    let gate = earliest.map_or_else(
        || "reset unknown".to_string(),
        |at| format!("earliest reset {} beyond overflow_wait", timestamp(at)),
    );
    let plan = format!("{}, {}", no_plan_room(near), not_measured(unmeasured));
    per_token_line(to, tier, &plan, &gate, check)
}

/// The plan part of the `per-token` and `overflow:` lines: no measured plan
/// login below 100%; or, issue #3538, below `--session-at` when the eligible
/// plan logins `near`, at or above it, had room, which it names.
pub fn no_plan_room(near: &[ProfileName]) -> String {
    if near.is_empty() {
        return "no measured plan login below 100%".to_string();
    }
    let names: Vec<&str> = near.iter().map(ProfileName::as_str).collect();
    let names = names.join(", ");
    format!("no measured plan login below --session-at ({names} at or above it)")
}

/// Why a move off the API key onto per-token profile `to` was allowed. It
/// passes no wait gate: credits cost less, so the move is made at once. It
/// says nothing of plan room: a plan login may have room and still be
/// refused as a target, for example with a session on it.
pub fn per_token_off_key(to: &ProfileName, tier: u8, check: CheckNote) -> String {
    let plan = "no plan login took the move";
    per_token_line(
        to,
        tier,
        plan,
        "leaving the API key, credits cost less",
        check,
    )
}

fn per_token_line(to: &ProfileName, tier: u8, plan: &str, gate: &str, check: CheckNote) -> String {
    let check = match check {
        CheckNote::Key(detail) => format!("login check passed ({detail})"),
        CheckNote::Credit => "probe ok, no spend limit".to_string(),
        CheckNote::Marked => "not probed".to_string(),
    };
    format!("per-token {to}: {plan}; {gate}; marked overflow tier {tier}; {check}")
}

/// After an `overflow-in` swap onto API-key profile `to` (issue #1700).
pub fn onto_platform(to: &ProfileName) -> String {
    format!("moved ~/.claude onto API key profile {to} (billed per token)")
}

/// The login check refused a swap onto API-key profile `name`.
pub fn key_check_refused(name: &ProfileName, reason: &str) -> String {
    format!("key_check_refused {name}: {reason}")
}

/// The ALERT for a key in the `$HOME` files while a plan login is live.
/// `setting` is `key_check`'s fixed detail, never a value.
pub fn alert_home_key(setting: &str) -> String {
    format!(
        "ALERT: home_key ({setting}): {}",
        super::key_check::HOME_KEY_EFFECT
    )
}

/// The ALERT written with [`key_check_refused`], once per profile.
pub fn alert_key_check(name: &ProfileName, reason: &str) -> String {
    format!("ALERT: API key profile {name} failed its login check ({reason}); not moving onto it")
}

/// `--dry-run` in place of `would swap` when the login check fails.
pub fn would_refuse(name: &ProfileName, reason: &str) -> String {
    format!("would_refuse {name}: {reason}")
}

/// An API-key profile that `overflow=` does not mark (issue #1804).
pub fn platform_not_marked(name: &ProfileName) -> String {
    format!(
        "skip: API-key profile {name} is not marked; it is never used. \
         To allow per-token billing, run: amplihack profile overflow add {name}"
    )
}

/// A marked API-key profile that another marked one comes before by name.
pub fn platform_not_used(name: &ProfileName) -> String {
    format!("skip: API-key profile {name} is marked but not used; another comes first by name")
}

/// The marked API-key profile's kind came from detection. The mark may have
/// been made for a credit account, and on a key it allows per-token billing.
pub fn detected_mark(name: &ProfileName) -> String {
    format!(
        "warning: {name} is marked in overflow= and detected as an API-key profile; \
         that mark allows per-token billing on the API key, at tier 10, with no spend \
         limit. If you did not mean that, run: amplihack profile overflow remove {name}"
    )
}

/// The API key would have been used, but `unknown` plan logins may have
/// room: skipped as busy or failed their probe. `live` is the login in
/// `~/.claude`.
pub fn alert_key_held(live: &str, unknown: &[ProfileName]) -> String {
    key_held_line(&format!("live={live}"), unknown)
}

/// [`alert_key_held`] for auto-switch, which held the key back for the
/// session whose account is `session`. That account is not the login in
/// `~/.claude`, so the line says `session=`, never `live=`.
pub fn alert_key_held_session(session: &str, unknown: &[ProfileName]) -> String {
    key_held_line(&format!("session={session}"), unknown)
}

fn key_held_line(whose: &str, unknown: &[ProfileName]) -> String {
    let names: Vec<&str> = unknown.iter().map(ProfileName::as_str).collect();
    format!(
        "ALERT: API key not used {whose}: no measured plan login has room, \
         but these were not measured and may have: {}",
        names.join(", ")
    )
}

/// The ALERT for a marked overflow profile that stays unused while these plan
/// logins hold it, each with its reason.
pub fn alert_overflow_held(live: &str, held: &[(ProfileName, Hold)]) -> String {
    let each: Vec<String> = held
        .iter()
        .map(|(name, why)| {
            let why = match why {
                Hold::Target => "usable target now",
                Hold::AboveCeiling => "weekly room above the ceiling",
                Hold::ResetsInWait => "regains capacity within the overflow wait",
                Hold::NotMeasured => "not measured",
            };
            format!("{name} ({why})")
        })
        .collect();
    format!(
        "ALERT: overflow marked but held live={live}: no overflow move while these plan logins \
         hold it: {}",
        each.join(", ")
    )
}

/// `<time>` for a known reset, else `unknown`.
fn reset(at: Option<i64>) -> String {
    at.map_or_else(|| "unknown".to_string(), timestamp)
}

/// After an `overflow-in` swap onto `to`.
#[cfg(test)]
pub fn onto_overflow(to: &ProfileName, next_reset: Option<i64>) -> String {
    onto_overflow_near(to, (next_reset, &[], &[]))
}

/// After an `overflow-in` swap onto `to`, naming the plan logins of `names`.
pub fn onto_overflow_near(to: &ProfileName, (at, near, unknown): PlanNames<'_>) -> String {
    let plan = no_plan_room(near);
    let unread = unread_names(unknown);
    format!(
        "overflow: on {to}; {plan}, next plan reset {}{unread}",
        reset(at)
    )
}

/// After a swap off overflow profile `from` onto plan profile `to`.
pub fn off_overflow(from: &ProfileName, to: &ProfileName) -> String {
    format!("overflow: off {from}; back on plan profile {to}")
}

/// Issue #3515: a hand-off file that could not be read as one, removed
/// unread so that it never stops a cycle.
pub const HANDOFF_REMOVED: &str = "skip: an unreadable limit hand-off was removed";

/// Issue #3515: model limit records handed on and applied to the ledger
/// that could not be saved. The files are kept, so the next cycle applies
/// them again.
pub const HANDOFF_NOT_SAVED: &str =
    "skip: handed-on model limits kept for the next cycle (ledger not written)";

/// Issue #3997: a limit a step, the stop hook, `profile note-limit` or an
/// API-key error met on `name`, handed to the next rotate cycle. `kind` is a
/// limit kind token, shown only by its fixed label.
pub fn limit_noted(name: &ProfileName, kind: &str) -> String {
    format!(
        "ALERT: login {name} hit its {}; handed to the next rotate cycle",
        kind_label(kind)
    )
}

/// Issue #3997: a limit met on `name` that could not be handed to the
/// rotator, and why. `why` comes from a closed set of fixed strings; no text
/// from the limit message, and no path, ever reaches it.
pub fn limit_not_noted(name: &ProfileName, kind: &str, why: &str) -> String {
    format!(
        "ALERT: login {name} {} not handed to the rotator ({why})",
        kind_label(kind)
    )
}

/// Issues #1700 and #3997: an API-key error `kind` a step met when no
/// API-key profile could be named, so nothing was handed on.
pub fn key_limit_unattributed(kind: &str) -> String {
    format!(
        "ALERT: {} not handed to the rotator (API-key profile unknown)",
        kind_label(kind)
    )
}

/// Issue #3997: the cycle read a limit event on `name`: the login has no
/// room for this cycle only.
pub fn limit_event(name: &ProfileName, kind: &str) -> String {
    format!(
        "limit: login {name} hit its {}; no room this cycle",
        kind_label(kind)
    )
}

/// Issue #3997: the cycle read `n` limit events and stopped before its
/// decision; the hand-offs are kept for the next cycle that decides.
pub fn limit_events_kept(n: usize) -> String {
    let what = if n == 1 {
        "limit hand-off"
    } else {
        "limit hand-offs"
    };
    format!("skip: {n} {what} kept for the next cycle; this cycle stopped before deciding")
}

/// Issue #3997: this cycle's reading of the API-key profile `name` shows the
/// spend limit: it has no room for this cycle only.
pub fn key_spend_limit(name: &ProfileName) -> String {
    format!(
        "limit: API-key profile {name} hit its {}; no room this cycle",
        kind_label(SPEND_LIMIT)
    )
}

/// Issue #3537: a limit a step met on a credit login that is not live. No
/// event is handed on: the login's own probe decides whether it can serve.
pub fn limit_on_credit_login(name: &ProfileName, kind: &str) -> String {
    format!(
        "note: login {name} {} not counted (credit login; its own probe decides)",
        kind_label(kind)
    )
}

/// Issues #3537 and #3706: the lines about a limit a step met on one model.
#[path = "model_limit_msg.rs"]
mod model_limit_msg;
pub use model_limit_msg::*;

/// Issue #3538: the end of a `per-token` or hold line naming the plan logins
/// whose probe failed and that a stored reading counted full; empty when
/// there are none.
pub fn counted_full<'a>(names: impl IntoIterator<Item = &'a ProfileName>) -> String {
    let names: Vec<&str> = names.into_iter().map(ProfileName::as_str).collect();
    if names.is_empty() {
        return String::new();
    }
    format!("; counted full from a stored reading: {}", names.join(", "))
}

/// Issue #3736: the end of an ALERT line naming the plan logins the
/// plan-room guard held back: at or above `--session-at` with more session
/// use than the live login, which can still run. Empty when there are none.
pub fn session_line_held(names: &[ProfileName]) -> String {
    if names.is_empty() {
        return String::new();
    }
    let names: Vec<&str> = names.iter().map(ProfileName::as_str).collect();
    format!(
        "; held back by --session-at (more session use than the live login): {}",
        names.join(", ")
    )
}
