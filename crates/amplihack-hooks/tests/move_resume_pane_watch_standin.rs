//! Issues #3850 and #3852, and the review of PR #3870: the real pane watch
//! (`SystemDeps::watch_pane`, `wait_event` and `unwatch_pane`, through
//! `pane_watch::PaneWatch`) run against a `tmux` found on `PATH`.
//!
//! The move path's other tests drive the walk through scripted stand-ins,
//! whose `watch_pane` only sets a flag. These run the production code end
//! to end: the named pipe in the private resume folder, the one `if-shell`
//! run that opens the pane's pipe only when it has none, the poll wait that
//! the pipe's bytes end as `Redrawn` (and a wait with no bytes that ends as
//! `Deadline`), the `-e` capture, and the tagged close when the watch ends.
//!
//! Each scenario runs in a child: this same test binary, run again for the
//! one test with `env_clear()`, so `$TMUX`, `$TMUX_PANE` and `PATH` are the
//! scenario's and no test changes its own environment. The child prints
//! what it saw; the parent checks that and what `tmux` was asked to do.
//!
//! - Against a stand-in `tmux` (always run): a script of shell built-ins
//!   that records each run, and, for the start, writes bytes into the
//!   hook's named pipe as tmux's pipe would. A pane the stand-in reports as
//!   already piped is refused, and nothing is closed for it.
//! - Against a real tmux server on a private socket (run when `tmux` is
//!   installed, otherwise the test says so and passes): the pane draws
//!   after the hook types into it; the pane's pipe is closed when the watch
//!   ends; and a pane that already has a pipe keeps it, which `pipe-pane
//!   -o`, a toggle, would not have done.

#![cfg(unix)]

use amplihack_hooks::limit_resume::keys::{Key, Pane};
use amplihack_hooks::limit_resume::move_screen::MoveScreen;
use amplihack_hooks::limit_resume::pane_watch::{BUSY, PIPE_PREFIX, TAG_OPTION};
use amplihack_hooks::limit_resume::{Deps, Event, system_deps_at};
use std::fs;
use std::io;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

#[path = "../../amplihack-cli/tests/support/exec_stub.rs"]
#[allow(dead_code)]
mod exec_stub;

/// Names the scenario the child runs. Unset in the parent.
const SCENARIO_ENV: &str = "AMPLIHACK_PANE_WATCH_STANDIN";
/// The profile root the child's `SystemDeps` uses.
const ROOT_ENV: &str = "AMPLIHACK_PANE_WATCH_STANDIN_ROOT";
/// The first line after the shebang of the stand-in.
const MARKER: &str = "# amplihack-pane-watch-standin-tmux";
/// The confirmation screen with its options drawn dim, as `capture-pane -e`
/// prints it while they are still disabled.
const DIM_CONFIRM: &str = "Copy this session to work@example.com?\n\
     Continuing this conversation in a new account shares its history.\n\n\
     \x1b[2m  Continue\n\
     \u{276f} Go Back\x1b[0m\n";

static SERIAL: Mutex<()> = Mutex::new(());

/// Creates `p` and every missing folder above it with mode 0700, whatever
/// the umask, so each folder the code checks is owner-only.
fn private_dir(p: &Path) {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(p)
        .unwrap();
    fs::set_permissions(p, fs::Permissions::from_mode(0o700)).unwrap();
}

/// A sandbox path the stand-in script quotes in single quotes.
fn quotable(p: &Path) -> String {
    let s = p.to_str().unwrap().to_string();
    assert!(!s.contains('\'') && !s.contains('\n'), "unquotable: {s}");
    s
}

/// A private profile root with the folders `Deps::arm` watches.
fn profile(sandbox: &Path) -> PathBuf {
    let root = sandbox.join("profile");
    private_dir(&root.join(".auto-switch.d").join("rotate"));
    private_dir(&root.join(".auto-switch.d").join("resume").join("prompted"));
    root
}

fn resume_dir(root: &Path) -> PathBuf {
    root.join(".auto-switch.d").join("resume")
}

/// Named pipes the watch left in the resume folder.
fn pipes_left(root: &Path) -> Vec<String> {
    fs::read_dir(resume_dir(root))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.starts_with(PIPE_PREFIX))
        .collect()
}

/// The stand-in `tmux`: shell built-ins only. It records every run, one
/// line of bracketed arguments. For the watch's start (`if-shell` whose
/// condition is `#{pane_pipe}`) it prints `busy` when `<sandbox>/piped`
/// exists, as tmux would for a pane with a pipe; otherwise it writes one
/// line into each named pipe in the resume folder, as the pane's output
/// reaching tmux's pipe would. `capture-pane` prints `<sandbox>/screen`.
fn write_standin(sandbox: &Path, root: &Path) -> PathBuf {
    let bin = sandbox.join("bin");
    private_dir(&bin);
    let record = quotable(&sandbox.join("record"));
    let piped = quotable(&sandbox.join("piped"));
    let screen = quotable(&sandbox.join("screen"));
    let resume = quotable(&resume_dir(root));
    let script = format!(
        "#!/bin/sh\n{MARKER}\n\
         {{ for a in \"$@\"; do printf '[%s]' \"$a\"; done; printf '\\n'; }} >> '{record}'\n\
         case \"$1\" in\n\
         if-shell)\n\
           if [ \"$5\" = '#{{pane_pipe}}' ]; then\n\
             if [ -f '{piped}' ]; then printf '{BUSY}\\n'; exit 0; fi\n\
             for f in '{resume}'/{PIPE_PREFIX}*; do\n\
               if [ -p \"$f\" ]; then printf 'drawn\\n' > \"$f\"; fi\n\
             done\n\
           fi ;;\n\
         capture-pane)\n\
           while IFS= read -r l; do printf '%s\\n' \"$l\"; done < '{screen}' ;;\n\
         esac\n\
         exit 0\n"
    );
    exec_stub::write_executable(&bin.join("tmux"), script, 0o700);
    bin
}

/// What one child run printed, by key.
struct Seen(String);

impl Seen {
    fn get(&self, key: &str) -> &str {
        let prefix = format!("@@watch {key}=");
        let mut found = self.0.lines().filter_map(|l| l.strip_prefix(&prefix));
        let v = found
            .next()
            .unwrap_or_else(|| panic!("the child printed no {key}:\n{}", self.0));
        assert!(found.next().is_none(), "the child printed {key} twice");
        v
    }
}

/// Runs `test_fn` again in a child for `scenario`, with only `env` set.
fn child(test_fn: &str, scenario: &str, root: &Path, env: &[(&str, String)]) -> Seen {
    let mut cmd = Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact", test_fn, "--nocapture"])
        .env_clear()
        .env(SCENARIO_ENV, scenario)
        .env(ROOT_ENV, root)
        .stdin(Stdio::null());
    for (k, v) in env {
        cmd.env(k, v);
    }
    let out = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "the {scenario} child failed:\n{stdout}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        stdout.contains("running 1 test") && stdout.contains("1 passed"),
        "the {scenario} child did not run exactly its own test:\n{stdout}"
    );
    assert!(
        stdout.contains(&format!("@@watch complete={scenario}")),
        "the {scenario} child did not reach its end:\n{stdout}"
    );
    Seen(stdout)
}

/// The child's side: the real `SystemDeps` for the root, armed, then the
/// scenario's steps on the pane `$TMUX` and `$TMUX_PANE` name.
fn run_child(scenario: &str) {
    let root = PathBuf::from(std::env::var(ROOT_ENV).unwrap());
    let tmux = std::env::var("TMUX").ok();
    let pane_id = std::env::var("TMUX_PANE").ok();
    let pane = Pane::parse(tmux.as_deref(), pane_id.as_deref()).unwrap();
    let mut deps = system_deps_at(&root);
    deps.arm().unwrap();
    println!("@@watch pid={}", std::process::id());
    match scenario {
        "draws" | "real-draws" => {
            deps.watch_pane(&pane).unwrap();
            if scenario == "real-draws" {
                // The pane runs `cat`, so what is typed is drawn.
                deps.send_keys(&pane, Key::LiteralContinue).unwrap();
            }
            let now = deps.now();
            println!("@@watch first={:?}", deps.wait_event(now + 30));
            println!("@@watch screen={:?}", deps.move_screen(&pane));
            // The bytes were read away: a wait whose deadline has passed
            // ends as `Deadline`, not as another draw.
            let now = deps.now();
            println!("@@watch idle={:?}", deps.wait_event(now));
            deps.unwatch_pane();
        }
        "busy" | "real-busy" => {
            let kind = deps.watch_pane(&pane).err().map(|e| e.kind());
            println!("@@watch refused={kind:?}");
            deps.unwatch_pane();
        }
        other => panic!("unknown scenario {other}"),
    }
    println!("@@watch complete={scenario}");
}

fn records(sandbox: &Path) -> Vec<String> {
    match fs::read_to_string(sandbox.join("record")) {
        Ok(t) => t.lines().map(str::to_string).collect(),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("{e}"),
    }
}

/// The real pane watch against the stand-in: one start run, one draw seen
/// as `Redrawn`, the `-e` capture, a wait with no bytes seen as `Deadline`,
/// and the tagged close; a pane already piped is refused and nothing is
/// closed for it. No named pipe is left either way.
#[test]
fn the_real_pane_watch_sees_a_draw_and_closes_its_own_pipe() {
    if let Ok(s) = std::env::var(SCENARIO_ENV) {
        return run_child(&s);
    }
    let _turn = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let sandbox = tempfile::tempdir().unwrap();
    fs::set_permissions(sandbox.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = profile(sandbox.path());
    let bin = write_standin(sandbox.path(), &root);
    fs::write(sandbox.path().join("screen"), DIM_CONFIRM).unwrap();
    let env = [
        ("PATH", bin.to_str().unwrap().to_string()),
        ("TMUX", "/tmp/standin.sock,4242,0".to_string()),
        ("TMUX_PANE", "%5".to_string()),
    ];
    let test_fn = "the_real_pane_watch_sees_a_draw_and_closes_its_own_pipe";

    let seen = child(test_fn, "draws", &root, &env);
    assert_eq!(seen.get("first"), format!("{:?}", Event::Redrawn));
    assert_eq!(
        seen.get("screen"),
        format!("{:?}", MoveScreen::ConfirmUnproven)
    );
    assert_eq!(seen.get("idle"), format!("{:?}", Event::Deadline));
    let pid = seen.get("pid");
    let fifo = resume_dir(&root).join(format!("{PIPE_PREFIX}{pid}"));
    let fifo = fifo.to_str().unwrap();
    assert_eq!(
        records(sandbox.path()),
        vec![
            format!(
                "[if-shell][-F][-t][%5][#{{pane_pipe}}][display-message -p {BUSY}]\
                 [pipe-pane -O -t %5 \"exec cat > '{fifo}'\" ; \
                 set-option -p -t %5 {TAG_OPTION} {pid}]"
            ),
            "[capture-pane][-e][-p][-t][%5]".to_string(),
            format!(
                "[if-shell][-F][-t][%5][#{{&&:#{{pane_pipe}},#{{==:#{{{TAG_OPTION}}},{pid}}}}}]\
                 [pipe-pane -t %5 ; set-option -pu -t %5 {TAG_OPTION}]"
            ),
        ]
    );
    assert!(pipes_left(&root).is_empty(), "{:?}", pipes_left(&root));

    fs::remove_file(sandbox.path().join("record")).unwrap();
    fs::write(sandbox.path().join("piped"), "").unwrap();
    let seen = child(test_fn, "busy", &root, &env);
    assert_eq!(
        seen.get("refused"),
        format!("{:?}", Some(io::ErrorKind::AlreadyExists))
    );
    let rec = records(sandbox.path());
    assert_eq!(rec.len(), 1, "one start run and no close: {rec:?}");
    assert!(rec[0].starts_with("[if-shell][-F][-t][%5][#{pane_pipe}]"));
    assert!(pipes_left(&root).is_empty(), "{:?}", pipes_left(&root));
}

/// A tmux on `PATH`, when the host has one.
fn real_tmux() -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("tmux"))
        .find(|p| p.is_file())
}

/// A private tmux server for one test, stopped (by its own socket) when
/// dropped.
struct Server {
    tmux: PathBuf,
    socket: PathBuf,
}

impl Server {
    fn run(&self, args: &[&str]) -> String {
        let out = Command::new(&self.tmux)
            .arg("-S")
            .arg(&self.socket)
            .args(args)
            .env_remove("TMUX")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        assert!(out.status.success(), "tmux {args:?} failed");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = Command::new(&self.tmux)
            .arg("-S")
            .arg(&self.socket)
            .arg("kill-server")
            .env_remove("TMUX")
            .output();
    }
}

/// The real pane watch against a real tmux server: what is typed into the
/// pane is a draw; the watch's pipe is gone from the pane when it ends; a
/// pane that already has a pipe is refused and keeps that pipe.
#[test]
fn a_real_tmux_pane_watch_opens_and_closes_only_its_own_pipe() {
    if let Ok(s) = std::env::var(SCENARIO_ENV) {
        return run_child(&s);
    }
    let Some(tmux) = real_tmux() else {
        eprintln!("no tmux on PATH: the real-server half of the pane watch is not run");
        return;
    };
    let _turn = SERIAL.lock().unwrap_or_else(|p| p.into_inner());
    let sandbox = tempfile::tempdir().unwrap();
    fs::set_permissions(sandbox.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let root = profile(sandbox.path());
    let server = Server {
        tmux: tmux.clone(),
        socket: sandbox.path().join("sock"),
    };
    server.run(&[
        "-f",
        "/dev/null",
        "new-session",
        "-d",
        "-x",
        "80",
        "-y",
        "24",
        "cat",
    ]);
    let pane = server.run(&["display-message", "-p", "#{pane_id}"]);
    let server_pid = server.run(&["display-message", "-p", "#{pid}"]);
    let env = [
        (
            "PATH",
            tmux.parent().unwrap().to_str().unwrap().to_string() + ":/usr/bin:/bin",
        ),
        (
            "TMUX",
            format!("{},{server_pid},0", server.socket.to_str().unwrap()),
        ),
        ("TMUX_PANE", pane.clone()),
    ];
    let test_fn = "a_real_tmux_pane_watch_opens_and_closes_only_its_own_pipe";
    let piped = |s: &Server| s.run(&["display-message", "-p", "-t", &pane, "#{pane_pipe}"]);

    let seen = child(test_fn, "real-draws", &root, &env);
    assert_eq!(seen.get("first"), format!("{:?}", Event::Redrawn));
    assert_eq!(seen.get("idle"), format!("{:?}", Event::Deadline));
    assert_eq!(piped(&server), "0", "the watch's pipe is closed");
    let tag = format!("#{{{TAG_OPTION}}}");
    assert_eq!(
        server.run(&["display-message", "-p", "-t", &pane, &tag]),
        ""
    );
    assert!(pipes_left(&root).is_empty(), "{:?}", pipes_left(&root));

    // Another program's pipe on the pane.
    server.run(&["pipe-pane", "-O", "-t", &pane, "cat > /dev/null"]);
    assert_eq!(piped(&server), "1");
    let seen = child(test_fn, "real-busy", &root, &env);
    assert_eq!(
        seen.get("refused"),
        format!("{:?}", Some(io::ErrorKind::AlreadyExists))
    );
    assert_eq!(piped(&server), "1", "the other program's pipe is kept");
    assert!(pipes_left(&root).is_empty(), "{:?}", pipes_left(&root));
}
