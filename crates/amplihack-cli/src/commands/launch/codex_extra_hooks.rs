//! Add caller command hooks to the Codex session-flags layer.
//! Codex discovers the other hooks from their original layers in order.

use super::codex_hook_config::{CommandMatch, HookConfig, command_match, commands_in};
use super::hook_settings::{ExtraHooks, report_omissions};
use serde_json::Value;
use std::collections::HashSet;
use std::path::Path;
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
    overrides: Vec<String>,
    omitted_events: Vec<&'a str>,
    disabled: Option<&'static str>,
    omit_trust_flag: bool,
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
            if let Some(group) = convert_group(group, &mut seen, &mut omitted, enabled) {
                converted.push(group);
            }
        }
        if converted.len() > caller_len {
            overrides.extend(["-c".into(), format!("hooks.{event}={converted}")]);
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
    }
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
            commands_in(groups, |group, handler| {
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
        args.splice(self.index..self.index, self.overrides.iter().cloned());
        Some(args)
    }

    pub(super) fn report_omissions(self, step: &str) {
        let reason = self
            .disabled
            .unwrap_or("events or command registrations unavailable or disabled in Codex");
        report_omissions("Codex", step, &self.omitted_events, reason);
    }
}

fn convert_group(
    group: &Value,
    seen: &mut HashSet<CommandMatch>,
    omitted: &mut bool,
    enabled: impl Fn(usize) -> bool,
) -> Option<InlineTable> {
    let mut handlers = Array::new();
    let matcher = group["matcher"].as_str();
    for handler in group["hooks"].as_array().expect("validated command array") {
        if let Some(converted) = convert_command(handler) {
            let command = handler["command"].as_str().expect("validated hook command");
            let key = command_match(matcher, command);
            if seen.contains(&key) {
                continue;
            }
            if !enabled(handlers.len()) {
                *omitted = true;
                continue;
            }
            seen.insert(key);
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
