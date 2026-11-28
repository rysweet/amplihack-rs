//! Read native Codex configuration and hook discovery over app-server stdio.
//! The probe never starts a thread or turn in Codex.

use super::codex_agent_step::{config_overrides, has_option};
use super::codex_hook_config::{HookConfig, command_match};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(3);
const SHUTDOWN_TIMEOUT: Duration = Duration::from_millis(500);

pub(super) fn read(
    binary: &Path,
    args: &[String],
    cwd: &Path,
    home: Option<&Path>,
) -> Option<HookConfig> {
    let cwd_arg = cwd.to_str()?;
    let mut command = Command::new(binary);
    command
        .arg("app-server")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(home) = home {
        command.env("CODEX_HOME", home);
    }
    for (_, value) in config_overrides(args) {
        command.args(["-c", value]);
    }
    for option in ["--enable", "--disable"] {
        for feature in ["hooks", "codex_hooks", "plugins"] {
            if has_option(args, option, Some(feature)) {
                command.args([option, feature]);
            }
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().ok()?;
    let mut input = child.stdin.take().expect("piped app-server stdin");
    let output = child.stdout.take().expect("piped app-server stdout");
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let reader = std::thread::Builder::new().spawn(move || {
        // Bound total output as well as individual lines. Config replies can
        // contain user settings, so none of this output is printed or logged.
        let mut output = BufReader::new(output.take(4 * 1024 * 1024));
        let mut line = String::new();
        while output.read_line(&mut line).is_ok_and(|n| n > 0) {
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value.get("id").is_some()
                && tx.send(value).is_err()
            {
                break;
            }
            line.clear();
        }
    });
    let result = if reader.is_ok() {
        inspect(&mut input, &rx, cwd_arg)
    } else {
        None
    };
    drop(input);
    drop(rx);
    let deadline = Instant::now() + SHUTDOWN_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                #[cfg(unix)]
                if let Ok(pid) = i32::try_from(child.id()) {
                    // SAFETY: the unreaped child leads the process group we created.
                    unsafe { libc::kill(-pid, libc::SIGKILL) };
                }
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    result
}

fn inspect(input: &mut impl Write, replies: &Receiver<Value>, cwd: &str) -> Option<HookConfig> {
    let deadline = Instant::now() + PROBE_TIMEOUT;
    request(
        input,
        replies,
        deadline,
        1,
        "initialize",
        json!({
                "clientInfo": {"name": "amplihack", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true}
        }),
    )?;
    send(input, &json!({"jsonrpc": "2.0", "method": "initialized"}))?;
    let mut request = |id, method, params| request(input, replies, deadline, id, method, params);
    let effective = request(
        2,
        "config/read",
        json!({"cwd": cwd, "includeLayers": false}),
    )?;
    let config = effective.get("config")?;
    let requirements = request(3, "configRequirements/read", json!({}))?;
    let requirements = requirements.get("requirements")?;
    let profile = config["profile"]
        .as_str()
        .map(|name| &config["profiles"][name]);
    let enabled = hooks_feature(&requirements["featureRequirements"])
        .or_else(|| profile.and_then(|profile| hooks_feature(&profile["features"])))
        .or_else(|| hooks_feature(&config["features"]))
        .unwrap_or(true);
    let managed_only = requirements["allowManagedHooksOnly"] == true;
    let mut config = HookConfig::new(enabled, managed_only);
    if config.disabled.is_some() {
        return Some(config);
    }
    let inventory = request(4, "hooks/list", json!({"cwds": [cwd]}))?;
    let entry = inventory["data"].as_array()?.first()?;
    if !entry["errors"].as_array()?.is_empty() {
        return None;
    }
    for hook in entry["hooks"].as_array()? {
        if hook["handlerType"] != "command"
            || hook["enabled"] != true
            || hook["source"] == "sessionFlags"
        {
            continue;
        }
        let Some((event, command)) = hook["eventName"].as_str().zip(hook["command"].as_str())
        else {
            continue;
        };
        let mut event = event.to_owned();
        if let Some(initial) = event.get_mut(..1) {
            initial.make_ascii_uppercase();
        }
        config
            .commands
            .entry(event)
            .or_default()
            .insert(command_match(hook["matcher"].as_str(), command));
    }
    Some(config)
}

fn request(
    input: &mut impl Write,
    replies: &Receiver<Value>,
    deadline: Instant,
    id: u64,
    method: &str,
    params: Value,
) -> Option<Value> {
    send(
        input,
        &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
    )?;
    loop {
        let reply = replies
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .ok()?;
        if reply["id"] == id {
            return reply.get("result").cloned();
        }
    }
}

fn hooks_feature(features: &Value) -> Option<bool> {
    features["hooks"]
        .as_bool()
        .or_else(|| features["codex_hooks"].as_bool())
}

fn send(input: &mut impl Write, message: &Value) -> Option<()> {
    writeln!(input, "{message}").ok()?;
    input.flush().ok()
}
