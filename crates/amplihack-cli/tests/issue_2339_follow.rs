//! Issue #2339: a running rotator follows the installed binary, end to end.
//!
//! The built binary is copied into a release directory under the
//! fixture's temporary HOME, published at `~/.local/bin/amplihack` as an
//! install leaves it, and started from the release as `profile rotate
//! watch`. The test then publishes another release by renaming the link.
//!
//! - A release that accepts the rotator's arguments: the same pid runs the
//!   new image, with the published path as `argv[0]`, still holds the test's
//!   lifetime pipe, and records a cycle.
//! - A release that rejects them: the rotator keeps its pid and its image,
//!   drops its follow claim and goes on cycling.
//!
//! Everything runs in the fixture's HOME, root and fake process table.
//! Nothing here reads the host's HOME, its rotator or its logins. The
//! rotator's own image is read from `/proc/self/exe`, as in production; the
//! test reads `/proc/<pid>` only for the child it started.

#![cfg(target_os = "linux")]

use crate::support::exec_stub;
use crate::support::fake_proc::FakeProc;
use crate::support::profile_rotate::*;
use crate::support::wait::wait_until_explained;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

/// A watch this test started, killed and reaped on drop.
struct Watch(Child);

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The binary path of release `name` under the fixture, its folder made.
fn release_path(f: &Fixture, name: &str) -> PathBuf {
    let p = f.tmp.path().join("releases").join(name).join("amplihack");
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

/// The built binary copied as release `name`, mode 0755. Copied through
/// `exec_stub`, so this process never holds a write descriptor on a file
/// that a sibling test's fork could inherit (`ETXTBSY`).
fn release_built(f: &Fixture, name: &str) -> PathBuf {
    let p = release_path(f, name);
    exec_stub::copy_executable(&amplihack_bin(), &p);
    fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
    p
}

/// `body` written as release `name`, mode 0755, through `exec_stub`.
fn release_script(f: &Fixture, name: &str, body: &str) -> PathBuf {
    let p = release_path(f, name);
    exec_stub::write_executable(&p, body, 0o755);
    p
}

/// The published link, `~/.local/bin/amplihack`.
fn link(f: &Fixture) -> PathBuf {
    f.home.join(".local/bin/amplihack")
}

/// Points the published link at `target` with one rename, as install does.
fn publish(f: &Fixture, target: &Path) {
    let link = link(f);
    fs::create_dir_all(link.parent().unwrap()).unwrap();
    let staged = link.with_extension("next");
    let _ = fs::remove_file(&staged);
    symlink(target, &staged).unwrap();
    fs::rename(&staged, &link).unwrap();
}

/// `image` started as `profile rotate watch --interval 1`, with the
/// environment, directory and lifetime pipe [`Fixture::cmd`] gives the
/// built binary, and its pid linked into `fake` as its own process.
fn start_watch(f: &Fixture, fake: &FakeProc, image: &Path, err: &Path) -> Watch {
    let base = f.cmd(&["profile", "rotate", "watch", "--interval", "1"]);
    let mut cmd = Command::new(image);
    cmd.args(base.get_args()).env_clear();
    for (k, v) in base.get_envs() {
        match v {
            Some(v) => cmd.env(k, v),
            None => cmd.env_remove(k),
        };
    }
    if let Some(dir) = base.get_current_dir() {
        cmd.current_dir(dir);
    }
    if let Some(fd) = f.lifetime_fd() {
        // SAFETY: as in `Fixture::cmd`: fcntl(F_SETFD) on an integer, in
        // the child only, between fork and exec.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(fs::File::create(err).unwrap());
    let watch = Watch(cmd.spawn().unwrap());
    fake.link_own(watch.0.id());
    watch
}

/// Device and inode of the file `p` names.
fn id(p: &Path) -> Option<(u64, u64)> {
    fs::metadata(p).ok().map(|m| (m.dev(), m.ino()))
}

/// The image the child `pid` runs.
fn image_of(pid: u32) -> Option<(u64, u64)> {
    id(&PathBuf::from(format!("/proc/{pid}/exe")))
}

/// The `at` of the ledger's last cycle, when one is recorded.
fn last_cycle(f: &Fixture) -> Option<u64> {
    f.ledger()?["last_cycle"]["at"].as_u64()
}

/// The rotator's `rotator.json`.
fn rotator_record(f: &Fixture) -> serde_json::Value {
    let raw = fs::read_to_string(f.rotate_dir().join("rotator.json")).unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or(serde_json::Value::Null)
}

/// A fixture whose watch, started from release `one` (the built binary),
/// has recorded its first cycle. Fields drop in order: the watch is
/// killed before its process table and its fixture go.
struct Running {
    watch: Watch,
    _fake: FakeProc,
    err: PathBuf,
    one: PathBuf,
    f: Fixture,
}

impl Running {
    fn start() -> Self {
        let f = Fixture::new();
        // Below every threshold, so no cycle swaps.
        f.usage("work", 10, 10);
        let one = release_built(&f, "one");
        publish(&f, &one);
        let fake = FakeProc::new();
        f.with_proc(&fake);
        let err = f.tmp.path().join("watch.err");
        let watch = start_watch(&f, &fake, &one, &err);
        let mut r = Self {
            watch,
            _fake: fake,
            err,
            one,
            f,
        };
        r.wait("a first cycle", |f| last_cycle(f).is_some());
        r
    }

    fn pid(&self) -> u32 {
        self.watch.0.id()
    }

    /// Waits for `cond`, failing at once if the watch has ended.
    fn wait(&mut self, what: &str, mut cond: impl FnMut(&Fixture) -> bool) {
        let mut ended = None;
        let (watch, f) = (&mut self.watch, &self.f);
        wait_until_explained(
            what,
            || {
                ended = watch.0.try_wait().ok().flatten();
                ended.is_some() || cond(f)
            },
            || fs::read_to_string(&self.err).unwrap_or_default(),
        );
        assert!(
            ended.is_none(),
            "the watch ended ({ended:?}): {}",
            fs::read_to_string(&self.err).unwrap_or_default()
        );
    }

    /// Waits for a cycle recorded after the one recorded now.
    fn next_cycle(&mut self) {
        let seen = last_cycle(&self.f);
        self.wait("a later cycle", |f| last_cycle(f) != seen);
    }

    fn pid_file(&self) -> String {
        fs::read_to_string(self.f.rotate_dir().join("rotate.pid")).unwrap_or_default()
    }
}

#[test]
fn a_watch_re_executes_the_published_binary_and_keeps_its_pid() {
    let mut r = Running::start();
    let pid = r.pid();
    assert_eq!(image_of(pid), id(&r.one));
    let two = release_built(&r.f, "two");
    assert_ne!(id(&two), id(&r.one));
    publish(&r.f, &two);

    r.wait("the rotator on the new image", |_| {
        image_of(pid) == id(&two)
    });
    r.next_cycle();
    r.next_cycle();
    assert_eq!(image_of(pid), id(&two), "still the new image");
    assert_eq!(r.pid_file(), format!("{pid}\n"), "same pid file");
    let record = rotator_record(&r.f);
    assert_eq!(record["pid"], pid, "the new image recorded itself");
    assert_eq!(record["follows"], link(&r.f).to_str().unwrap());

    // I3: the published path is `argv[0]`.
    let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap();
    let argv0 = cmdline.split(|b| *b == 0).next().unwrap();
    assert_eq!(argv0, link(&r.f).as_os_str().as_encoded_bytes());

    // The lifetime pipe was passed on and armed again by the new image:
    // the same pipe, made close-on-exec by `arm`.
    let fd = r.f.lifetime_fd().expect("an armed fixture");
    let theirs = fs::read_link(format!("/proc/{pid}/fd/{fd}")).unwrap();
    assert_eq!(
        theirs,
        fs::read_link(format!("/proc/self/fd/{fd}")).unwrap()
    );
    let info = fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")).unwrap();
    let flags = info
        .lines()
        .find_map(|l| l.strip_prefix("flags:"))
        .map(|v| u32::from_str_radix(v.trim(), 8).unwrap())
        .unwrap();
    assert_ne!(flags & libc::O_CLOEXEC as u32, 0, "armed again");
}

#[test]
fn a_watch_keeps_its_image_when_the_installed_binary_rejects_its_arguments() {
    let mut r = Running::start();
    let pid = r.pid();
    assert_eq!(
        rotator_record(&r.f)["follows"],
        link(&r.f).to_str().unwrap()
    );
    let args = r.f.tmp.path().join("checked");
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" > {}\nexit 2\n",
        exec_stub::sh_quote(args.to_str().unwrap())
    );
    let two = release_script(&r.f, "two", &script);
    publish(&r.f, &two);

    r.wait("the follow claim dropped", |f| {
        rotator_record(f)["follows"].is_null()
    });
    r.next_cycle();
    r.next_cycle();
    assert_eq!(image_of(pid), id(&r.one), "the old image runs on");
    assert_eq!(r.pid_file(), format!("{pid}\n"), "same pid file");
    let checked = fs::read_to_string(&args).unwrap();
    assert_eq!(checked.lines().last(), Some("--check-args"));
    assert!(
        checked.lines().any(|l| l == "--interval"),
        "the rotator's own arguments: {checked}"
    );
}
