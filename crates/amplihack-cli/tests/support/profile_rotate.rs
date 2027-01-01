//! Shared fixture for the issue #1592 (`profile rotate`) integration tests,
//! used as `crate::support::profile_rotate` by the `issue_1592_*` modules.
//!
//! Every run uses a temporary `HOME` and profile root, asserted before each
//! command, so nothing touches the real `~/.claude`, `~/.claude-profiles` or
//! a running `claude-rotator`. The fake `claude` never reads a login file:
//! it reads the account e-mail from `$CLAUDE_CONFIG_DIR/.claude.json` (or
//! `$HOME/.claude.json` when the variable is unset) and prints canned
//! `/usage` output for that e-mail. Login fixtures are private OAuth JSON
//! objects holding `SENTINEL-TOKEN` values, which must never be printed.
//!
//! Issue #1698: the usage request (`--input-format` in argv) is answered only
//! when `<email>.json` exists; without it the fake exits 1 at once, before
//! recording anything, so every probe falls back to `/usage`. With
//! `$CANNED/marks`, each `/usage` probe appends `S <email>` and `E <email>`
//! to `$RECORD_DIR/marks` around a 0.5 s sleep.
//!
//! Issue #1973: every command raises the identity budget and read timeout
//! to the wait ceiling, the identity endpoint serves each connection on its
//! own thread, and `$CANNED/hold` (see [`Fixture::hold_probes`]) holds each
//! `/usage` probe after it has recorded its environment.
//!
//! Issue #2095: [`Fixture::new`] arms every command with a lifetime pipe.
//! This test process holds the write end (close-on-exec, never inherited);
//! each command gets the read end at the same fd number, named by
//! [`LIFETIME_FD_ENV`]. A rotator started from the fixture reads it and
//! leaves through its normal stop path when the write end closes, which the
//! kernel does however this process ends, SIGKILL included. On drop the
//! fixture closes the write end and then waits, with no time limit, for its
//! own recorded rotator to exit before the temporary HOME is removed.
//! [`Fixture::unarmed`] builds a fixture without the pipe.

#![cfg(unix)]
#![allow(dead_code)]

use std::fs;
use std::io::{PipeReader, PipeWriter};
use std::os::fd::{AsRawFd, RawFd};
#[cfg(target_os = "linux")]
use std::os::fd::{FromRawFd, OwnedFd};
#[cfg(target_os = "linux")]
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub use super::amplihack_bin::amplihack_bin;
use super::exec_stub::write_executable;
use super::wait::{CEILING, output_within, wait_until};

/// The knob file of [`Fixture::appear_at_identity_request`].
const APPEAR: &str = "appear";
/// The knob file of [`Fixture::appear_in_auth_status`], named in [`FAKE_CLAUDE`].
const APPEAR_IN_AUTH: &str = "appear-in-auth-status";
/// Debug-build knobs that raise the identity budget and read timeout.
pub const IDENTITY_BUDGET_ENV: &str = "AMPLIHACK_TEST_IDENTITY_BUDGET_SECS";
pub const IDENTITY_READ_TIMEOUT_ENV: &str = "AMPLIHACK_TEST_IDENTITY_READ_TIMEOUT_SECS";
/// Issue #2095: names the fd of the lifetime pipe's read end in a fixture
/// command. Must never start with `AMPLIHACK_ROTATE`, which `spawn` strips.
pub const LIFETIME_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_LIFETIME_FD";
/// What `profile rotate stop` reports when the rotator outlives its 10 s wait.
pub const STOP_REFUSAL: &str = "did not exit within 10 seconds";

pub const CREDS: &str = ".credentials.json";
pub const ABORT_ENV: &str = "AMPLIHACK_AUTO_SWITCH_TEST_ABORT_AFTER";
pub const PROFILES: [&str; 3] = ["work", "spare", "extra"];
const BANNER: &str = "You are currently using your subscription to power your Claude Code usage";

// Issue #3750: `auth status`, the sign-in end read, prints
// `<email>.auth` when it exists (see [`Fixture::sign_in_end`]) and otherwise
// exits 1 at once (`unknown`). Neither is recorded as a start.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
if [ -n "${CLAUDE_CONFIG_DIR+x}" ]; then cj="$CLAUDE_CONFIG_DIR/.claude.json"; else cj="$HOME/.claude.json"; fi
email=$(sed -n 's/.*"emailAddress" *: *"\([^"]*\)".*/\1/p' "$cj" 2>/dev/null | head -n 1)
[ -n "$email" ] || email=none
case "$1 $2" in "auth status")
  if [ -f "$CANNED/appear-in-auth-status" ]; then
    { read -r from; read -r to; } < "$CANNED/appear-in-auth-status"
    mv "$from" "$to" && rm "$CANNED/appear-in-auth-status"
  fi
  [ -f "$CANNED/$email.auth" ] || exit 1
  cat "$CANNED/$email.auth"
  exit 0 ;;
esac
case " $* " in
  *" --input-format "*)
    [ -f "$CANNED/$email.json" ] || exit 1
    cat > "$RECORD_DIR/stdin.$email.$$"
    cat "$CANNED/$email.json"
    exit 0 ;;
esac
{
  printf 'CLAUDE_CONFIG_DIR=%s\n' "${CLAUDE_CONFIG_DIR-<unset>}"
  env | grep '^AMPLIHACK_ROTATE' || true
} > "$RECORD_DIR/env.$email.$$"
while [ -f "$CANNED/hold" ]; do sleep 0.05; done
if [ -f "$CANNED/marks" ]; then
  echo "S $email" >> "$RECORD_DIR/marks"
  sleep 0.5
  echo "E $email" >> "$RECORD_DIR/marks"
fi
[ -f "$CANNED/$email.slow" ] && sleep 30
[ -f "$CANNED/$email.out" ] && cat "$CANNED/$email.out"
exit 0
"#;

pub fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

pub fn private_file(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

pub fn euid() -> u32 {
    // SAFETY: geteuid has no preconditions.
    unsafe { libc::geteuid() }
}

/// An OAuth login file. Issue #1700: amplihack reads which top-level keys
/// a login file has (`claudeAiOauth` or not) to tell a subscription login
/// from an API-key profile, so the file is a readable private JSON object.
/// Its values are sentinels that must never be printed; its inode
/// identifies it. Use a distinct refresh token for each account so
/// parallel probes exercise separate retry locks.
pub fn login(path: &Path) -> u64 {
    assert!(path.starts_with(std::env::temp_dir()));
    let dir = path.parent().unwrap();
    let session = if dir.ends_with(".claude") {
        dir.parent().unwrap()
    } else {
        dir
    };
    let name = if dir.ends_with(".claude") {
        "work"
    } else {
        dir.file_name().unwrap().to_str().unwrap()
    };
    // A recovery refresh retains the fake incoming account frozen in the
    // task-owned journal, even while the session still displays the old one.
    let recovering = dir
        .ends_with(".claude")
        .then(|| {
            let path = session.join("profiles/.auto-switch.d/rotate/journal.json");
            fs::read(path)
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .filter(|j| matches!(j["phase"].as_str(), Some("s1" | "s2" | "s3" | "s4")))
                .and_then(|j| j.get("identity")?.get("incoming").cloned())
        })
        .flatten();
    let block = recovering
        .or_else(|| {
            fs::read(session.join(".claude.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| v.get("oauthAccount").cloned())
        })
        .unwrap_or_else(|| account_json(name));
    let fake = serde_json::to_vec(&block)
        .unwrap()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    private_file(
        path,
        &serde_json::json!({"claudeAiOauth": {
            "accessToken": format!("fake-rotation1753-{fake}"),
            "refreshToken": format!("SENTINEL-TOKEN-{fake}"),
            "expiresAt": 4_102_444_800_000_i64
        }})
        .to_string(),
    );
    ino(path).unwrap()
}

/// Whether `path` is a symbolic link: issue #3988, the link a move leaves
/// in the incoming profile's folder.
pub fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

pub fn ino(path: &Path) -> Option<u64> {
    fs::symlink_metadata(path).ok().map(|m| m.ino())
}

pub fn email(p: &str) -> String {
    format!("{p}@example.com")
}

pub fn account_json(p: &str) -> serde_json::Value {
    serde_json::json!({"accountUuid": format!("uuid-{p}"), "emailAddress": email(p)})
}

/// Issue #3914: names the fd of the step pipe's read end, from which a
/// stepped rotator takes one byte before each cycle after its first.
pub const STEP_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_STEP_FD";
/// Issue #3914: names the fd of the done pipe's write end, to which a
/// stepped rotator writes one byte when each cycle ends.
pub const DONE_FD_ENV: &str = "AMPLIHACK_TEST_ROTATOR_DONE_FD";

/// Issue #3914: drives a rotator one cycle at a time. The rotator's first
/// cycle starts on its own; a later one would start only on a byte in the
/// step pipe, which no test writes, so a stepped rotator runs exactly one
/// cycle. That cycle waits for every read, so it cannot end while a probe
/// is held, and [`Steps::ended`] returns once it has ended. Nothing here has
/// a time limit: every ordering is a byte in a pipe or a pipe's end.
///
/// Dropping it ends the step pipe, and the rotator then waits on its
/// `--interval` again.
pub struct Steps {
    /// The step pipe's write end. It is held open, never written, so the
    /// rotator waits for a byte after its first cycle instead of reading end
    /// of file and returning to its `--interval`.
    _ask: PipeWriter,
    /// The done pipe's read end, kept by the test.
    said: PipeReader,
    /// The ends the rotator inherits, closed in the test by
    /// [`Steps::started`], so the done pipe ends when the rotator does.
    theirs: Option<(PipeReader, PipeWriter)>,
}

impl Steps {
    pub fn new() -> Self {
        // `std::io::pipe` opens both ends close-on-exec.
        let (trigger, ask) = std::io::pipe().expect("create the step pipe");
        let (said, done) = std::io::pipe().expect("create the done pipe");
        Self {
            _ask: ask,
            said,
            theirs: Some((trigger, done)),
        }
    }

    /// Lets `c`, and the rotator it starts, inherit the rotator's ends,
    /// named by [`STEP_FD_ENV`] and [`DONE_FD_ENV`], as [`Fixture::cmd`]
    /// does for the lifetime pipe.
    pub fn arm(&self, c: &mut Command) {
        let (trigger, done) = self.theirs.as_ref().expect("armed before `started`");
        let fds = [trigger.as_raw_fd(), done.as_raw_fd()];
        c.env(STEP_FD_ENV, fds[0].to_string())
            .env(DONE_FD_ENV, fds[1].to_string());
        // SAFETY: the closure runs in the child between fork and exec. It
        // captures only integers and calls only fcntl(F_SETFD), which is
        // async-signal-safe, clearing close-on-exec in this child alone.
        unsafe {
            c.pre_exec(move || {
                for fd in fds {
                    if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                }
                Ok(())
            });
        }
    }

    /// Closes the test's copies of the rotator's ends, once the command
    /// that started the rotator has run.
    pub fn started(&mut self) {
        self.theirs = None;
    }

    /// Returns once the rotator's current cycle has ended. Panics when the
    /// rotator ended first: its done pipe then reads end of file.
    pub fn ended(&mut self) {
        use std::io::Read;
        let mut byte = [0u8; 1];
        self.said
            .read_exact(&mut byte)
            .expect("the rotator ended before its cycle did");
    }

    /// Returns once the rotator has ended, and panics if it said a cycle
    /// ended first. For a rotator that refused its step pipes and left.
    pub fn left_without_a_cycle(&mut self) {
        use std::io::Read;
        let mut said = Vec::new();
        self.said
            .read_to_end(&mut said)
            .expect("read the done pipe to its end");
        assert!(
            said.is_empty(),
            "the rotator said {} cycle(s) ended",
            said.len()
        );
    }
}

/// The lifetime pipe of an armed fixture (issue #2095).
struct Lifetime {
    reader: PipeReader,
    writer: Option<PipeWriter>,
}

pub struct Fixture {
    /// Dropped by hand in `Drop`, before every other field.
    lifetime: Option<Lifetime>,
    identity: IdentityEndpoint,
    pub tmp: tempfile::TempDir,
    pub home: PathBuf,
    pub root: PathBuf,
    pub records: PathBuf,
    pub canned: PathBuf,
    pub work_dir: PathBuf,
    pub tools: PathBuf,
    /// Login inodes at setup: `~/.claude` (work's) and each logged-in profile.
    pub live_ino: u64,
    pub spare_ino: u64,
    pub extra_ino: u64,
    /// The fake process table every command reads (issue #2042): the shared
    /// empty tree unless [`Self::with_proc`] names a test's own.
    proc_root: std::sync::Mutex<Option<PathBuf>>,
}

impl Fixture {
    /// `work` is live in `~/.claude` (90/40: over the session threshold);
    /// `spare` 10/20 and `extra` 50/50 are logged in. No rotate ledger.
    /// Every command is armed with the lifetime pipe (issue #2095).
    pub fn new() -> Self {
        Self::build(true)
    }

    /// As [`Self::new`], without the lifetime pipe: a rotator started from
    /// this fixture outlives the test process unless the test stops it.
    pub fn unarmed() -> Self {
        Self::build(false)
    }

    fn build(armed: bool) -> Self {
        // Before the first command, so every command of an armed fixture
        // gets the read end. `std::io::pipe` opens both ends close-on-exec.
        let lifetime = armed.then(|| {
            let (reader, writer) = std::io::pipe().expect("create the lifetime pipe");
            Lifetime {
                reader,
                writer: Some(writer),
            }
        });
        let tmp = tempfile::tempdir().unwrap();
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let home = tmp.path().join("home");
        let records = tmp.path().join("records");
        let canned = tmp.path().join("canned");
        let work_dir = tmp.path().join("cwd");
        let tools = tmp.path().join("tools");
        for d in [&home, &records, &canned, &work_dir, &tools] {
            fs::create_dir_all(d).unwrap();
        }
        fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
        write_executable(&tools.join("claude"), FAKE_CLAUDE, 0o755);
        let mut f = Self {
            lifetime,
            identity: IdentityEndpoint::new(canned.clone()),
            root: home.join("profiles"),
            tmp,
            home,
            records,
            canned,
            work_dir,
            tools,
            live_ino: 0,
            spare_ino: 0,
            extra_ino: 0,
            proc_root: std::sync::Mutex::new(None),
        };
        for p in PROFILES {
            f.ok(&["profile", "add", p]);
        }
        f.root = f.root.canonicalize().unwrap();
        fs::set_permissions(&f.root, fs::Permissions::from_mode(0o700)).unwrap();
        for p in PROFILES {
            private_file(
                &f.root.join(p).join(".claude.json"),
                &serde_json::json!({"oauthAccount": account_json(p)}).to_string(),
            );
        }
        fs::create_dir_all(f.home.join(".claude")).unwrap();
        fs::set_permissions(f.home.join(".claude"), fs::Permissions::from_mode(0o700)).unwrap();
        f.live_ino = login(&f.home_login());
        f.spare_ino = login(&f.slot("spare"));
        f.extra_ino = login(&f.slot("extra"));
        private_file(
            &f.home.join(".claude.json"),
            &serde_json::json!({
                "oauthAccount": account_json("work"),
                "primaryApiKey": "SECRET-KEY-HOME",
                "numStartups": 7
            })
            .to_string(),
        );
        let expected = f.root.join(".auto-switch.d/expected");
        fs::create_dir_all(&expected).unwrap();
        for dir in [f.root.join(".auto-switch.d"), expected.clone()] {
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        for name in PROFILES {
            private_file(
                &expected.join(format!("{name}.json")),
                &serde_json::json!({"account": format!("uuid-{name}"), "org": null}).to_string(),
            );
        }
        f.usage("work", 90, 40);
        f.usage("spare", 10, 20);
        f.usage("extra", 50, 50);
        f
    }

    pub fn home_login(&self) -> PathBuf {
        self.home.join(".claude").join(CREDS)
    }

    pub fn slot(&self, p: &str) -> PathBuf {
        self.root.join(p).join(CREDS)
    }

    pub fn rotate_dir(&self) -> PathBuf {
        self.root.join(".auto-switch.d/rotate")
    }

    pub fn log(&self) -> String {
        fs::read_to_string(self.rotate_dir().join("rotate.log")).unwrap_or_default()
    }

    pub fn ledger(&self) -> Option<serde_json::Value> {
        let raw = fs::read_to_string(self.rotate_dir().join("ledger.json")).ok()?;
        Some(serde_json::from_str(&raw).unwrap())
    }

    /// Canned `/usage` output for `p`: a session line with no reset clause,
    /// then the all-models week line. Issue #1818: a session at 0% with no
    /// reset reads as "no session limit"; any other session percentage keeps
    /// the limit, so `usage(p, 100, 40)` is still `session_exhausted`.
    pub fn usage(&self, p: &str, session: u32, week: u32) {
        self.canned_usage(
            p,
            &format!(
                "Current session: {session}% used\n\
                 Current week (all models): {week}% used\n"
            ),
        );
    }

    /// Issue #1844: plants a fresh passive (status-line) reading for each
    /// `(profile, session, week)` in auto-switch's `usage.json`, replacing
    /// whatever that file held.
    ///
    /// Issue #2019: a profile with a fresh reading is answered from this
    /// file alone. `profile usage` starts no child and opens no socket for
    /// it, so its row cannot lose a race against the per-probe deadline,
    /// and a test that needs one probe to pass the deadline can leave the
    /// rest of the table off the clock.
    ///
    /// A reading is stamped `observed_at` now and is accepted only while it
    /// is no older than the passive age limit (300 s by default, up to 3600
    /// through `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS`): waiting makes
    /// a reading older, not fresher, and brings its reset times nearer. Call
    /// this immediately before the command that must read it, not at fixture
    /// construction, so no setup in between can spend the limit. The reset
    /// times are hours out and are not what expires.
    ///
    /// The commands also need `AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS`
    /// above 0: [`Self::cmd`] turns passive readings off by default.
    pub fn passive(&self, readings: &[(&str, u32, u32)]) {
        let now = chrono::Utc::now().timestamp();
        let accounts: serde_json::Map<String, serde_json::Value> = readings
            .iter()
            .map(|(p, session, week)| {
                (
                    (*p).to_string(),
                    serde_json::json!({
                        "five_hour": {"used_percentage": session, "resets_at": now + 3 * 3600},
                        "seven_day": {"used_percentage": week, "resets_at": now + 3 * 86_400},
                        "observed_at": now,
                        "source": "statusline",
                    }),
                )
            })
            .collect();
        private_file(
            &self.root.join(".auto-switch.d/usage.json"),
            &serde_json::json!({"version": 1, "accounts": accounts}).to_string(),
        );
    }

    /// Moves `from` to `to` while the `nth` identity request from now is
    /// waiting for its answer.
    pub fn appear_at_identity_request(&self, nth: usize, from: &Path, to: &Path) {
        let knob = format!("{nth}\n{}\n{}\n", from.display(), to.display());
        fs::write(self.canned.join(APPEAR), knob).unwrap();
    }

    /// Moves `from` to `to` while the next `claude auth status` runs.
    pub fn appear_in_auth_status(&self, from: &Path, to: &Path) {
        let knob = format!("{}\n{}\n", from.display(), to.display());
        fs::write(self.canned.join(APPEAR_IN_AUTH), knob).unwrap();
    }

    /// The move asked for has not happened yet.
    pub fn appearance_pending(&self) -> bool {
        self.canned.join(APPEAR).exists() || self.canned.join(APPEAR_IN_AUTH).exists()
    }

    /// Issue #1962: what the fake usage endpoint answers for `p`, with both
    /// windows resetting in 3 hours. A dry run reads only this, never `claude`.
    pub fn usage_direct(&self, p: &str, session: u32, week: u32) {
        let at = (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339();
        let body = serde_json::json!({
            "five_hour": {"utilization": session, "resets_at": at},
            "seven_day": {"utilization": week, "resets_at": at}
        });
        fs::write(
            self.canned.join(direct_usage_file(&email(p))),
            body.to_string(),
        )
        .unwrap();
    }

    pub fn usage_retry_after(&self, p: &str, value: Option<&str>) {
        let path = self.canned.join(retry_after_file(&email(p)));
        match value {
            Some(value) => fs::write(path, value).unwrap(),
            None => fs::remove_file(path).unwrap(),
        }
    }

    pub fn direct_usage_requests(&self, p: &str) -> usize {
        let email = email(p);
        self.identity
            .usage_requests
            .lock()
            .unwrap()
            .iter()
            .filter(|seen| **seen == email)
            .count()
    }

    /// Issue #1818: a plan with no session limit. Claude prints only the
    /// all-models week line.
    pub fn usage_weekly_only(&self, p: &str, week: u32) {
        self.canned_usage(p, &format!("Current week (all models): {week}% used\n"));
    }

    /// Issue #3812: `auth status` for `p` reports the sign-in end `end`
    /// (RFC 3339), as `claude` prints it.
    pub fn sign_in_end(&self, p: &str, end: &str) {
        let body = serde_json::json!({"loggedIn": true, "loginExpiresAt": end});
        fs::write(
            self.canned.join(format!("{}.auth", email(p))),
            body.to_string(),
        )
        .unwrap();
    }

    pub fn canned_usage(&self, p: &str, lines: &str) {
        fs::write(
            self.canned.join(format!("{}.out", email(p))),
            format!("{BANNER}\n\n{lines}"),
        )
        .unwrap();
    }

    /// Like [`Self::usage`], with both windows resetting `hours` from now
    /// (1 to 23), written the way Claude writes reset times, in UTC.
    pub fn usage_resetting(&self, p: &str, session: u32, week: u32, hours: i64) {
        assert!(
            (1..24).contains(&hours),
            "a time-only reset is within a day"
        );
        let at = chrono::Utc::now() + chrono::Duration::hours(hours);
        let time = at.format("%-I:%M%P");
        let date = at.format("%b %-d, %-I:%M%P");
        fs::write(
            self.canned.join(format!("{}.out", email(p))),
            format!(
                "{BANNER}\n\nCurrent session: {session}% used · resets {time} (UTC)\n\
                 Current week (all models): {week}% used · resets {date} (UTC)\n"
            ),
        )
        .unwrap();
    }

    pub fn home_account(&self) -> String {
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(self.home.join(".claude.json")).unwrap())
                .unwrap();
        v["oauthAccount"]["accountUuid"]
            .as_str()
            .unwrap()
            .to_string()
    }

    /// Where each setup login is now: `(path, inode)` for every login file.
    pub fn logins(&self) -> Vec<(String, u64)> {
        let mut v = Vec::new();
        if let Some(i) = ino(&self.home_login()) {
            v.push(("~/.claude".to_string(), i));
        }
        for e in fs::read_dir(&self.root).unwrap() {
            let e = e.unwrap();
            let name = e.file_name().to_string_lossy().into_owned();
            // Issue #3988: the link a move leaves in a profile's folder is
            // no login of its own.
            if fs::symlink_metadata(e.path().join(CREDS)).is_ok_and(|m| m.file_type().is_symlink())
            {
                continue;
            }
            if let Some(i) = ino(&e.path().join(CREDS)) {
                v.push((name, i));
            }
        }
        v.sort();
        v
    }

    /// Each setup login is in exactly one place and nothing else exists.
    /// Issue #3988: a move in gives a login a second name for one step; a
    /// second name is not a copy, so each inode counts once.
    pub fn assert_each_login_once(&self) {
        let mut inos: Vec<u64> = self.logins().iter().map(|(_, i)| *i).collect();
        inos.sort();
        inos.dedup();
        let mut want = vec![self.live_ino, self.spare_ino, self.extra_ino];
        want.sort();
        assert_eq!(inos, want, "logins: {:?}", self.logins());
    }

    pub fn where_is(&self, inode: u64) -> Option<String> {
        self.logins()
            .into_iter()
            .find(|(_, i)| *i == inode)
            .map(|(p, _)| p)
    }

    pub fn assert_isolated(&self) {
        let real = std::env::var_os("HOME").map(PathBuf::from);
        assert!(self.home.starts_with(self.tmp.path()));
        assert!(self.root.starts_with(self.tmp.path()));
        if let Some(real) = real {
            assert_ne!(self.home, real, "never the real HOME");
        }
    }

    pub fn cmd(&self, args: &[&str]) -> Command {
        let mut c = self.base(args);
        c.env("AMPLIHACK_CLAUDE_PROFILE_ROOT", &self.root);
        c
    }

    /// Like `cmd`, without `AMPLIHACK_CLAUDE_PROFILE_ROOT`: the root comes
    /// from `~/.amplihack/profile-root` or the default under the temp HOME.
    pub fn cmd_no_root_env(&self, args: &[&str]) -> Command {
        self.base(args)
    }

    /// Every fixture command. Both identity knobs are set to the wait
    /// ceiling after `env_clear()`, so a loaded host cannot use up the 30 s
    /// identity budget or the 5 s read timeout (issue #1973). A future test
    /// of budget exhaustion must `env_remove` both.
    fn base(&self, args: &[&str]) -> Command {
        self.assert_isolated();
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(args)
            .current_dir(&self.work_dir)
            .env_clear()
            .env(crate::isolated_amplihack::HOME_GUARD_ENV, "1")
            // `env_clear` dropped the probe knob `isolated` set (issue #2019).
            .env(crate::isolated_amplihack::PROBE_WAIT_ENV, "exit")
            .env(crate::isolated_amplihack::PROC_ROOT_ENV, self.proc_root())
            // Issue #2935: the exchange is the stand-in on every system.
            .env(
                crate::isolated_amplihack::LOGIN_EXCHANGE_ENV,
                crate::isolated_amplihack::LOGIN_EXCHANGE_STAND_IN,
            )
            .env("TMPDIR", std::env::temp_dir())
            .env(
                "PATH",
                format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display()),
            )
            .env("HOME", &self.home)
            // Issue #2001: `profile usage` never reads a Codex account here.
            // Outside HOME: the empty-root line names the root.
            .env(
                "CODEX_PROFILES_ROOT",
                self.home.with_file_name("no-codex-profiles"),
            )
            .env("CODEX_BIN", self.home.join("no-codex"))
            .env("AMPLIHACK_PROFILE_USAGE_API_BASE", &self.identity.base)
            .env(
                "AMPLIHACK_PROFILE_USAGE_TOKEN_URL",
                format!("{}/v1/oauth/token", self.identity.base),
            )
            // Issue #1844: these tests read through `claude`; a reading an
            // earlier command recorded must not stand in as a passive one.
            .env("AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS", "0")
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", self.tools.join("claude"))
            .env("RECORD_DIR", &self.records)
            .env("CANNED", &self.canned)
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
            // Launches never start a real background rotator here (autostart).
            .env("AMPLIHACK_ROTATE_AUTOSTART", "0")
            .env("AMPLIHACK_SKIP_REFLECTION", "1");
        let ceiling = CEILING.as_secs().to_string();
        c.env(IDENTITY_BUDGET_ENV, &ceiling)
            .env(IDENTITY_READ_TIMEOUT_ENV, &ceiling);
        if let Some(fd) = self.lifetime_fd() {
            c.env(LIFETIME_FD_ENV, fd.to_string());
            // SAFETY: the closure runs in the child between fork and exec. It
            // captures only an integer and calls only fcntl(F_SETFD), which is
            // async-signal-safe. It clears close-on-exec on the read end in
            // this child alone, so the parent's fd stays close-on-exec and no
            // sibling test's child inherits it. No dup2: no fd std or a
            // jobserver uses in the child can be overwritten.
            unsafe {
                c.pre_exec(move || {
                    if libc::fcntl(fd, libc::F_SETFD, 0) == -1 {
                        return Err(std::io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        c
    }

    /// The fd of the lifetime pipe's read end; `None` for an unarmed fixture.
    /// Spawn every command from [`Self::cmd`] while this fixture is alive:
    /// its `pre_exec` closure holds this bare fd number, which may belong to
    /// another descriptor once the fixture has been dropped.
    pub fn lifetime_fd(&self) -> Option<RawFd> {
        self.lifetime.as_ref().map(|l| l.reader.as_raw_fd())
    }

    /// Points every later command at `fake` instead of the shared empty tree
    /// (issue #2042). Keep `fake` alive while commands run: the seam reads
    /// the real `/proc` for a tree that is gone, so [`Self::base`] panics
    /// when the tree has been removed.
    #[cfg(target_os = "linux")]
    pub fn with_proc(&self, fake: &super::fake_proc::FakeProc) -> &Self {
        *self.proc_root.lock().unwrap() = Some(fake.path().to_path_buf());
        self
    }

    fn proc_root(&self) -> PathBuf {
        match &*self.proc_root.lock().unwrap() {
            Some(tree) => {
                assert!(tree.is_dir(), "the fake proc tree {tree:?} was removed");
                tree.clone()
            }
            None => crate::isolated_amplihack::shared_empty_proc_root().to_path_buf(),
        }
    }

    /// The loopback identity endpoint, `http://127.0.0.1:<port>`.
    pub fn identity_base(&self) -> &str {
        &self.identity.base
    }

    /// Holds every later `/usage` probe after it records its environment,
    /// until [`Self::release_probes`] or the guard is dropped.
    pub fn hold_probes(&self) -> ProbeHold {
        let marker = self.canned.join("hold");
        fs::write(&marker, "").unwrap();
        ProbeHold(marker)
    }

    /// Lets held probes finish.
    pub fn release_probes(&self) {
        remove_marker(&self.canned.join("hold"));
    }

    /// Runs `profile rotate stop` until the rotator `pid` is gone. Under load
    /// the rotator may take longer than `stop`'s own 10 s wait, so a refusal
    /// with that text is retried; any other failure panics. Returns the last
    /// successful output and whether any attempt was refused. Never signals
    /// a pid itself.
    pub fn stop_until_gone(&self, pid: i32) -> (Output, bool) {
        self.stop_until_gone_by(pid, || self.cmd(&["profile", "rotate", "stop"]))
    }

    /// [`Self::stop_until_gone`] with the `stop` command built by `stop`,
    /// for tests that run it from a shell whose root resolves elsewhere.
    pub fn stop_until_gone_by(
        &self,
        pid: i32,
        mut stop: impl FnMut() -> Command,
    ) -> (Output, bool) {
        let mut refused = false;
        let mut last = None;
        wait_until(&format!("`profile rotate stop` to stop pid {pid}"), || {
            let out = output_within("`profile rotate stop`", &mut stop());
            assert_no_secrets(&out);
            if out.status.success() {
                last = Some(out);
                return true;
            }
            let err = text(&out.stderr);
            assert!(
                err.contains(STOP_REFUSAL),
                "`profile rotate stop` failed: {}\nstdout: {}\nstderr: {err}",
                out.status,
                text(&out.stdout)
            );
            refused = true;
            false
        });
        wait_until(&format!("rotator pid {pid} to exit"), || !alive(pid));
        (last.expect("a successful stop"), refused)
    }

    /// Checks what `stop_until_gone` returned. Without a refusal `stop`
    /// must report this pid stopped; after one, the rotator may have exited
    /// between attempts, so `not running` or a removed stale pid file are
    /// also correct. Either way the pid file is gone.
    pub fn assert_stopped(&self, out: &Output, refused: bool, pid: i32) {
        let stdout = text(&out.stdout);
        let stopped = format!("rotate: stopped (pid {pid})");
        if refused {
            assert!(
                stdout.contains(&stopped)
                    || stdout.contains("rotate: not running")
                    || stdout.contains("rotate: removed a stale pid file"),
                "after a refusal: {stdout}"
            );
        } else {
            assert!(stdout.contains(&stopped), "{stdout}");
        }
        assert!(
            !self.rotate_dir().join("rotate.pid").exists(),
            "stop removes the pid file"
        );
    }

    pub fn run(&self, args: &[&str]) -> Output {
        let out = output_within(
            &format!("`amplihack {}`", args.join(" ")),
            &mut self.cmd(args),
        );
        assert_no_secrets(&out);
        crate::isolated_amplihack::assert_proc_root_honoured(&text(&out.stderr));
        // A rotate swap off a full login damps it at that whole second, and
        // only a reading strictly later may choose it again (#1870). The
        // fixture cannot read a login directly, so a run in the same second
        // would find the login stale and unknown. Waiting until the clock is
        // past the newest damping time keeps that timing out of every test
        // that swaps back. A one-shot rotate prints nothing to stdout, so
        // the ledger is the record of the swap.
        if args.starts_with(&["profile", "rotate"]) {
            self.wait_past_damping();
        }
        out
    }

    /// Waits until the wall clock is past every `swapped_away` time in the
    /// rotate ledger. A missing or damaged ledger (some tests damage it on
    /// purpose) has nothing to wait for.
    pub fn wait_past_damping(&self) {
        let newest = fs::read_to_string(self.rotate_dir().join("ledger.json"))
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .and_then(|l| {
                l["swapped_away"]
                    .as_object()
                    .and_then(|m| m.values().filter_map(|v| v.as_i64()).max())
            });
        if let Some(at) = newest {
            while unix_now() <= at {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
        }
    }

    pub fn ok(&self, args: &[&str]) -> Output {
        let out = self.run(args);
        assert!(
            out.status.success(),
            "`amplihack {}` failed: {}\nstdout: {}\nstderr: {}",
            args.join(" "),
            out.status,
            text(&out.stdout),
            text(&out.stderr),
        );
        out
    }

    /// Recorded environments of every `/usage` probe so far.
    pub fn probe_envs(&self) -> Vec<String> {
        self.records_named("env.")
            .into_iter()
            .map(|(_, body)| body)
            .collect()
    }

    /// How many `/usage` probes ran for profile `p`'s account so far.
    pub fn usage_probes(&self, p: &str) -> usize {
        self.records_named(&format!("env.{}.", email(p))).len()
    }

    /// Record files whose name starts with `prefix`, with their contents.
    fn records_named(&self, prefix: &str) -> Vec<(String, String)> {
        fs::read_dir(&self.records)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
            .filter(|(name, _)| name.starts_with(prefix))
            .map(|(name, path)| (name, fs::read_to_string(path).unwrap()))
            .collect()
    }

    /// Adds profile `p` with a login and an account, reading
    /// `session`/`week`; it is not counted in `assert_each_login_once`.
    pub fn add_logged_in(&self, p: &str, session: u32, week: u32) {
        self.ok(&["profile", "add", p]);
        private_file(
            &self.root.join(p).join(".claude.json"),
            &serde_json::json!({"oauthAccount": account_json(p)}).to_string(),
        );
        login(&self.slot(p));
        self.usage(p, session, week);
    }
}

/// Neither a token, a secret key, an account uuid nor an e-mail is printed.
pub fn assert_no_secrets(out: &Output) {
    for s in [text(&out.stdout), text(&out.stderr)] {
        assert_text_has_no_secrets(&s);
    }
}

pub fn assert_text_has_no_secrets(s: &str) {
    for secret in [
        "SENTINEL",
        "SECRET-KEY",
        "uuid-",
        "@example.com",
        "fake-rotation1753-",
        "fake-default1753-",
        "fake-task1753-",
    ] {
        assert!(!s.contains(secret), "secret {secret:?} printed: {s}");
    }
}

/// The documented log grammar: one-shot and `watch` lines start with a UTC
/// time; `--dry-run` lines do not. `switch <from>-><to>` is the line a
/// `profile switch` swap writes (issue #1691). Issue #3812 adds `switch
/// <name>: sign-in end not read: <cause>; the end was not checked`, written
/// when the switch could not read the target's sign-in end, with a hint that
/// names `profile usage --sign-in-ends` for a read the cache keeps. `reread:` lines (#1962) appear
/// when a reading goes stale, as on a loaded host (#2042); issue #3804 adds
/// the one that says what a live re-read returned. `affinity:` lines
/// (#2136) follow a swap that is not within one organisation; a profile with
/// no organisation record makes every swap to or from it `unresolved`.
///
/// Issue #2889: the live login's figures on a `cycle` or `swap` line end
/// `cached=<n>s` when the cycle decided on a reading taken before it began
/// measuring. Issue #3716: on a `cycle` line, a candidate whose figures come
/// from a reading the watch kept from an earlier cycle carries it too. The
/// `swap` line's target figures never do.
///
/// Issue #3916: `approvedAccountMoves:` lines give the pairs a write added
/// to one config folder, `$HOME` or `in profile <name>`, or why it added
/// none.
///
/// Issue #2909: `wake:` says why the watch loop stopped waiting. Its text is
/// fixed in `rotate/wake_msg.rs`; see "Rotate wake" in
/// docs/reference/profile-command.md.
///
/// Issue #3157: `shared live:` says when the watch starts whether the shared
/// record of each rotator's live login is on, and when a cycle decided again
/// because that record changed during its reads.
///
/// Issue #3997: `limit:` names a login a limit event handed to the cycle
/// counts as having no room for that cycle only.
/// Issue #3988: `credit link:` lines say where a move left its link and what
/// became of it; see "The credit link" in docs/reference/profile-command.md.
pub fn assert_log_grammar(line: &str, timed: bool) {
    let msg = if timed {
        let re = regex::Regex::new(r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z (.+)$").unwrap();
        let caps = re
            .captures(line)
            .unwrap_or_else(|| panic!("no timestamp: {line:?}"));
        caps.get(1).unwrap().as_str().to_string()
    } else {
        line.to_string()
    };
    let kinds = regex::Regex::new(
        r"^(cycle live=\S+( \S+:(s=\d+%,w=(\d+%|\?)(,cached=\d+s)?|failed|per-token|unknown, still running))?( \S+:(s=\d+%,w=(\d+%|\?)(,cached=\d+s)?( above ceiling \d+%)?|failed|per-token|unknown, (HTTP 429|HTTP 429 \(usage retry deadline not passed\)|not read after HTTP 429|not read by the cycle's deadline|not read after a stop request|transport|identity unavailable|timeout|still running|probe error)(, last s=\d+%,w=(\d+%|\?)(,cached=\d+s| \d+m ago)?)?))*|swap \S+->\S+ live (s=\d+% w=(\d+%|\?)( cached=\d+s)?|failed|unknown, still running) target s=\d+% w=(\d+%|\?)( last \d+m ago)?( target-week-end=\d{4}-\d{2}-\d{2}T\d{2}:\d{2}Z)? reason=(threshold|projected|upgrade|plan-room|failed-probe|overflow-in|overflow-out|limit-event)( unconfirmed \((HTTP 429|transport|identity unavailable|timeout|still running|probe error|old text|time limit), reading \d+s old\))?(; live \S+ has no room: ((spend|session|week|credit) limit|API key (exhausted|revoked|rate limited)|a limit) this cycle)?|stay: .+|reject: \S+ .+|stale live reading; re-read|switch \S+->\S+|switch \S+ into an empty ~/\.claude|switch \S+: sign-in end not read: .+; the end was not checked(; `amplihack profile usage --sign-in-ends` reads it again)?|ALERT: .+|recovery: (rolled back|finished) an interrupted swap \S+->\S+|recovery: (rolled back|finished) an interrupted move of \S+ into an empty ~/\.claude|skip: .+|change: \S+ \S+ -> \S+ by pid=\d+ ppid=\d+ parent=\x22[^\x22]*\x22( recipe_run=\S+)?( invocation=\S+)?|stop: signal received; cycle abandoned|idle: auto-switch is off|sessions archive: .+|reread: \S+ (reading stale .+; fresh .+|live (stored direct reading|direct re-read) ((exhausted )?s=\d+% w=(\d+%|\?)(\([^)]+\))?|failed|unknown, still running) observed (\d+|none)|(failed|limit reached|time limit reached); treated as unknown)|affinity: (crossing|unresolved) \S+->\S+: .+|wake: .+|limit: (login|API-key profile) \S+ hit its .+; no room this cycle|approvedAccountMoves( in profile \S+)?: (\d+ pair\(s\) added, \d+ already present|no pair added, .+)|shared live: .+|credit link: .+|would .+)$",
    )
    .unwrap();
    assert!(kinds.is_match(&msg), "line outside the grammar: {line:?}");
    assert_text_has_no_secrets(line);
}

/// Whether `pid` exists (a zombie counts until it is reaped).
pub fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only checks that the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Removes the probe hold marker when dropped, so a failing test never
/// leaves probes held.
pub struct ProbeHold(PathBuf);

impl Drop for ProbeHold {
    fn drop(&mut self) {
        remove_marker(&self.0);
    }
}

fn remove_marker(marker: &Path) {
    match fs::remove_file(marker) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            panic!("cannot remove {}: {e}", marker.display())
        }
        _ => {}
    }
}

fn unix_now() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after 1970");
    i64::try_from(d.as_secs()).expect("seconds fit in i64")
}

/// Loopback-only profile answers for the explicit fake moving identities.
fn direct_usage_file(email: &str) -> String {
    format!("{email}.direct.json")
}

fn retry_after_file(email: &str) -> String {
    format!("{email}.retry-after")
}

/// What [`Fixture::usage_direct`] set for the login in a token's `block`.
fn direct_answer(canned: &Path, block: &serde_json::Value) -> Option<serde_json::Value> {
    let email = block["emailAddress"].as_str().unwrap_or("");
    let raw = fs::read(canned.join(direct_usage_file(email))).ok()?;
    Some(serde_json::from_slice(&raw).expect("canned direct usage answer is JSON"))
}

/// Each connection is served on its own thread: a slow, silent or broken
/// client ends only its own connection (issue #1973). A `/usage` request
/// for a login with a canned direct answer gets that answer (issue #1962).
struct IdentityEndpoint {
    base: String,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<()>>,
    usage_requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}
impl IdentityEndpoint {
    fn new(canned: PathBuf) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let usage_requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let requests = usage_requests.clone();
        let worker = std::thread::spawn(move || {
            while !stopping.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let canned = canned.clone();
                        let requests = requests.clone();
                        std::thread::spawn(move || serve_identity(stream, &canned, &requests));
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(5));
                    }
                    // A connection that failed before it was accepted (for
                    // example reset by its client) concerns that client only.
                    Err(e) if e.kind() == std::io::ErrorKind::ConnectionAborted => {}
                    Err(e) => panic!("fake identity listener: {e}"),
                }
            }
        });
        Self {
            base,
            stop,
            worker: Some(worker),
            usage_requests,
        }
    }
}

/// [`Fixture::appear_at_identity_request`]: counts one identity request and,
/// on the named one, moves the file before that request is answered.
fn appear_when_due(canned: &Path) {
    let knob = canned.join(APPEAR);
    let Ok(text) = fs::read_to_string(&knob) else {
        return;
    };
    let mut lines = text.lines();
    let left: usize = lines.next().unwrap().parse().unwrap();
    let (from, to) = (lines.next().unwrap(), lines.next().unwrap());
    if left > 1 {
        fs::write(&knob, format!("{}\n{from}\n{to}\n", left - 1)).unwrap();
    } else {
        fs::rename(from, to).unwrap();
        fs::remove_file(&knob).unwrap();
    }
}

/// Answers one request. A read error, a timeout or an early end of input
/// ends this connection without an answer; a failed write is the client's
/// concern. Request data is never echoed.
fn serve_identity(
    stream: std::net::TcpStream,
    canned: &Path,
    requests: &std::sync::Mutex<Vec<String>>,
) {
    use std::io::{BufRead, Write};
    if stream.set_nonblocking(false).is_err() || stream.set_read_timeout(Some(CEILING)).is_err() {
        return;
    }
    let Ok(read_half) = stream.try_clone() else {
        return;
    };
    let mut reader = std::io::BufReader::new(read_half);
    let mut line = String::new();
    if !matches!(reader.read_line(&mut line), Ok(n) if n > 0) {
        return;
    }
    let profile = line.starts_with("GET /api/oauth/profile ");
    let usage = line.starts_with("GET /api/oauth/usage ");
    let mut block = None;
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => return,
            Ok(_) if line == "\r\n" => break,
            Ok(_) => {}
        }
        if let Some((k, v)) = line.split_once(':')
            && k.eq_ignore_ascii_case("authorization")
            && let Some(hex) = v.trim().strip_prefix("Bearer fake-rotation1753-")
        {
            let bytes: Option<Vec<u8>> = hex
                .as_bytes()
                .chunks_exact(2)
                .map(|b| {
                    std::str::from_utf8(b)
                        .ok()
                        .and_then(|h| u8::from_str_radix(h, 16).ok())
                })
                .collect();
            block = bytes.and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok());
        }
    }
    if profile {
        // The lock also keeps two requests from counting down at once.
        let _one = requests.lock().unwrap();
        appear_when_due(canned);
    }
    let direct = block
        .as_ref()
        .filter(|_| usage)
        .and_then(|b| direct_answer(canned, b));
    let retry_after = block
        .as_ref()
        .filter(|_| usage)
        .and_then(|b| b["emailAddress"].as_str())
        .and_then(|email| {
            requests.lock().unwrap().push(email.to_string());
            fs::read_to_string(canned.join(retry_after_file(email))).ok()
        });
    let (status, body) = match block {
        Some(b) if profile => (
            "200 OK",
            serde_json::json!({"account": {
                "uuid": b["accountUuid"], "email": b["emailAddress"]
            }, "organization": {"uuid": b["organizationUuid"]}}),
        ),
        Some(_) if retry_after.is_some() => ("429 Too Many Requests", serde_json::json!({})),
        // Issue #1962: a dry run has no `claude` fallback, so a test of its
        // decision sets the direct answer ([`Fixture::usage_direct`]).
        Some(_) if direct.is_some() => ("200 OK", direct.unwrap()),
        // Valid fake credentials use the existing canned Claude fallback. A
        // 401 would request a refresh and alter the profile directory even
        // during a dry-run measurement.
        Some(_) if usage => (
            "503 Service Unavailable",
            serde_json::json!({"error":"owned fake usage uses canned fallback"}),
        ),
        _ => ("401 Unauthorized", serde_json::json!({"error":"fake-only"})),
    };
    let body = body.to_string();
    let retry_header =
        retry_after.map_or_else(String::new, |value| format!("Retry-After: {value}\r\n"));
    let response = format!(
        "HTTP/1.1 {status}\r\n{retry_header}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = stream;
    // A failed write means the client has gone; it ends only this
    // connection, and the client sees no answer.
    if let Err(e) = stream.write_all(response.as_bytes()) {
        eprintln!(
            "fake identity endpoint: client gone before the answer: {}",
            e.kind()
        );
    }
}

impl Drop for IdentityEndpoint {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        if let Some(worker) = self.worker.take()
            && let Err(e) = worker.join()
            && !std::thread::panicking()
        {
            std::panic::resume_unwind(e);
        }
    }
}

/// Issue #2095: on drop an armed fixture closes the write end of its
/// lifetime pipe, then waits with no time limit for the rotator its pid file
/// names to exit, so the temporary HOME is never removed under a running
/// rotator. The wait applies only to a process that is this fixture's armed
/// rotator: the pid is checked through a pidfd and an exact `HOME=` and
/// lifetime-variable entry in its environment. Sends no signal and never
/// panics; any failure skips the wait. The wait is Linux-only (pidfd and
/// `/proc`); elsewhere the drop only closes the write end.
impl Drop for Fixture {
    fn drop(&mut self) {
        let Some(life) = self.lifetime.as_mut() else {
            return;
        };
        drop(life.writer.take());
        #[cfg(target_os = "linux")]
        self.wait_for_armed_rotator();
    }
}

#[cfg(target_os = "linux")]
impl Fixture {
    /// The Linux part of [`Drop`]: waits with no time limit for this
    /// fixture's own armed rotator to exit. Prints one line, naming no pid or
    /// path, if the wait itself fails.
    fn wait_for_armed_rotator(&self) {
        let Some(fd) = self.lifetime_fd() else {
            return;
        };
        let Ok(raw) = fs::read_to_string(self.rotate_dir().join("rotate.pid")) else {
            return;
        };
        let Ok(pid) = raw.trim().parse::<i32>() else {
            return;
        };
        if pid <= 1 || pid == std::process::id() as i32 {
            return;
        }
        let Some(pidfd) = pidfd_open(pid) else {
            return;
        };
        if !armed_by(pid, &self.home, fd) {
            return;
        }
        if !pidfd_exited(&pidfd, true) {
            eprintln!(
                "profile_rotate fixture: could not wait for its rotator to exit; \
                 HOME may be removed under it"
            );
        }
    }
}

/// A pidfd for `pid`; `None` when it has gone (ESRCH) or cannot be opened.
#[cfg(target_os = "linux")]
pub fn pidfd_open(pid: i32) -> Option<OwnedFd> {
    if pid <= 1 {
        return None;
    }
    // SAFETY: pidfd_open takes a pid and flags and returns a new fd or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        return None;
    }
    // SAFETY: the syscall just returned this fd, which nothing else owns.
    Some(unsafe { OwnedFd::from_raw_fd(fd as RawFd) })
}

/// Whether the process behind `pidfd` has exited. With `block` waits with
/// no time limit (`poll` timeout -1); without it only looks (timeout 0).
/// Retries on EINTR only; another `poll` error counts as not exited.
#[cfg(target_os = "linux")]
pub fn pidfd_exited(pidfd: &OwnedFd, block: bool) -> bool {
    let mut p = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    loop {
        // SAFETY: one valid pollfd for an fd `pidfd` keeps open.
        let n = unsafe { libc::poll(&mut p, 1, if block { -1 } else { 0 }) };
        if n >= 0 {
            return n > 0 && p.revents & libc::POLLIN != 0;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return false;
        }
    }
}

/// Sends `sig` to the process behind `pidfd`, which cannot be a reused pid.
#[cfg(target_os = "linux")]
pub fn pidfd_signal(pidfd: &OwnedFd, sig: i32) -> std::io::Result<()> {
    // SAFETY: pidfd_send_signal with a valid pidfd, a null siginfo and no
    // flags signals only the process the pidfd refers to.
    let rc = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd.as_raw_fd(),
            sig,
            std::ptr::null::<libc::siginfo_t>(),
            0,
        )
    };
    if rc == -1 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Whether `/proc/<pid>/environ` holds every one of `entries` as a whole
/// NUL-separated entry, compared as bytes. The environment is never printed.
#[cfg(target_os = "linux")]
pub fn environ_has(pid: i32, entries: &[&[u8]]) -> bool {
    let Ok(environ) = fs::read(format!("/proc/{pid}/environ")) else {
        return false;
    };
    entries
        .iter()
        .all(|want| environ.split(|b| *b == 0).any(|e| e == *want))
}

/// The exact `HOME=<home>` entry of a process started with that HOME.
#[cfg(target_os = "linux")]
pub fn home_entry(home: &Path) -> Vec<u8> {
    let mut entry = b"HOME=".to_vec();
    entry.extend_from_slice(home.as_os_str().as_bytes());
    entry
}

/// Whether process `pid` holds exactly `HOME=<home>` and
/// `<LIFETIME_FD_ENV>=<fd>` in its environment.
#[cfg(target_os = "linux")]
fn armed_by(pid: i32, home: &Path, fd: RawFd) -> bool {
    let want_fd = format!("{LIFETIME_FD_ENV}={fd}").into_bytes();
    environ_has(pid, &[&home_entry(home), &want_fd])
}
