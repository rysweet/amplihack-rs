//! Issues #3641 and #3643: settings a recipe step passes to a Claude Code
//! session through two environment variables.
//!
//! - `AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL` (`5m` or `1h`) becomes
//!   `CLAUDE_CODE_PROMPT_CACHE_TTL` in the Claude Code child.
//! - `AMPLIHACK_CLAUDE_SKILL_LISTING=compact` adds the two skill-listing
//!   settings to the launch's own `--settings` file (see `hook_settings`).
//!
//! The operator switch `AMPLIHACK_CLAUDE_STEP_SETTINGS` decides whether the
//! launcher acts on either variable. `1` turns it on; `0`, an empty value or
//! no variable leaves it off. With the switch off the launcher reads neither
//! variable and changes nothing, for every program.
//!
//! A value the launcher does not accept never stops a launch: these settings
//! change cost, not correctness. A Claude Code launch reports each such
//! variable once on stderr, by name and never with its value, and treats it
//! as unset. The other variable still applies when its value is accepted. A
//! switch value that is not accepted counts as off.
//!
//! With the switch on, any other program, including `claude` resolving to a
//! RustyClawd binary, has both variables removed from its environment and
//! receives nothing. For those programs the switch is on only when it is
//! exactly `1`, and nothing is reported.
//!
//! The parent environment is never changed. Every change is made on the
//! child command, after the launch environment is applied.

use std::ffi::OsStr;
use std::process::Command;

/// The operator switch.
pub(crate) const SWITCH_ENV: &str = "AMPLIHACK_CLAUDE_STEP_SETTINGS";
/// The prompt-cache lifetime a step asks for.
pub(crate) const PROMPT_CACHE_TTL_ENV: &str = "AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL";
/// The skill-listing size a step asks for.
pub(crate) const SKILL_LISTING_ENV: &str = "AMPLIHACK_CLAUDE_SKILL_LISTING";
/// Claude Code's own setting for the main thread's prompt-cache lifetime.
pub(crate) const CLAUDE_PROMPT_CACHE_TTL_ENV: &str = "CLAUDE_CODE_PROMPT_CACHE_TTL";

const PROMPT_CACHE_TTLS: [&str; 2] = ["5m", "1h"];
const COMPACT: &str = "compact";

/// What one launch does with the step settings.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct StepSettings {
    /// The switch is on: both inputs are removed from the child.
    active: bool,
    /// The value for `CLAUDE_CODE_PROMPT_CACHE_TTL`, for Claude Code only.
    prompt_cache_ttl: Option<&'static str>,
    /// The launch's own `--settings` file carries the skill-listing keys.
    compact_skill_listing: bool,
}

impl StepSettings {
    /// Reads the switch and, when it is on, both inputs from this process.
    /// Each variable whose value is not accepted is reported once on stderr
    /// through the launch notice route, and counts as unset.
    pub(super) fn from_env(claude_code: bool) -> Self {
        let (settings, rejected) = resolve(claude_code, &|name| std::env::var_os(name));
        for (name, accepted) in rejected {
            super::hook_settings::append_launch_notice(&format!(
                "amplihack: {name} accepts {accepted}; the value given is not accepted, \
                 so the launch goes on as if it were unset"
            ));
        }
        settings
    }

    /// Whether the launch's `--settings` file should carry the skill-listing
    /// keys.
    pub(super) fn compact_skill_listing(&self) -> bool {
        self.compact_skill_listing
    }

    /// Applies the decision to the child command. Call it as the last change
    /// to the child's environment, so nothing applied later undoes it.
    pub(super) fn apply(&self, command: &mut Command) {
        if !self.active {
            return;
        }
        // Exact names: `AMPLIHACK_CLAUDE_BINARY_PATH` and the profile
        // variables share the prefix and must reach the child.
        command.env_remove(PROMPT_CACHE_TTL_ENV);
        command.env_remove(SKILL_LISTING_ENV);
        if let Some(ttl) = self.prompt_cache_ttl {
            command.env(CLAUDE_PROMPT_CACHE_TTL_ENV, ttl);
        }
    }
}

/// Whether this launch runs Claude Code: the `claude` program, unless the
/// binary name or the executable's file name is a RustyClawd name.
pub(super) fn is_claude_code(binary_name: &str, executable: &std::path::Path) -> bool {
    binary_name == "claude" && !super::contract_file::is_rustyclawd(binary_name, executable)
}

/// A variable whose value was not accepted, and the values it accepts.
type Rejected = (&'static str, &'static str);

/// The decision, with the environment read through `var`, and each variable
/// whose value was not accepted.
fn resolve(
    claude_code: bool,
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> (StepSettings, Vec<Rejected>) {
    let mut rejected = Vec::new();
    let on = switch_on(var(SWITCH_ENV).as_deref()).unwrap_or_else(|| {
        // Only a Claude Code launch reports it. Another program never gets
        // either setting, so a bad switch value costs it nothing.
        if claude_code {
            rejected.push((SWITCH_ENV, "1 (on), or 0 or empty (off)"));
        }
        false
    });
    if !on {
        return (StepSettings::default(), rejected);
    }
    if !claude_code {
        let settings = StepSettings {
            active: true,
            ..StepSettings::default()
        };
        return (settings, rejected);
    }
    let prompt_cache_ttl = accepted(
        PROMPT_CACHE_TTL_ENV,
        var(PROMPT_CACHE_TTL_ENV).as_deref(),
        (&PROMPT_CACHE_TTLS, "5m, 1h or an empty value"),
        &mut rejected,
    );
    let compact_skill_listing = accepted(
        SKILL_LISTING_ENV,
        var(SKILL_LISTING_ENV).as_deref(),
        (&[COMPACT], "compact or an empty value"),
        &mut rejected,
    )
    .is_some();
    let settings = StepSettings {
        active: true,
        prompt_cache_ttl,
        compact_skill_listing,
    };
    (settings, rejected)
}

/// `Some(true)` for `1`; `Some(false)` for `0`, an empty value or no
/// variable; `None` for any other value. Issue #3642: the run-prompt mark
/// (`claude_run_prompt`) reads the same switch through this function.
pub(super) fn switch_on(value: Option<&OsStr>) -> Option<bool> {
    match value.map(OsStr::to_str) {
        None | Some(Some("0" | "")) => Some(false),
        Some(Some("1")) => Some(true),
        Some(_) => None,
    }
}

/// The accepted value `value` holds, or `None` when it is unset, empty or
/// not accepted. A value that is not accepted adds `name`, with `described`
/// as the values it accepts, to `rejected`.
fn accepted(
    name: &'static str,
    value: Option<&OsStr>,
    (allowed, described): (&[&'static str], &'static str),
    rejected: &mut Vec<Rejected>,
) -> Option<&'static str> {
    let value = value.filter(|value| !value.is_empty())?;
    let found = value
        .to_str()
        .and_then(|text| allowed.iter().copied().find(|allowed| *allowed == text));
    if found.is_none() {
        rejected.push((name, described));
    }
    found
}
