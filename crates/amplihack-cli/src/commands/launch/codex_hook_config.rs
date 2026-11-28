//! The Codex exec configuration relevant to extra launch hooks.

#[path = "codex_plugin_hook_sources.rs"]
mod plugin_sources;

use super::codex_agent_step::{config_overrides, has_option, option_value};
use super::codex_hook_check::{codex_home, read_small};
use amplihack_utils::user_config::files::{git_root, same_file};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use toml::{Table, Value as TomlValue};

pub(super) struct HookConfig {
    pub disabled: Option<&'static str>,
    pub commands: HashMap<String, HashSet<CommandMatch>>,
    disabled_handlers: HashSet<String>,
}

/// Codex command handlers have no separate argument vector or input filter.
pub(super) type CommandMatch = (Option<String>, String);

const HOOKS_DISABLED: &str = "hooks are disabled in Codex configuration";
const MANAGED_HOOKS_ONLY: &str = "Codex configuration permits only managed hooks";
#[cfg(windows)]
const SESSION_FLAGS_PATH: &str = r"C:\<session-flags>\config.toml";
#[cfg(not(windows))]
const SESSION_FLAGS_PATH: &str = "/<session-flags>/config.toml";

struct HookSource {
    key: String,
    managed: bool,
    events: Value,
}

impl HookConfig {
    pub fn read(args: &[String], execution_dir: &Path, home_override: Option<&str>) -> Self {
        let cwd = option_value(args, &["--cd", "-C"]).map_or_else(
            || execution_dir.to_path_buf(),
            |path| execution_dir.join(path),
        );
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        let home = home_override
            .map(PathBuf::from)
            .or_else(codex_home)
            .map(|home| {
                let home = execution_dir.join(home);
                home.canonicalize().unwrap_or(home)
            });
        let profile = option_value(args, &["--profile", "-p"]);
        let ignore_user = has_option(args, "--ignore-user-config", None);
        Self::read_files(
            args,
            &cwd,
            home.as_deref(),
            profile,
            ignore_user,
            system_dir().as_deref(),
        )
    }

    /// Read the exec configuration layers in Codex precedence order.
    /// Hook declarations are additive across active sources.
    fn read_files(
        args: &[String],
        cwd: &Path,
        home: Option<&Path>,
        profile: Option<&str>,
        ignore_user: bool,
        system: Option<&Path>,
    ) -> Self {
        let mut layers = Vec::new();
        let mut sources = Vec::new();
        let mut disabled_handlers = HashSet::new();
        if let Some(system) = system {
            let path = system.join("config.toml");
            let config = read_table(&path);
            add_inline(&mut sources, &path, true, &config);
            layers.push(config);
            add_json(&mut sources, &system.join("hooks.json"), true);
        }
        if let Some(home) = home {
            // --ignore-user-config leaves the user hook directory active in Codex.
            add_json(&mut sources, &home.join("hooks.json"), false);
            if !ignore_user {
                let profile_path = profile
                    .filter(|name| valid_profile_name(name))
                    .map(|name| home.join(format!("{name}.config.toml")));
                for path in std::iter::once(home.join("config.toml")).chain(profile_path) {
                    let config = read_table(&path);
                    update_disabled_handlers(&mut disabled_handlers, &config);
                    add_inline(&mut sources, &path, false, &config);
                    layers.push(config);
                }
            }
        }

        let flags = session_flags(args);
        update_disabled_handlers(&mut disabled_handlers, &flags);
        let mut discovery = merge_layers(layers.iter().chain([&flags]));
        let managed = system.map(|dir| {
            let path = dir.join("managed_config.toml");
            let config = read_table(&path);
            add_inline(&mut sources, &path, true, &config);
            config
        });
        if let Some(managed) = &managed {
            merge(&mut discovery, managed);
        }
        let markers = discovery
            .get("project_root_markers")
            .and_then(TomlValue::as_array);
        let checkout = git_root(cwd);
        let repo = checkout.as_deref().and_then(main_checkout);
        let root = markers
            .map(|markers| {
                cwd.ancestors().find(|dir| {
                    markers.iter().filter_map(TomlValue::as_str).any(|m| {
                        if m == ".git" {
                            Some(*dir) == checkout.as_deref()
                        } else {
                            dir.join(m).exists()
                        }
                    })
                })
            })
            .unwrap_or(checkout.as_deref())
            .unwrap_or(cwd);
        let projects = discovery.get("projects").and_then(TomlValue::as_table);
        let dirs: Vec<_> = cwd.ancestors().take_while(|dir| *dir != root).collect();
        for dir in std::iter::once(root).chain(dirs.into_iter().rev()) {
            let trusted = projects.and_then(|projects| {
                [Some(dir), Some(root), repo.as_deref()]
                    .into_iter()
                    .flatten()
                    .find_map(|path| projects.get(path.to_str()?)?.get("trust_level")?.as_str())
            }) == Some("trusted");
            let config_dir = dir.join(".codex");
            if !trusted || home.is_some_and(|home| same_file(home, &config_dir)) {
                continue;
            }
            let config_path = config_dir.join("config.toml");
            let mut config = read_table(&config_path);
            let hooks_dir = checkout
                .as_deref()
                .zip(repo.as_deref())
                .filter(|(checkout, repo)| checkout != repo)
                .and_then(|(checkout, repo)| {
                    Some(repo.join(dir.strip_prefix(checkout).ok()?).join(".codex"))
                });
            let (hooks_dir, hooks_path) = if let Some(hooks_dir) = hooks_dir {
                // Codex reads both hook formats from the main checkout for a
                // linked worktree, and takes other settings from the worktree.
                let hooks_path = hooks_dir.join("config.toml");
                config.remove("hooks");
                if let Some(hooks) = read_table(&hooks_path).remove("hooks") {
                    config.insert("hooks".into(), hooks);
                }
                (hooks_dir, hooks_path)
            } else {
                (config_dir, config_path)
            };
            add_json(&mut sources, &hooks_dir.join("hooks.json"), false);
            add_inline(&mut sources, &hooks_path, false, &config);
            layers.push(config);
        }
        let effective = merge_layers(layers.iter().chain([&flags]).chain(&managed));
        // A legacy profile set by configuration can still supply features.
        let profile_features = effective
            .get("profile")
            .and_then(TomlValue::as_str)
            .and_then(|name| effective.get("profiles")?.get(name)?.get("features"));
        let requirements = system.map_or_else(Table::new, |dir| {
            let path = dir.join("requirements.toml");
            let requirements = read_table(&path);
            add_inline(&mut sources, &path, true, &requirements);
            requirements
        });
        let feature_enabled = |names: &[&str]| {
            [
                requirements.get("feature_requirements"),
                requirements.get("features"),
                profile_features,
                effective.get("features"),
            ]
            .into_iter()
            .flatten()
            .find_map(|features| names.iter().find_map(|name| features.get(name))?.as_bool())
            .unwrap_or(true)
        };
        let enabled = feature_enabled(&["hooks", "codex_hooks"]);
        let managed_only = requirements
            .get("allow_managed_hooks_only")
            .and_then(TomlValue::as_bool)
            == Some(true);

        let mut result = Self {
            disabled: if managed_only {
                Some(MANAGED_HOOKS_ONLY)
            } else if !enabled {
                Some(HOOKS_DISABLED)
            } else {
                None
            },
            commands: HashMap::new(),
            disabled_handlers,
        };
        if result.disabled.is_some() {
            return result;
        }
        if let Some(home) = home
            && feature_enabled(&["plugins"])
        {
            plugin_sources::append(home, &effective, &requirements, &mut sources);
        }
        // Session flag declarations are handled by the caller, which
        // preserves their positions when extending the event's array.
        for source in sources {
            if let Value::Object(events) = source.events {
                for (event, groups) in events {
                    if let Some(groups) = groups.as_array() {
                        let commands = commands_in(&event, groups, |group, handler| {
                            source.managed
                                || result.handler_enabled(&source.key, &event, group, handler)
                        });
                        result.commands.entry(event).or_default().extend(commands);
                    }
                }
            }
        }
        result
    }

    pub(super) fn session_handler_enabled(
        &self,
        event: &str,
        group: usize,
        handler: usize,
    ) -> bool {
        self.handler_enabled(SESSION_FLAGS_PATH, event, group, handler)
    }

    fn handler_enabled(&self, source: &str, event: &str, group: usize, handler: usize) -> bool {
        if self.disabled_handlers.is_empty() {
            return true;
        }
        let mut name = String::new();
        for (index, ch) in event.chars().enumerate() {
            if index != 0 && ch.is_ascii_uppercase() {
                name.push('_');
            }
            name.push(ch.to_ascii_lowercase());
        }
        !self
            .disabled_handlers
            .contains(&format!("{source}:{name}:{group}:{handler}"))
    }
}

pub(super) fn commands_in(
    event: &str,
    groups: &[Value],
    enabled: impl Fn(usize, usize) -> bool,
) -> HashSet<CommandMatch> {
    let mut commands = HashSet::new();
    for (group_index, group) in groups.iter().enumerate() {
        let matcher = uses_matcher(event)
            .then(|| group["matcher"].as_str())
            .flatten();
        for (handler_index, handler) in group["hooks"].as_array().into_iter().flatten().enumerate()
        {
            if handler["type"] == "command"
                && let Some(command) = configured_command(handler)
                && !command.trim().is_empty()
                && enabled(group_index, handler_index)
            {
                commands.insert(command_match(matcher, command));
            }
        }
    }
    commands
}

pub(super) fn uses_matcher(event: &str) -> bool {
    matches!(
        event,
        "PreToolUse"
            | "PostToolUse"
            | "PermissionRequest"
            | "PreCompact"
            | "PostCompact"
            | "SessionStart"
            | "SessionEnd"
            | "SubagentStart"
            | "SubagentStop"
    )
}

fn configured_command(handler: &Value) -> Option<&str> {
    let command = handler["command"].as_str()?;
    if cfg!(windows) {
        handler["commandWindows"]
            .as_str()
            .or_else(|| handler["command_windows"].as_str())
            .or(Some(command))
    } else {
        Some(command)
    }
}

fn update_disabled_handlers(disabled: &mut HashSet<String>, config: &Table) {
    // Codex reads enablement only from user configs and the session flags
    // layer. A higher layer that only changes trust leaves enablement alone.
    let Some(state) = config
        .get("hooks")
        .and_then(|hooks| hooks.get("state"))
        .and_then(TomlValue::as_table)
    else {
        return;
    };
    for (key, entry) in state {
        match entry.get("enabled").and_then(TomlValue::as_bool) {
            Some(false) => {
                disabled.insert(key.trim().to_owned());
            }
            Some(true) => {
                disabled.remove(key.trim());
            }
            None => {}
        }
    }
}

pub(super) fn command_match(matcher: Option<&str>, command: &str) -> CommandMatch {
    (
        matcher
            .filter(|pattern| !matches!(*pattern, "" | "*"))
            .map(str::to_owned),
        command.to_owned(),
    )
}

fn valid_profile_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn main_checkout(checkout: &Path) -> Option<PathBuf> {
    let dot_git = checkout.join(".git");
    if dot_git.is_dir() {
        return Some(checkout.to_path_buf());
    }
    let pointer = read_small(&dot_git)?;
    let git_dir = checkout.join(pointer.trim().strip_prefix("gitdir:")?.trim());
    let common = git_dir
        .join(read_small(&git_dir.join("commondir"))?.trim())
        .canonicalize()
        .ok()?;
    if common.file_name()? != ".git" {
        return None;
    }
    common.parent().map(Path::to_path_buf)
}

fn add_json(sources: &mut Vec<HookSource>, path: &Path, managed: bool) {
    if let Some(raw) = read_small(path)
        && let Ok(mut json) = serde_json::from_str::<Value>(&raw)
        && let Some(events) = json.as_object_mut().and_then(|json| json.remove("hooks"))
    {
        sources.push(HookSource {
            key: path.display().to_string(),
            managed,
            events,
        });
    }
}

fn add_inline(sources: &mut Vec<HookSource>, path: &Path, managed: bool, config: &Table) {
    if let Some(hooks) = config.get("hooks")
        && let Ok(events) = serde_json::to_value(hooks)
    {
        sources.push(HookSource {
            key: path.display().to_string(),
            managed,
            events,
        });
    }
}

fn read_table(path: &Path) -> Table {
    read_small(path)
        .and_then(|raw| raw.parse().ok())
        .unwrap_or_default()
}

fn system_dir() -> Option<PathBuf> {
    if cfg!(windows) {
        std::env::var_os("ProgramData").map(|root| PathBuf::from(root).join("OpenAI/Codex"))
    } else {
        Some(PathBuf::from("/etc/codex"))
    }
}

fn session_flags(args: &[String]) -> Table {
    let mut flags = Table::new();
    for (_, pair) in config_overrides(args) {
        let Some((key, raw)) = pair.split_once('=') else {
            continue;
        };
        let value = format!("value = {raw}")
            .parse::<Table>()
            .ok()
            .and_then(|mut values| values.remove("value"))
            .unwrap_or_else(|| TomlValue::String(raw.trim().to_owned()));
        set_override(&mut flags, key.trim(), value);
    }
    // Codex appends --enable values after -c values, then --disable values.
    for (option, enabled) in [("--enable", true), ("--disable", false)] {
        for feature in ["hooks", "codex_hooks", "plugins"] {
            if has_option(args, option, Some(feature)) {
                set_override(&mut flags, &format!("features.{feature}"), enabled.into());
            }
        }
    }
    flags
}

fn set_override(target: &mut Table, path: &str, value: TomlValue) {
    let Some((key, rest)) = path.split_once('.') else {
        target.insert(path.to_owned(), value);
        return;
    };
    let nested = target
        .entry(key.to_owned())
        .or_insert_with(|| TomlValue::Table(Table::new()));
    if !nested.is_table() {
        *nested = TomlValue::Table(Table::new());
    }
    set_override(
        nested.as_table_mut().expect("table was initialized"),
        rest,
        value,
    );
}

fn merge_layers<'a>(layers: impl IntoIterator<Item = &'a Table>) -> Table {
    let mut merged = Table::new();
    for layer in layers {
        merge(&mut merged, layer);
    }
    merged
}

fn merge(target: &mut Table, layer: &Table) {
    for (key, value) in layer {
        if let Some(current) = target.get_mut(key).and_then(TomlValue::as_table_mut)
            && let TomlValue::Table(nested) = value
        {
            merge(current, nested);
        } else {
            target.insert(key.clone(), value.clone());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requirements_hooks_are_managed_deduplication_candidates() {
        let system = tempfile::tempdir().unwrap();
        let home = tempfile::tempdir().unwrap();
        let requirements = system.path().join("requirements.toml");
        let policy = r#"
            [[hooks.PostToolUse]]
            matcher = "Edit|Write"
            hooks = [{type = "command", command = "echo managed"}]
        "#;
        std::fs::write(&requirements, policy).unwrap();
        std::fs::write(
            home.path().join("config.toml"),
            format!(
                "[hooks.state.'{}:post_tool_use:0:0']\nenabled = false\n",
                requirements.display()
            ),
        )
        .unwrap();

        let read = || {
            HookConfig::read_files(
                &[],
                home.path(),
                Some(home.path()),
                None,
                false,
                Some(system.path()),
            )
        };
        let config = read();
        assert_eq!(config.disabled, None);
        assert_eq!(
            config.commands["PostToolUse"],
            HashSet::from([command_match(Some("Edit|Write"), "echo managed")])
        );

        std::fs::write(
            &requirements,
            format!("allow_managed_hooks_only = true\n{policy}"),
        )
        .unwrap();
        assert_eq!(read().disabled, Some(MANAGED_HOOKS_ONLY));
    }
}
