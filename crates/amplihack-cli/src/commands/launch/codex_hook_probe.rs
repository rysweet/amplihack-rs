//! Read native Codex configuration and hook discovery over app-server stdio.
//! The probe never starts a thread or turn in Codex.

use super::codex_agent_step::{config_overrides, has_option};
use super::codex_hook_config::{HookConfig, command_match};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const SHUTDOWN_INTERVAL: Duration = Duration::from_millis(50);

pub(super) fn read(
    binary: &Path,
    args: &[String],
    cwd: &Path,
    home: Option<&Path>,
    shutdown: &AtomicBool,
) -> Option<HookConfig> {
    if shutdown.load(Ordering::Relaxed) {
        return None;
    }
    let deadline = Instant::now() + PROBE_TIMEOUT;
    let cwd_arg = cwd.to_str()?;
    let mut command = Command::new(binary);
    command
        .arg("app-server")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0);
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
    let mut child = command.spawn().ok()?;
    let result = (|| {
        let mut input = ProbePipe::new(child.stdin.take()?, deadline, shutdown).ok()?;
        let output = ProbePipe::new(child.stdout.take()?, deadline, shutdown).ok()?;
        // Bound the response stream. Config replies can contain user settings.
        let mut output = BufReader::new(output.take(4 * 1024 * 1024));
        inspect(&mut input, &mut output, cwd_arg)
    })();
    // This process exists only for inspection. It has no session to save.
    if let Ok(pid) = i32::try_from(child.id())
        && pid > 1
    {
        // SAFETY: the unreaped child is the leader of its own process group.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
    result
}

/// Apply the same deadline and cancellation to every read and write. Neither
/// a partial JSON line nor a full stdin pipe may keep the launcher waiting.
struct ProbePipe<'a, T> {
    pipe: T,
    deadline: Instant,
    shutdown: &'a AtomicBool,
}

impl<'a, T: AsRawFd> ProbePipe<'a, T> {
    fn new(pipe: T, deadline: Instant, shutdown: &'a AtomicBool) -> io::Result<Self> {
        let fd = pipe.as_raw_fd();
        // SAFETY: fd is a live pipe held by pipe.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            pipe,
            deadline,
            shutdown,
        })
    }

    fn transfer(
        &mut self,
        events: libc::c_short,
        mut transfer: impl FnMut(&mut T) -> io::Result<usize>,
    ) -> io::Result<usize> {
        let mut fd = libc::pollfd {
            fd: self.pipe.as_raw_fd(),
            events,
            revents: 0,
        };
        loop {
            let now = Instant::now();
            if self.shutdown.load(Ordering::Relaxed) || now >= self.deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            match transfer(&mut self.pipe) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            let timeout = amplihack_utils::file_event::timeout_ms(
                now,
                self.deadline.min(now + SHUTDOWN_INTERVAL),
            );
            // SAFETY: fd points to one initialized pollfd for the call.
            if unsafe { libc::poll(&mut fd, 1, timeout) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
        }
    }
}

impl<T: AsRawFd + Read> Read for ProbePipe<'_, T> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.transfer(libc::POLLIN, |pipe| pipe.read(buf))
    }
}

impl<T: AsRawFd + Write> Write for ProbePipe<'_, T> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.transfer(libc::POLLOUT, |pipe| pipe.write(buf))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.pipe.flush()
    }
}

fn inspect(input: &mut impl Write, output: &mut impl BufRead, cwd: &str) -> Option<HookConfig> {
    request(
        input,
        output,
        1,
        "initialize",
        json!({
                "clientInfo": {"name": "amplihack", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true}
        }),
    )?;
    send(input, &json!({"jsonrpc": "2.0", "method": "initialized"}))?;
    let mut request = |id, method, params| request(input, output, id, method, params);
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
    output: &mut impl BufRead,
    id: u64,
    method: &str,
    params: Value,
) -> Option<Value> {
    send(
        input,
        &json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}),
    )?;
    let mut line = String::new();
    while output.read_line(&mut line).ok()? != 0 {
        if let Ok(reply) = serde_json::from_str::<Value>(&line)
            && reply["id"] == id
        {
            return reply.get("result").cloned();
        }
        line.clear();
    }
    None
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
