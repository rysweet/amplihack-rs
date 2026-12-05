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
//! With the switch on, a Claude Code launch validates both variables and
//! stops before the child starts when one holds a value it does not accept.
//! Any other program, including `claude` resolving to a RustyClawd binary,
//! has both variables removed from its environment and receives nothing.
//! For a program other than Claude Code the switch counts as on only when it
//! is exactly `1`, so a bad switch value never stops a Codex or Copilot step.
//!
//! The parent environment is never changed. Every change is made on the
//! child command, after the launch environment is applied.

use anyhow::{Result, bail};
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
    pub(super) fn from_env(claude_code: bool) -> Result<Self> {
        resolve(claude_code, &|name| std::env::var_os(name))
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

/// The decision, with the environment read through `var`.
fn resolve(
    claude_code: bool,
    var: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<StepSettings> {
    let switch = var(SWITCH_ENV);
    let on = if claude_code {
        switch_on(switch.as_deref())?
    } else {
        switch.as_deref() == Some(OsStr::new("1"))
    };
    if !on {
        return Ok(StepSettings::default());
    }
    if !claude_code {
        return Ok(StepSettings {
            active: true,
            ..StepSettings::default()
        });
    }
    let prompt_cache_ttl = accepted(
        PROMPT_CACHE_TTL_ENV,
        var(PROMPT_CACHE_TTL_ENV).as_deref(),
        &PROMPT_CACHE_TTLS,
    )?;
    let compact_skill_listing = accepted(
        SKILL_LISTING_ENV,
        var(SKILL_LISTING_ENV).as_deref(),
        &[COMPACT],
    )?
    .is_some();
    Ok(StepSettings {
        active: true,
        prompt_cache_ttl,
        compact_skill_listing,
    })
}

/// `1` is on; `0`, an empty value or no variable is off. Anything else
/// stops the launch. The value is never repeated in the error.
fn switch_on(value: Option<&OsStr>) -> Result<bool> {
    match value.map(OsStr::to_str) {
        None => Ok(false),
        Some(Some("1")) => Ok(true),
        Some(Some("0" | "")) => Ok(false),
        Some(_) => bail!("{SWITCH_ENV} must be 1 (on), or 0 or empty (off)"),
    }
}

/// The accepted value `value` holds, `None` when it is unset or empty, or an
/// error naming `name` and the accepted values, never the value given.
fn accepted(
    name: &str,
    value: Option<&OsStr>,
    allowed: &[&'static str],
) -> Result<Option<&'static str>> {
    let Some(value) = value.filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    match value
        .to_str()
        .and_then(|text| allowed.iter().find(|allowed| **allowed == text))
    {
        Some(found) => Ok(Some(found)),
        None => bail!(
            "{name} must be {} or empty when {SWITCH_ENV}=1",
            allowed.join(" or ")
        ),
    }
}
