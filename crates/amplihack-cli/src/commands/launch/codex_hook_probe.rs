//! Read native Codex configuration and hook discovery over app-server stdio.
//! The probe never starts a thread or turn in Codex.

use super::codex_agent_step::{config_overrides, has_option};
use super::codex_hook_config::{HookConfig, command_match};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) fn read(
    binary: &Path,
    args: &[String],
    cwd: &Path,
    home: Option<&Path>,
    shutdown: &AtomicBool,
) -> Option<HookConfig> {
    let interrupt = ProbeInterrupt::register().ok()?;
    if shutdown.load(Ordering::Relaxed) {
        return None;
    }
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
        let mut input = ProbePipe::new(child.stdin.take()?, &interrupt, shutdown).ok()?;
        let output = ProbePipe::new(child.stdout.take()?, &interrupt, shutdown).ok()?;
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

/// Wake a blocked probe on the same signals as the launcher. A signal can
/// arrive on any thread, so interrupting the launcher's system call alone
/// would miss some shutdown requests.
struct ProbeInterrupt {
    reader: UnixStream,
    registrations: Vec<signal_hook::SigId>,
}

impl ProbeInterrupt {
    fn register() -> io::Result<Self> {
        let (reader, writer) = UnixStream::pair()?;
        let mut interrupt = Self {
            reader,
            registrations: Vec::new(),
        };
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            let id = signal_hook::low_level::pipe::register(signal, writer.try_clone()?)?;
            interrupt.registrations.push(id);
        }
        Ok(interrupt)
    }
}

impl Drop for ProbeInterrupt {
    fn drop(&mut self) {
        for id in self.registrations.drain(..) {
            signal_hook::low_level::unregister(id);
        }
    }
}

struct ProbePipe<'a, T> {
    pipe: T,
    interrupt: &'a ProbeInterrupt,
    shutdown: &'a AtomicBool,
}

impl<'a, T: AsRawFd> ProbePipe<'a, T> {
    fn new(pipe: T, interrupt: &'a ProbeInterrupt, shutdown: &'a AtomicBool) -> io::Result<Self> {
        let fd = pipe.as_raw_fd();
        // SAFETY: fd is a live pipe held by pipe.
        let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
        if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self {
            pipe,
            interrupt,
            shutdown,
        })
    }

    fn transfer(
        &mut self,
        events: libc::c_short,
        mut transfer: impl FnMut(&mut T) -> io::Result<usize>,
    ) -> io::Result<usize> {
        let mut fds = [
            libc::pollfd {
                fd: self.pipe.as_raw_fd(),
                events,
                revents: 0,
            },
            libc::pollfd {
                fd: self.interrupt.reader.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        loop {
            if self.shutdown.load(Ordering::Relaxed) {
                return Err(io::Error::other("Codex hook discovery interrupted"));
            }
            match transfer(&mut self.pipe) {
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
                result => return result,
            }
            // SAFETY: fds holds two initialized descriptors for the call.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() != io::ErrorKind::Interrupted {
                    return Err(error);
                }
            }
            if fds[1].revents != 0 {
                return Err(io::Error::other("Codex hook discovery interrupted"));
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
