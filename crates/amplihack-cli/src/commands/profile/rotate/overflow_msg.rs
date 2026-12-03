//! The rotate log lines for overflow profiles (issue #1606) and the
//! no-capacity ALERT (issue #1721). Re-exported
//! from `log::msg` with the other lines, and kept here to hold `log.rs`
//! within its line budget.

use super::log::timestamp;
use super::overflow::Hold;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};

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
    /// all it knows is that the profile has no active spend block.
    NoSpendBlock,
}

/// Why a move onto per-token profile `to` was allowed (issue #1804), written
/// before the swap line. `earliest` is the earliest plan reset, `None` when
/// no reading reports one, and `unmeasured` counts the plan logins it could
/// not see, so the line claims only what was checked. Everything here is
/// fixed text, a number or a time, so nothing from a profile file can reach
/// the log.
pub fn per_token_reason(
    to: &ProfileName,
    tier: u8,
    earliest: Option<i64>,
    unmeasured: usize,
    check: CheckNote,
) -> String {
    per_token_near(to, tier, (earliest, &[]), unmeasured, check)
}

/// [`per_token_reason`] with the eligible plan logins at or above
/// `--session-at` that the move passed over (issue #3538, [`no_plan_room`]).
pub fn per_token_near(
    to: &ProfileName,
    tier: u8,
    (earliest, near): (Option<i64>, &[ProfileName]),
    unmeasured: usize,
    check: CheckNote,
) -> String {
    let gate = earliest.map_or_else(
        || "reset unknown".to_string(),
        |at| format!("earliest reset {} beyond overflow_wait", timestamp(at)),
    );
    let plan = format!("{}, {unmeasured} not measured", no_plan_room(near));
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
        CheckNote::NoSpendBlock => "no spend block".to_string(),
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
    onto_overflow_near(to, (next_reset, &[]))
}

/// After an `overflow-in` swap onto `to`, naming the plan logins `near`
/// ([`no_plan_room`]).
pub fn onto_overflow_near(to: &ProfileName, (at, near): (Option<i64>, &[ProfileName])) -> String {
    let plan = no_plan_room(near);
    format!("overflow: on {to}; {plan}, next plan reset {}", reset(at))
}

/// A stay on overflow profile `live` that the previous cycle did not
/// record as on credits.
#[cfg(test)]
pub fn stay_on_overflow(live: &ProfileName, next_reset: Option<i64>) -> String {
    stay_on_overflow_near(live, (next_reset, &[]))
}

/// A stay on overflow profile `live` that the previous cycle did not record
/// as on credits, naming the plan logins `near` ([`no_plan_room`]).
pub fn stay_on_overflow_near(
    live: &ProfileName,
    (at, near): (Option<i64>, &[ProfileName]),
) -> String {
    let plan = no_plan_room(near);
    format!(
        "overflow: staying on {live}; {plan}, next plan reset {}",
        reset(at)
    )
}

/// After a swap off overflow profile `from` onto plan profile `to`.
pub fn off_overflow(from: &ProfileName, to: &ProfileName) -> String {
    format!("overflow: off {from}; back on plan profile {to}")
}

/// A spend block was recorded for overflow profile `name`.
pub fn alert_spend_limit(name: &ProfileName, until: i64) -> String {
    format!(
        "ALERT: overflow profile {name} hit its spend limit; blocked until {}",
        timestamp(until)
    )
}

/// Issue #3504: a block was recorded for live overflow profile `name`
/// because its session window is full, where Claude Code meets the login's
/// individual spend limit.
pub fn alert_session_full(name: &ProfileName, until: i64) -> String {
    format!(
        "ALERT: overflow profile {name} is at 100% of its session window; blocked until {}",
        timestamp(until)
    )
}

/// The spend-limit ALERT for an overflow profile that a `profile switch`
/// pin holds the live login on. The rotator will not move off it while
/// pinned, so the line says how to release it.
pub fn alert_spend_limit_pinned(name: &ProfileName, until: i64) -> String {
    format!(
        "ALERT: overflow profile {name} hit its spend limit; blocked until {}; \
         rotation is held on it by `profile switch`, so run \
         `amplihack profile switch --none` to move off it",
        timestamp(until)
    )
}

/// `profile switch` refuses an overflow profile with an active spend
/// block.
pub fn switch_spend_blocked(name: &ProfileName, until: i64) -> String {
    format!(
        "overflow profile {name} is blocked for its spend limit until {}; \
         clear the block with `amplihack profile overflow clear {name}` once \
         credits are added",
        timestamp(until)
    )
}

/// A spend limit on overflow profile `name` that could not be stored
/// as a block, and why. The cycle still leaves the profile alone.
pub fn spend_limit_not_blocked(name: &ProfileName, why: &str) -> String {
    format!("ALERT: overflow profile {name} hit its spend limit; not blocked ({why})")
}

/// A block a failed agent step recorded for the login it ran under (issues
/// #2890, #2911). It says `login`, not `overflow profile`: the login is
/// usually a plan login, which the rotator's own probe cannot see a spend
/// limit on. `until` is the reset the message stated, and `kind` names the
/// limit in the harness's own vocabulary, through
/// [`LimitKind::noun`][crate::commands::recipe::run::limit_patterns::LimitKind::noun],
/// a closed set of fixed words. For [`LimitKind::Spend`] the line is the
/// one 1.2.193 wrote, byte for byte.
pub fn alert_step_limit_block(name: &ProfileName, kind: LimitKind, until: i64) -> String {
    format!(
        "ALERT: login {name} hit its {}; blocked until {}",
        kind.noun(),
        timestamp(until)
    )
}

/// A step's limit that could not be stored as a block, and why. `why` comes
/// from a closed set of fixed strings in `step_block`; no text from the
/// limit message, and no path, ever reaches it. The step plans its wait
/// either way.
pub fn step_limit_block_not_written(name: &ProfileName, kind: LimitKind, why: &str) -> String {
    format!("ALERT: login {name} {} not blocked ({why})", kind.noun())
}

/// Issue #3515: on the step's own stderr only, a limit it could not store
/// because the rotator held the lock, handed to the rotator to apply.
pub fn step_limit_block_handed_on(name: &ProfileName, kind: LimitKind) -> String {
    format!(
        "amplihack: login {name} {} handed to the rotator (rotator busy)",
        kind.noun()
    )
}

/// Issue #3515: the rotator applied a block a step handed on. Logged once,
/// when the block is inserted.
pub fn alert_handed_on_limit_block(name: &ProfileName, kind: LimitKind, until: i64) -> String {
    format!(
        "ALERT: login {name} hit its {}; blocked until {} (handed on by a step)",
        kind.noun(),
        timestamp(until)
    )
}

/// Issue #3515: a hand-off file that could not be read as one, removed
/// unread so that it never stops a cycle.
pub const HANDOFF_REMOVED: &str = "skip: an unreadable limit hand-off was removed";

/// Issue #3515: hand-offs applied to the ledger that could not be saved.
/// The files are kept, so the next cycle applies them again.
pub const HANDOFF_NOT_SAVED: &str =
    "skip: handed-on limit blocks kept for the next cycle (ledger not written)";

/// Issue #3505: a reading taken after a step's session or week block was
/// written shows that the window it was written for has reset, so the cycle
/// ended the block. `limit` is the stored kind, shown only by its fixed label
/// (`spend_blocks::kind_label`).
pub fn block_window_reset(name: &ProfileName, limit: &str) -> String {
    format!(
        "unblock: {name} {} block ended; a later reading shows its window has reset",
        super::spend_blocks::kind_label(limit)
    )
}

/// Issue #3277: a spend or credit block a step wrote on a credit login ended,
/// because a reading of that login taken after the block was written shows
/// room in both its session and its week.
pub fn block_contradicted(name: &ProfileName) -> String {
    format!("unblock: block on {name} ended; a later reading of it shows room")
}

/// Issue #3537: a step's block on a plan login ended, because a reading of
/// that login taken after the block was written shows both its windows below
/// 100%.
pub fn block_room_seen(name: &ProfileName) -> String {
    format!(
        "unblock: step block on plan login {name} ended; a later reading shows both windows below 100%"
    )
}

/// Issue #3568: a step's block on a credit login ended, because a call on
/// that login was accepted.
pub fn block_call_accepted(name: &ProfileName) -> String {
    format!("unblock: block on credit login {name} ended; a call on it was accepted")
}

/// Issue #3537: a limit a step met on a credit login that is not live. No
/// block is written: the login's own probe decides whether it can serve.
pub fn step_limit_on_credit_login(name: &ProfileName, kind: LimitKind) -> String {
    format!(
        "note: login {name} {} not blocked (credit login; its own probe decides)",
        kind.noun()
    )
}

/// Issue #3537: a limit a step met on one model, such as the Fable limit.
/// No block is written: the login can still serve every other model.
pub fn step_model_limit(name: &ProfileName, model: LimitModel) -> String {
    format!(
        "note: login {name} {} limit not blocked (one model's limit)",
        model.noun()
    )
}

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

/// Credit logins excluded because a session is using their configuration.
pub fn credit_sessions(snap: &super::observe::Snap) -> String {
    snap.overflow
        .iter()
        .filter(|e| e.tier != crate::commands::profile::overflow::PLATFORM_TIER)
        .filter(|e| {
            snap.skips
                .iter()
                .any(|(name, why)| name == &e.name && *why == super::identify::Skip::SessionRunning)
        })
        .map(|e| e.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}
