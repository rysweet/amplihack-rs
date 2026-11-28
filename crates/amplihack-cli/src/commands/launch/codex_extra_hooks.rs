//! Add caller command hooks to the Codex session-flags layer.
//! Codex discovers the other hooks from their original layers in order.

use super::codex_hook_config::{
    CommandMatch, HookConfig, command_match, commands_in, uses_matcher,
};
use super::hook_settings::{ExtraHooks, report_omissions};
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;
use toml_edit::{Array, InlineTable, Value as TomlValue};

type Version = (u32, u32, u32);

// Codex 0.140 ignores inline hooks. 0.141 loads them from the session flags.
const INLINE_HOOKS: Version = (0, 141, 0);
const HOOK_TRUST_FLAG: Version = (0, 131, 0);

fn event_supported(event: &str, version: Version) -> bool {
    match event {
        "PreToolUse" | "PermissionRequest" | "PostToolUse" | "PreCompact" | "PostCompact"
        | "SessionStart" | "UserPromptSubmit" | "Stop" | "SubagentStart" | "SubagentStop" => {
            version >= INLINE_HOOKS
        }
        "SessionEnd" => version >= (0, 145, 0),
        _ => false,
    }
}

pub(super) struct LaunchHooks<'a> {
    index: usize,
    overrides: Vec<(&'a str, String)>,
    omitted_events: Vec<&'a str>,
    disabled: Option<&'static str>,
    omit_trust_flag: bool,
    argument_limit_exceeded: bool,
}

pub(super) fn prepare<'a>(
    extra: &'a ExtraHooks,
    version: Option<&str>,
    args: &[String],
    execution_dir: &Path,
    local_home: Option<&str>,
) -> LaunchHooks<'a> {
    let exec = super::codex_agent_step::exec_subcommand_index(args);
    let mut index = exec.map_or(0, |index| index + 1);
    let version = version.and_then(super::contract_file::parse_claude_version);
    let omit_trust_flag =
        local_home.is_none() && version.is_some_and(|version| version < HOOK_TRUST_FLAG);
    let version = version.unwrap_or_default();
    let disabled = if exec.is_none() {
        Some("per-launch hooks are supported for Codex exec")
    } else if version < INLINE_HOOKS {
        Some("per-launch configuration unavailable for this Codex version")
    } else {
        None
    };
    let config = (disabled.is_none()
        && extra
            .events_with_handlers()
            .any(|event| event_supported(event, version)))
    .then(|| HookConfig::read(args, execution_dir, local_home));
    let disabled = disabled.or_else(|| config.as_ref().and_then(|config| config.disabled));
    // Codex replaces arrays within the session flags layer. Start with the
    // effective caller array and put the combined override after the caller's
    // hooks flags, including an assignment to the entire hooks table.
    let caller_hooks: Vec<_> = super::codex_agent_step::config_overrides(args)
        .filter_map(|(end, pair)| {
            let (key, value) = pair.split_once('=')?;
            let key = key.trim();
            if key != "hooks" && !key.starts_with("hooks.") {
                return None;
            }
            index = index.max(end);
            Some((key, value.trim().parse::<TomlValue>().ok()))
        })
        .collect();
    let mut overrides = Vec::new();
    let mut omitted_events = Vec::new();
    let mut argument_limit_exceeded = false;
    let argument_limit = single_argument_limit();
    for event in extra.events_with_handlers() {
        if disabled.is_some() || !event_supported(event, version) {
            omitted_events.push(event);
            continue;
        }
        let config = config.as_ref().expect("configured for supported events");
        let Ok(mut converted) = caller_event(&caller_hooks, event) else {
            omitted_events.push(event);
            continue;
        };
        let caller_len = converted.len();
        let mut seen = caller_commands(&converted, config, event);
        if let Some(existing) = config.commands.get(event) {
            seen.extend(existing.iter().cloned());
        }
        let mut omitted = false;
        for group in extra.events()[event]
            .as_array()
            .expect("validated matcher groups")
        {
            let enabled = |handler| config.session_handler_enabled(event, converted.len(), handler);
            if let Some(group) = convert_group(event, group, &mut seen, &mut omitted, enabled) {
                converted.push(group);
            }
        }
        if converted.len() > caller_len {
            let argument = format!("hooks.{event}={converted}");
            if argument.len() < argument_limit {
                overrides.push((event, argument));
            } else {
                argument_limit_exceeded = true;
                omitted = true;
            }
        }
        if omitted {
            omitted_events.push(event);
        }
    }
    LaunchHooks {
        index,
        overrides,
        omitted_events,
        disabled,
        omit_trust_flag,
        argument_limit_exceeded,
    }
}

fn single_argument_limit() -> usize {
    #[cfg(target_os = "linux")]
    {
        // Linux MAX_ARG_STRLEN is 32 pages, including the terminating NUL.
        // SAFETY: sysconf only reads the current page size.
        let page_size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        if page_size > 0 {
            return page_size as usize * 32;
        }
    }
    // Rely on the spawn error where no per-argument limit is known.
    usize::MAX
}

fn caller_event(overrides: &[(&str, Option<TomlValue>)], event: &str) -> Result<Array, ()> {
    for (key, value) in overrides.iter().rev() {
        if *key == "hooks" {
            let table = value
                .as_ref()
                .and_then(TomlValue::as_inline_table)
                .ok_or(())?;
            return match table.get(event) {
                Some(value) => value.as_array().cloned().ok_or(()),
                None => Ok(Array::new()),
            };
        }
        if let Some((_, path)) = key.split_once('.') {
            if path == event {
                return value
                    .as_ref()
                    .and_then(TomlValue::as_array)
                    .cloned()
                    .ok_or(());
            }
            if path.split_once('.').is_some_and(|(root, _)| root == event) {
                return Err(());
            }
        }
    }
    Ok(Array::new())
}

fn caller_commands(groups: &Array, config: &HookConfig, event: &str) -> HashSet<CommandMatch> {
    let Ok(settings) = format!("groups = {groups}").parse::<toml::Table>() else {
        return HashSet::new();
    };
    let Ok(settings) = serde_json::to_value(settings) else {
        return HashSet::new();
    };
    settings["groups"]
        .as_array()
        .map_or_else(HashSet::new, |groups| {
            commands_in(event, groups, |group, handler| {
                config.session_handler_enabled(event, group, handler)
            })
        })
}

impl LaunchHooks<'_> {
    pub(super) fn omit_trust_flag(&self) -> bool {
        self.omit_trust_flag && !self.omitted_events.is_empty()
    }

    pub(super) fn arguments(&self, args: &[String]) -> Option<Vec<String>> {
        if self.overrides.is_empty() {
            return None;
        }
        let mut args = args.to_vec();
        let overrides = self
            .overrides
            .iter()
            .flat_map(|(_, argument)| ["-c".into(), argument.clone()]);
        args.splice(self.index..self.index, overrides);
        Some(args)
    }

    pub(super) fn omit_overrides_after_spawn_limit(&mut self) {
        self.argument_limit_exceeded = true;
        for (event, _) in self.overrides.drain(..) {
            if !self.omitted_events.contains(&event) {
                self.omitted_events.push(event);
            }
        }
    }

    pub(super) fn report_omissions(self, step: &str) {
        let reason = if self.argument_limit_exceeded {
            "Codex launch argument limit exceeded or event or command registration unavailable"
        } else {
            self.disabled
                .unwrap_or("events or command registrations unavailable or disabled in Codex")
        };
        report_omissions("Codex", step, &self.omitted_events, reason);
    }
}

fn convert_group(
    event: &str,
    group: &Value,
    seen: &mut HashSet<CommandMatch>,
    omitted: &mut bool,
    enabled: impl Fn(usize) -> bool,
) -> Option<InlineTable> {
    let hooks = group["hooks"].as_array().expect("validated command array");
    if hooks.is_empty() {
        return None;
    }
    let Ok(matcher) = convert_matcher(event, group["matcher"].as_str()) else {
        *omitted = true;
        return None;
    };
    let mut handlers = Array::new();
    for handler in hooks {
        if let Some(converted) = convert_command(handler) {
            let command = handler["command"].as_str().expect("validated hook command");
            if enabled(handlers.len()) {
                if !seen.insert(command_match(matcher.as_deref(), command)) {
                    continue;
                }
            } else {
                // Codex applies disablement by group and handler index. Keep
                // the occupied slot without deduplicating later active hooks.
                *omitted = true;
            }
            handlers.push(converted);
        } else {
            *omitted = true;
        }
    }
    if handlers.is_empty() {
        return None;
    }
    let mut table = InlineTable::new();
    if let Some(matcher) = matcher {
        table.insert("matcher", matcher.into());
    }
    table.insert("hooks", handlers.into());
    Some(table)
}

fn convert_matcher(event: &str, matcher: Option<&str>) -> Result<Option<String>, ()> {
    let Some(matcher) = matcher.filter(|m| uses_matcher(event) && !matches!(*m, "" | "*")) else {
        return Ok(None);
    };
    // Codex only emits this reason for SessionEnd.
    const SESSION_END_REASON: &str = "other";
    let session_end = event == "SessionEnd";
    let name_byte = |ch: u8| ch.is_ascii_alphanumeric() || ch == b'_';
    if matcher
        .bytes()
        .all(|ch| name_byte(ch) || matches!(ch, b'-' | b' ' | b',' | b'|'))
    {
        let names: Vec<_> = matcher.split([',', '|']).map(str::trim).collect();
        if names.iter().any(|name| name.is_empty())
            || (session_end && !names.contains(&SESSION_END_REASON))
        {
            return Err(());
        }
        let alternatives = names.join("|");
        return if names.iter().all(|name| name.bytes().all(name_byte)) {
            Ok(Some(alternatives))
        } else {
            // Codex treats hyphens and spaces as regex syntax, so anchor
            // exact names containing either character.
            Ok(Some(format!("^(?:{alternatives})$")))
        };
    }

    // Claude uses JavaScript regexes. Admit the shared syntax for event
    // names, excluding constructs with different meanings (e.g. Unicode
    // shorthand classes, class set operations, and Rust inline flags).
    static SHARED_REGEX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?x) \A (?:
                \[\^?[A-Za-z0-9_]+(?:-[A-Za-z0-9_]+)*\] # literal class or ranges
              | \\[.\^$*+?()\[\]{}|\\/\-]             # escaped punctuation
              | [\x20-\x7E&&[^\[\]\\]]               # other printable syntax
            )+ \z",
        )
        .expect("shared hook matcher syntax")
    });
    if !SHARED_REGEX.is_match(matcher)
        || matcher
            .split("(?")
            .skip(1)
            .any(|tail| !tail.starts_with(':'))
    {
        return Err(());
    }
    let pattern = Regex::new(matcher).map_err(|_| ())?;
    if session_end && !pattern.is_match(SESSION_END_REASON) {
        return Err(());
    }
    Ok(Some(matcher.to_owned()))
}

fn convert_command(handler: &Value) -> Option<InlineTable> {
    let mut table = InlineTable::new();
    for (key, value) in handler.as_object().expect("validated hook command") {
        let value = match key.as_str() {
            "type" | "command" | "statusMessage" => value.as_str()?.into(),
            "timeout" => value.as_i64()?.into(),
            "async" => value.as_bool()?.into(),
            // Claude ignores once in settings files.
            "once" => continue,
            // A different shell, filter, or failure policy could run the
            // command under conditions the caller did not choose.
            _ => return None,
        };
        table.insert(key, value);
    }
    Some(table)
}
