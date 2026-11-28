//! Hook declarations from enabled plugins already installed in Codex's cache.

use super::{HookSource, read_small, valid_profile_name};
use serde_json::Value;
use std::path::{Component, Path, PathBuf};
use toml::{Table, Value as TomlValue};

pub(super) fn append(
    home: &Path,
    config: &Table,
    requirements: &Table,
    sources: &mut Vec<HookSource>,
) {
    // A restricted marketplace or remotely provisioned plugin needs Codex's
    // runtime policy and account state to establish whether its hooks run.
    if requirements.contains_key("marketplaces") {
        return;
    }
    let Some(plugins) = config.get("plugins").and_then(TomlValue::as_table) else {
        return;
    };
    let default_enabled = plugins
        .get("_default")
        .and_then(|entry| entry.get("enabled"))
        .and_then(TomlValue::as_bool)
        .unwrap_or(true);
    for (id, settings) in plugins {
        let Some((name, marketplace)) = id.split_once('@') else {
            continue;
        };
        if !valid_profile_name(marketplace)
            || !name.split('.').all(valid_profile_name)
            || settings.get("remote_plugin_id").is_some()
            || !settings
                .get("enabled")
                .and_then(TomlValue::as_bool)
                .unwrap_or(default_enabled)
        {
            continue;
        }
        let cache = home.join("plugins/cache").join(marketplace).join(name);
        if cache.join(".codex-remote-plugin-install.json").exists() {
            continue;
        }
        if let Some(root) = active_installation(&cache) {
            let data = home
                .join("plugins/data")
                .join(format!("{name}-{marketplace}"));
            append_manifest(id, &root, &data, sources);
        }
    }
}

fn active_installation(cache: &Path) -> Option<PathBuf> {
    let mut versions = std::fs::read_dir(cache)
        .ok()?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry.file_type().ok()?.is_dir().then_some(())?;
            let version = entry.file_name().into_string().ok()?;
            version
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || b"-_.+".contains(&ch))
                .then_some(version)
        })
        .collect::<Vec<_>>();
    if versions.iter().any(|version| version == "local") {
        return Some(cache.join("local"));
    }
    versions.sort_unstable_by(|left, right| {
        match (semver::Version::parse(left), semver::Version::parse(right)) {
            (Ok(left), Ok(right)) => left.cmp(&right),
            _ => left.cmp(right),
        }
    });
    Some(cache.join(versions.pop()?))
}

fn append_manifest(id: &str, root: &Path, data: &Path, sources: &mut Vec<HookSource>) {
    let Some(declaration) = read_hook_declaration(root) else {
        return;
    };
    let default = [Value::String("./hooks/hooks.json".into())];
    let hooks = match &declaration {
        Value::Null => &default,
        Value::Array(hooks) => hooks.as_slice(),
        hooks => std::slice::from_ref(hooks),
    };
    for (index, hook) in hooks.iter().enumerate() {
        let (key, mut events) = if let Some(path) = hook.as_str() {
            let Some(relative) = path.strip_prefix("./") else {
                continue;
            };
            if !Path::new(relative)
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
            {
                continue;
            }
            let Some(mut file) = read_json(&root.join(relative)) else {
                continue;
            };
            let Some(events) = file.get_mut("hooks") else {
                continue;
            };
            (format!("{id}:{relative}"), events.take())
        } else {
            (
                format!("{id}:plugin.json#hooks[{index}]"),
                hook["hooks"].clone(),
            )
        };
        if let Some(events) = events.as_object_mut() {
            for groups in events.values_mut().filter_map(Value::as_array_mut) {
                for group in groups {
                    let Some(handlers) = group.get_mut("hooks").and_then(Value::as_array_mut)
                    else {
                        continue;
                    };
                    for handler in handlers {
                        for key in ["command", "commandWindows", "command_windows"] {
                            if let Some(value) = handler.get_mut(key)
                                && let Some(command) = value.as_str()
                            {
                                *value = Value::String(
                                    command
                                        .replace("${PLUGIN_ROOT}", &root.to_string_lossy())
                                        .replace("${CLAUDE_PLUGIN_ROOT}", &root.to_string_lossy())
                                        .replace("${PLUGIN_DATA}", &data.to_string_lossy())
                                        .replace("${CLAUDE_PLUGIN_DATA}", &data.to_string_lossy()),
                                );
                            }
                        }
                    }
                }
            }
        }
        sources.push(HookSource {
            key,
            managed: false,
            events,
        });
    }
}

fn read_hook_declaration(root: &Path) -> Option<Value> {
    const AGENT_PLUGIN_SCHEMAS: &str = "https://agent-plugins.org/schemas/";
    const AGENT_PLUGIN_SCHEMA_V1: &str =
        "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
    if let Some(mut manifest) = read_json(&root.join("plugin.json"))
        && let Some(schema) = manifest["$schema"].as_str()
        && schema.starts_with(AGENT_PLUGIN_SCHEMAS)
    {
        // The portable OpenAI extension declares the active hooks. Default
        // file discovery only applies when that declaration is absent.
        return (schema == AGENT_PLUGIN_SCHEMA_V1).then(|| {
            manifest
                .pointer_mut("/extensions/com.openai/hooks")
                .map(Value::take)
                .unwrap_or_default()
        });
    }

    [".codex-plugin", ".claude-plugin", ".cursor-plugin"]
        .into_iter()
        .map(|dir| root.join(dir).join("plugin.json"))
        .find(|path| path.symlink_metadata().is_ok())
        .filter(|path| path.symlink_metadata().is_ok_and(|meta| meta.is_file()))
        .and_then(|path| read_json(&path))
        .filter(|manifest| manifest["name"].is_string())
        .map(|mut manifest| manifest["hooks"].take())
}

fn read_json(path: &Path) -> Option<Value> {
    serde_json::from_str(&read_small(path)?).ok()
}
