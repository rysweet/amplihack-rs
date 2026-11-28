//! The Codex exec configuration relevant to extra launch hooks.

use super::codex_agent_step::{config_overrides, has_option, option_value};
use super::codex_hook_check::{codex_home, read_small};
use amplihack_utils::user_config::files::{git_root, same_file};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use toml::{Table, Value as TomlValue};

pub(super) struct HookConfig {
    pub disabled: Option<&'static str>,
    pub commands: HashMap<String, HashSet<CommandMatch>>,
}

/// Codex command handlers have no separate argument vector or input filter.
pub(super) type CommandMatch = (Option<String>, String);

const HOOKS_DISABLED: &str = "hooks are disabled in Codex configuration";
const MANAGED_HOOKS_ONLY: &str = "Codex configuration permits only managed hooks";

impl HookConfig {
    pub fn read(
        binary: &Path,
        args: &[String],
        execution_dir: &Path,
        home_override: Option<&str>,
        shutdown: &AtomicBool,
    ) -> Self {
        let cwd = option_value(args, &["--cd", "-C"]).map_or_else(
            || execution_dir.to_path_buf(),
            |path| execution_dir.join(path),
        );
        let cwd = cwd.canonicalize().unwrap_or(cwd);
        let home = home_override
            .map(PathBuf::from)
            .or_else(codex_home)
            .map(|home| execution_dir.join(home));
        let profile = option_value(args, &["--profile", "-p"]);
        let ignore_user = has_option(args, "--ignore-user-config", None);
        #[cfg(unix)]
        if profile.is_none()
            && !ignore_user
            && let Some(config) =
                super::codex_hook_probe::read(binary, args, &cwd, home.as_deref(), shutdown)
        {
            return config;
        }
        #[cfg(not(unix))]
        let _ = binary;
        if shutdown.load(Ordering::Relaxed) {
            return Self::new(false, false);
        }
        Self::read_files(args, &cwd, home.as_deref(), profile, ignore_user)
    }

    /// Read the file layers in Codex precedence order for exec options that
    /// app-server does not accept. Hooks are additive across active sources.
    fn read_files(
        args: &[String],
        cwd: &Path,
        home: Option<&Path>,
        profile: Option<&str>,
        ignore_user: bool,
    ) -> Self {
        let system = system_dir();
        let mut layers = Vec::new();
        let mut sources = Vec::new();
        if let Some(system) = &system {
            layers.push(read_table(&system.join("config.toml")));
            read_hooks_json(system, &mut sources);
        }
        if let Some(home) = home {
            // --ignore-user-config leaves the user hook directory active in Codex.
            read_hooks_json(home, &mut sources);
            if !ignore_user {
                layers.push(read_table(&home.join("config.toml")));
                if let Some(profile) = profile.filter(|name| valid_profile_name(name)) {
                    layers.push(read_table(&home.join(format!("{profile}.config.toml"))));
                }
            }
        }

        let flags = session_flags(args);
        let mut discovery = merge_layers(layers.iter().chain([&flags]));
        let managed = system
            .as_ref()
            .map(|dir| read_table(&dir.join("managed_config.toml")));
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
            if !trusted
                || !config_dir.is_dir()
                || home.is_some_and(|home| same_file(home, &config_dir))
            {
                continue;
            }
            let mut config = read_table(&config_dir.join("config.toml"));
            let hooks_dir = checkout
                .as_deref()
                .zip(repo.as_deref())
                .filter(|(checkout, repo)| checkout != repo)
                .and_then(|(checkout, repo)| {
                    Some(repo.join(dir.strip_prefix(checkout).ok()?).join(".codex"))
                });
            if let Some(hooks_dir) = hooks_dir {
                // Codex reads both hook formats from the main checkout for a
                // linked worktree, and takes other settings from the worktree.
                config.remove("hooks");
                if let Some(hooks) = read_table(&hooks_dir.join("config.toml")).remove("hooks") {
                    config.insert("hooks".into(), hooks);
                }
                read_hooks_json(&hooks_dir, &mut sources);
            } else {
                read_hooks_json(&config_dir, &mut sources);
            }
            layers.push(config);
        }
        let effective = merge_layers(layers.iter().chain([&flags]).chain(&managed));
        // A legacy profile set by configuration can still supply features.
        let profile_features = effective
            .get("profile")
            .and_then(TomlValue::as_str)
            .and_then(|name| effective.get("profiles")?.get(name)?.get("features"));
        let requirements = system
            .as_ref()
            .map(|dir| read_table(&dir.join("requirements.toml")))
            .unwrap_or_default();
        let enabled = hooks_feature(requirements.get("feature_requirements"))
            .or_else(|| hooks_feature(requirements.get("features")))
            .or_else(|| hooks_feature(profile_features))
            .or_else(|| hooks_feature(effective.get("features")))
            .unwrap_or(true);
        let managed_only = requirements
            .get("allow_managed_hooks_only")
            .and_then(TomlValue::as_bool)
            == Some(true);

        // The last session-flags array is handled by the caller, since it is
        // the only array our injection replaces.
        for layer in layers.iter().chain(&managed) {
            if let Some(hooks) = layer.get("hooks")
                && let Ok(hooks) = serde_json::to_value(hooks)
            {
                sources.push(hooks);
            }
        }
        let mut result = Self::new(enabled, managed_only);
        for source in sources {
            if let Value::Object(events) = source {
                for (event, groups) in events {
                    if let Some(groups) = groups.as_array() {
                        result
                            .commands
                            .entry(event)
                            .or_default()
                            .extend(commands_in(groups));
                    }
                }
            }
        }
        result
    }

    pub(super) fn new(enabled: bool, managed_only: bool) -> Self {
        Self {
            disabled: if managed_only {
                Some(MANAGED_HOOKS_ONLY)
            } else if !enabled {
                Some(HOOKS_DISABLED)
            } else {
                None
            },
            commands: HashMap::new(),
        }
    }
}

pub(super) fn commands_in(groups: &[Value]) -> impl Iterator<Item = CommandMatch> {
    groups.iter().flat_map(|group| {
        let matcher = group["matcher"].as_str();
        group["hooks"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|handler| handler["type"] == "command")
            .filter_map(move |handler| Some(command_match(matcher, handler["command"].as_str()?)))
    })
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

fn read_hooks_json(dir: &Path, sources: &mut Vec<Value>) {
    if let Some(raw) = read_small(&dir.join("hooks.json"))
        && let Ok(mut json) = serde_json::from_str::<Value>(&raw)
        && let Some(hooks) = json.as_object_mut().and_then(|json| json.remove("hooks"))
    {
        sources.push(hooks);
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

fn hooks_feature(features: Option<&TomlValue>) -> Option<bool> {
    let features = features?;
    features
        .get("hooks")
        .or_else(|| features.get("codex_hooks"))?
        .as_bool()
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
        for feature in ["hooks", "codex_hooks"] {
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
