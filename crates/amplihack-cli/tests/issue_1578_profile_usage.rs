//! Issue #1578: `amplihack profile usage` shows each profile's session and
//! weekly usage, orders rows by capacity, marks the default and leases, and
//! refreshes auto-switch's `usage.json`.
//!
//! Runs the real `amplihack` binary with an isolated `HOME` and profile root.
//! A fake `claude` (via `AMPLIHACK_CLAUDE_BINARY_PATH`) answers `--version`,
//! records its arguments and `CLAUDE_CONFIG_DIR`, and prints canned `/usage`
//! output chosen by the profile directory's name (`.claude` when the
//! variable is unset, as for a login live in `~/.claude`). Reset texts are generated
//! here, relative to the real clock, in zone `UTC`, so nothing depends on the
//! host's zone, the year, or GNU `date`.

#![cfg(unix)]

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::profile_default::set_default;
use crate::support::wait::{output_within, wait_until};
use chrono::{Datelike, Timelike};
use std::collections::BTreeSet;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{SystemTime, UNIX_EPOCH};

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}

fn executable(path: &Path, body: &str) {
    crate::support::exec_stub::write_executable(path, body, 0o755);
}

fn private_file(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

/// `Oct 16, 4:50pm (UTC)`, the way Claude Code prints a reset.
fn reset_text(t: i64) -> String {
    let d = chrono::DateTime::from_timestamp(t, 0).unwrap();
    let (pm, h) = d.hour12();
    let ampm = if pm { "pm" } else { "am" };
    let time = match d.minute() {
        0 => format!("{h}{ampm}"),
        m => format!("{h}:{m:02}{ampm}"),
    };
    format!("{} {}, {time} (UTC)", d.format("%b"), d.day())
}

/// Records its arguments and directory; `<p>.slow` makes it sleep in a child
/// process (not `exec`), so a grandchild keeps the pipes open after a kill.
/// An executable `<p>.hook` runs during the probe (test-only).
///
/// Issue #1698: the usage request (`--input-format` in argv) writes
/// `asked.<p>` on entry and is answered only when `<p>.json` or the FIFO
/// `<p>.held` exists: the fake records its arguments and stdin, sleeps for the
/// seconds in `<p>.wait` if present, then prints a 16 KiB `system` line and
/// the canned answer. With `<p>.held` and no `<p>.json` yet, it first writes
/// `held.<p>` and waits for the test to send the answer's path down the FIFO.
/// Without either file it exits 1 at once, so the probe falls back to `/usage`.
/// With `$CANNED/marks`, the `/usage` path appends `S <p>` and `E <p>` around
/// a 0.5 s sleep. After a successful sleep of `.wait` or `.slow` it writes
/// `slept.<p>`, which a probe that is ended at its deadline never does.
/// Issue #3750: `auth status`, the sign-in end read, exits 1 at once
/// (`unknown`) and is not recorded as a start.
const FAKE_CLAUDE: &str = r#"#!/bin/sh
case "$1 $2" in "auth status") exit 1 ;; esac
case "$1" in
  --version) echo '2.1.319 (Claude Code)'; exit 0 ;;
esac
p=$(basename "${CLAUDE_CONFIG_DIR:-$HOME/.claude}")
case " $* " in
  *" --input-format "*)
    echo > "$RECORD_DIR/asked.$p"
    [ -f "$CANNED/$p.json" ] || [ -p "$CANNED/$p.held" ] || exit 1
    printf '%s\n' "$#" "$@" > "$RECORD_DIR/args-request.$p"
    cat > "$RECORD_DIR/stdin.$p"
    if [ -f "$CANNED/$p.wait" ]; then
      sleep "$(cat "$CANNED/$p.wait")" || exit 1
      echo > "$RECORD_DIR/slept.$p"
    fi
    answer="$CANNED/$p.json"
    if [ -p "$CANNED/$p.held" ] && [ ! -f "$answer" ]; then
      echo > "$RECORD_DIR/held.$p"
      answer=
      read -r answer < "$CANNED/$p.held" || exit 1
    fi
    printf '{"type":"system","subtype":"init","note":"SYSTEM-LINE-MARKER-1698","pad":"%s"}\n' "$(head -c 16384 /dev/zero | tr '\0' x)"
    cat "$answer"
    exit 0 ;;
esac
printf '%s\n' "$#" "$@" > "$RECORD_DIR/args.$p"
printf 'CLAUDE_CONFIG_DIR=%s\n' "$CLAUDE_CONFIG_DIR" > "$RECORD_DIR/env.$p"
if [ -f "$CANNED/marks" ]; then
  echo "S $p" >> "$RECORD_DIR/marks"
  sleep 0.5
  echo "E $p" >> "$RECORD_DIR/marks"
fi
if [ -f "$CANNED/$p.slow" ]; then
  sleep 30 || exit 1
  echo > "$RECORD_DIR/slept.$p"
fi
[ -x "$CANNED/$p.hook" ] && "$CANNED/$p.hook"
[ -f "$CANNED/$p.err" ] && cat "$CANNED/$p.err" >&2
[ -f "$CANNED/$p.out" ] && cat "$CANNED/$p.out"
exit 0
"#;

const BANNER: &str = "You are currently using your subscription to power your Claude Code usage";
const STDERR_MARKER: &str = "RAW-STDERR-MARKER-1578";

struct Fixture {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    root: PathBuf,
    records: PathBuf,
    canned: PathBuf,
    work: PathBuf,
    tools: PathBuf,
    /// Minute-aligned "now" the canned reset texts are relative to.
    base: i64,
}

impl Fixture {
    /// An empty profile root.
    fn empty() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let root = home.join("profiles");
        let records = tmp.path().join("records");
        let canned = tmp.path().join("canned");
        let work = tmp.path().join("work");
        let tools = tmp.path().join("tools");
        // Issue #1974: with the shared folder present, `profile add` links
        // each profile's `projects` to it, as on a real host, so on a host
        // with a usable `bwrap` every probe here runs through the sandbox.
        for d in [
            &home.join(".claude/projects"),
            &records,
            &canned,
            &work,
            &tools,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        executable(&tools.join("claude"), FAKE_CLAUDE);
        let t = now();
        Self {
            _tmp: tmp,
            home,
            root,
            records,
            canned,
            work,
            tools,
            base: t - t % 60,
        }
    }

    /// Profiles a (20/30, plus a model line), b (100% session), c (5/10, the
    /// default) and d (not logged in). Without `lease`, auto-switch is not
    /// set up; with it, the ledger says directory `a` holds `d`'s login.
    fn new(lease: bool) -> Self {
        let mut f = Self::empty();
        for p in ["a", "b", "c", "d"] {
            f.ok(&["profile", "add", p]);
        }
        f.root = f.root.canonicalize().unwrap();
        set_default(&f.root, "c");
        let (h, w) = (f.base + 2 * 3600, f.base + 3 * 86_400);
        f.canned(
            "a",
            &format!(
                "{BANNER}\n\nCurrent session: 20% used · resets {}\n\
                 Current week (all models): 30% used · resets {}\n\
                 Current week (Fable): 0% used · resets {}\n\n\
                 What's contributing to your limits usage?\n",
                reset_text(h),
                reset_text(w),
                reset_text(w)
            ),
        );
        fs::write(f.canned.join("a.err"), format!("{STDERR_MARKER}\n")).unwrap();
        f.canned(
            "b",
            &format!(
                "{BANNER}\n\nCurrent session: 100% used · resets {}\n\
                 Current week (all models): 68% used · resets {}\n",
                reset_text(f.base + 3600),
                reset_text(w)
            ),
        );
        f.canned(
            "c",
            &format!(
                "{BANNER}\n\nCurrent session: 5% used · resets {}\n\
                 Current week (all models): 10% used · resets {}\n",
                reset_text(f.base + 4 * 3600),
                reset_text(w)
            ),
        );
        f.canned("d", "Not logged in · Please run /login\n");
        for p in ["a", "b", "c", "d"] {
            private_file(
                &f.root.join(p).join(".credentials.json"),
                &format!("{{\"claudeAiOauth\":{{\"accessToken\":\"SENTINEL-TOKEN-{p}\"}}}}"),
            );
        }
        set_default(&f.root, "c");
        if lease {
            let state = f.state();
            fs::create_dir_all(&state).unwrap();
            fs::set_permissions(&state, fs::Permissions::from_mode(0o700)).unwrap();
            private_file(
                &state.join("ledger.json"),
                &serde_json::json!({
                    "version": 1,
                    "hosts": {"a": {"live": "d", "swapped_at": now() - 1000, "pre_swap_fingerprint": null}}
                })
                .to_string(),
            );
        }
        f
    }

    /// Adds profile `p` with a login file, so its direct read fails at the
    /// test guard and it goes to the fake `claude` like a, b, c and d.
    /// Issue #2271: a profile with no login file starts no `claude`.
    fn add_logged_in(&self, p: &str) {
        self.ok(&["profile", "add", p]);
        private_file(
            &self.root.join(p).join(".credentials.json"),
            &format!("{{\"claudeAiOauth\":{{\"accessToken\":\"SENTINEL-TOKEN-{p}\"}}}}"),
        );
    }

    fn canned(&self, p: &str, stdout: &str) {
        fs::write(self.canned.join(format!("{p}.out")), stdout).unwrap();
    }

    /// Makes the fake answer `p`'s usage request with `line` (issue #1698).
    fn answers(&self, p: &str, line: &str) {
        fs::write(self.canned.join(format!("{p}.json")), format!("{line}\n")).unwrap();
    }

    fn recorded(&self, file: &str) -> Option<String> {
        match fs::read_to_string(self.records.join(file)) {
            Ok(text) => Some(text),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => panic!("reading the record {file}: {e}"),
        }
    }

    fn state(&self) -> PathBuf {
        self.root.join(".auto-switch.d")
    }

    fn cmd(&self, args: &[&str]) -> Command {
        let mut c = crate::isolated_amplihack::isolated(amplihack_bin());
        c.args(args)
            .current_dir(&self.work)
            .env("TMPDIR", std::env::temp_dir())
            .env(
                "PATH",
                format!("{}:/usr/local/bin:/usr/bin:/bin", self.tools.display()),
            )
            .env("HOME", &self.home)
            // Issue #2001: never read a Codex account here.
            // Outside HOME: the empty-root line names the root, and the
            // output must not name HOME.
            .env(
                "CODEX_PROFILES_ROOT",
                self.home.with_file_name("no-codex-profiles"),
            )
            .env("CODEX_BIN", self.home.join("no-codex"))
            .env("AMPLIHACK_CLAUDE_BINARY_PATH", self.tools.join("claude"))
            .env("RECORD_DIR", &self.records)
            .env("CANNED", &self.canned)
            .env("AMPLIHACK_NONINTERACTIVE", "1")
            .env("AMPLIHACK_NO_FRESHNESS_CHECK", "1")
            .env("AMPLIHACK_SKIP_AUTO_INSTALL", "1")
            .env("AMPLIHACK_SKIP_POWER_STEERING", "1")
            // Issue #1844: these tests read through `claude`; a reading an
            // earlier command recorded must not stand in as a passive one.
            .env("AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS", "0")
            .env("AMPLIHACK_SKIP_REFLECTION", "1")
            .env("AMPLIHACK_CLAUDE_PROFILE_ROOT", &self.root);
        c
    }

    fn run(&self, args: &[&str]) -> Output {
        self.cmd(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> Output {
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

    fn json(&self, args: &[&str]) -> (Vec<serde_json::Value>, String) {
        let out = self.ok(args);
        assert_no_secrets(&out);
        let stdout = text(&out.stdout);
        let v: serde_json::Value = serde_json::from_str(&stdout)
            .unwrap_or_else(|e| panic!("stdout must be only JSON ({e}): {stdout:?}"));
        (
            v.as_array().expect("a JSON array").clone(),
            text(&out.stderr),
        )
    }

    fn usage_json(&self) -> Option<serde_json::Value> {
        let path = self.state().join("usage.json");
        let raw = fs::read_to_string(&path).ok()?;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "usage.json must stay private");
        Some(serde_json::from_str(&raw).unwrap())
    }

    fn probed(&self) -> BTreeSet<String> {
        fs::read_dir(&self.records)
            .unwrap()
            .filter_map(|e| {
                let name = e.unwrap().file_name().to_string_lossy().to_string();
                name.strip_prefix("args.").map(str::to_string)
            })
            .collect()
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).to_string()
}

/// Data rows of the table: lines after the header that start a row (not
/// indented raw text, and not the `times:` and `order:` footer lines).
fn table_rows(stdout: &str) -> Vec<&str> {
    let mut lines = stdout.lines();
    let header = lines.next().unwrap_or_default();
    assert!(header.starts_with("PROFILE"), "header first: {stdout}");
    // The capacity summary (issue #1797) follows the table.
    lines
        // Issue #3750: the `sign-in ends:` section follows the rows.
        .take_while(|l| *l != "sign-in ends:")
        .take_while(|l| !l.starts_with("weekly headroom "))
        // The Codex block (issue #2001) is printed last.
        .take_while(|l| !l.starts_with("Codex: ") && !l.starts_with("Codex accounts under "))
        .filter(|l| !l.starts_with(' ') && !l.is_empty())
        .filter(|l| !l.starts_with("times: ") && !l.starts_with("order: "))
        .collect()
}

const ORDER_LINE: &str =
    "order: rotator pick (most room in the worse of session and week, then name)";

fn first_word(l: &str) -> &str {
    l.split_whitespace().next().unwrap_or_default()
}

fn names(rows: &[serde_json::Value]) -> Vec<&str> {
    rows.iter()
        .map(|r| r["profile"].as_str().unwrap())
        .collect()
}

/// No login token and nothing from the rotator's ledger beyond the name.
fn assert_no_secrets(out: &Output) {
    for s in [text(&out.stdout), text(&out.stderr)] {
        for secret in ["SENTINEL", "SECRET-HASH"] {
            assert!(!s.contains(secret), "secret {secret:?} printed: {s}");
        }
    }
}

/// The `note:` lines on stderr, less the probe-sandbox note for a host
/// without a usable `bwrap` (issue #1974), which is printed in every output
/// mode. The profiles here have a resolvable `projects` link, so the note
/// for an unresolved folder is never allowed: it would mean the sandbox was
/// skipped for a reason other than the host.
fn notes_other_than_sandbox(stderr: &str) -> Vec<&str> {
    const PREFIX: &str = "note: usage probes run claude with --no-session-persistence only: ";
    stderr
        .lines()
        .filter(|l| l.contains("note:"))
        .filter(|l| {
            !matches!(
                l.strip_prefix(PREFIX),
                Some("bwrap not found" | "bwrap refused")
            )
        })
        .collect()
}

fn warning_lines(stderr: &str) -> Vec<&str> {
    stderr
        .lines()
        .filter(|l| l.starts_with("warning:"))
        .collect()
}

// ---------------------------------------------------------------------------

#[test]
fn table_orders_by_capacity_marks_default_and_leases_and_hides_raw_text() {
    let f = Fixture::new(true);
    let out = f.ok(&["profile", "usage", "--table"]);
    let stdout = text(&out.stdout);
    let rows = table_rows(&stdout);
    assert_eq!(
        rows.iter().map(|l| first_word(l)).collect::<Vec<_>>(),
        ["c", "a", "b", "d"],
        "{stdout}"
    );
    assert!(
        rows[0].split_whitespace().nth(1) == Some("*"),
        "default marked: {stdout}"
    );
    assert!(rows[1].contains("hosts:d"), "a holds d's login: {stdout}");
    assert!(rows[3].contains("leased→a"), "d is lent to a: {stdout}");
    assert!(rows[2].contains("session_exhausted") && rows[2].contains("100%"));
    assert!(
        rows[2].contains(&reset_text(f.base + 3600)),
        "b shows when it is back: {stdout}"
    );
    assert!(rows[3].contains("not_logged_in"));
    assert!(!stdout.contains("Fable"), "model lines are JSON-only");

    let all = format!("{stdout}{}", text(&out.stderr));
    assert!(
        !all.contains(BANNER) && !all.contains(STDERR_MARKER),
        "raw text without --raw: {all}"
    );
    assert!(
        !all.contains("Not logged in"),
        "raw text without --raw: {all}"
    );
    assert_no_secrets(&out);

    for p in ["a", "b", "c", "d"] {
        let args = fs::read_to_string(f.records.join(format!("args.{p}"))).unwrap();
        assert_eq!(
            args, "3\n-p\n/usage\n--no-session-persistence\n",
            "exactly `claude -p /usage` for {p}"
        );
        let env = fs::read_to_string(f.records.join(format!("env.{p}"))).unwrap();
        assert_eq!(
            env,
            format!("CLAUDE_CONFIG_DIR={}\n", f.root.join(p).display())
        );
    }
    // Issue #1974: each profile's `projects` resolves, so the only allowed
    // fallback is a host without a usable `bwrap`; with one, the probes ran
    // through it and nothing is noted.
    let stderr = text(&out.stderr);
    assert!(notes_other_than_sandbox(&stderr).is_empty(), "{stderr}");
    if bwrap_usable() {
        assert!(!stderr.contains("note: usage probes"), "{stderr}");
    }
}

/// Whether `bwrap --dev-bind / / true` succeeds here, as the probe checks.
fn bwrap_usable() -> bool {
    Command::new("bwrap")
        .args(["--dev-bind", "/", "/", "--", "true"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn raw_shows_what_claude_printed() {
    let f = Fixture::new(true);
    let out = f.ok(&["profile", "usage", "--table", "--raw"]);
    let stdout = text(&out.stdout);
    assert!(stdout.contains("  raw stdout:"), "{stdout}");
    assert!(stdout.contains("  raw stderr:"), "{stdout}");
    assert!(stdout.contains(BANNER), "{stdout}");
    assert!(stdout.contains(STDERR_MARKER), "{stdout}");
    assert_eq!(
        table_rows(&stdout)
            .iter()
            .map(|l| first_word(l))
            .collect::<Vec<_>>(),
        ["c", "a", "b", "d"]
    );
    assert_no_secrets(&out);
}

#[test]
fn json_has_the_documented_shape_and_order() {
    let f = Fixture::new(true);
    let (rows, stderr) = f.json(&["profile", "usage", "--json"]);
    assert_eq!(names(&rows), ["c", "a", "b", "d"]);
    let states: Vec<&str> = rows.iter().map(|r| r["state"].as_str().unwrap()).collect();
    assert_eq!(states, ["ok", "ok", "session_exhausted", "not_logged_in"]);

    let (c, a, b, d) = (&rows[0], &rows[1], &rows[2], &rows[3]);
    assert_eq!(c["default"], true);
    assert_eq!(a["default"], false);
    assert_eq!(a["account"], "d");
    assert_eq!(a["leased_to"], serde_json::Value::Null);
    for r in &rows {
        assert_eq!(r["live_in"], serde_json::Value::Null, "{r}");
    }
    assert_eq!(d["account"], "d");
    assert_eq!(d["leased_to"], "a");
    assert_eq!(a["session"]["used_percentage"], 20.0);
    assert_eq!(a["session"]["resets_text"], reset_text(f.base + 2 * 3600));
    assert_eq!(a["session"]["resets_at"], f.base + 2 * 3600);
    assert_eq!(a["week_all"]["label"], "all models");
    assert_eq!(a["week_all"]["resets_at"], f.base + 3 * 86_400);
    assert_eq!(a["week_models"][0]["label"], "Fable");
    assert_eq!(b["session"]["resets_at"], f.base + 3600);
    assert_eq!(d["session"], serde_json::Value::Null);
    assert_eq!(d["week_models"], serde_json::json!([]));
    for r in &rows {
        assert!(r.get("raw").is_none(), "no raw key without --raw: {r}");
        assert_eq!(r["error"], serde_json::Value::Null);
    }
    assert!(
        notes_other_than_sandbox(&stderr).is_empty(),
        "--json prints no note: {stderr}"
    );

    let (rows, _) = f.json(&["profile", "usage", "--json", "--raw"]);
    assert!(rows[1]["raw"]["stdout"].as_str().unwrap().contains(BANNER));
    assert!(
        rows[1]["raw"]["stderr"]
            .as_str()
            .unwrap()
            .contains(STDERR_MARKER)
    );
}

#[test]
fn named_profiles_keep_the_usual_order_and_are_probed_once() {
    let f = Fixture::new(false);
    let (rows, _) = f.json(&["profile", "usage", "--json", "b", "c", "b"]);
    assert_eq!(names(&rows), ["c", "b"]);
    assert_eq!(
        f.probed(),
        BTreeSet::from(["b".to_string(), "c".to_string()])
    );
}

#[test]
fn usage_record_is_refreshed_under_the_live_account() {
    let f = Fixture::new(true);
    assert!(f.usage_json().is_none());
    let t0 = now();
    f.ok(&["profile", "usage"]);
    let u = f.usage_json().expect("usage.json written");
    assert_eq!(u["version"], 1);
    let accounts = u["accounts"].as_object().unwrap();
    let keys: BTreeSet<&str> = accounts.keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        BTreeSet::from(["b", "c", "d"]),
        "a's numbers belong to d; d's own row is not logged in"
    );
    for (name, reading) in accounts {
        let fields: BTreeSet<&str> = reading
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert!(
            fields.is_subset(&BTreeSet::from([
                "five_hour",
                "seven_day",
                "observed_at",
                "source",
                "week_models"
            ])),
            "{name}: {fields:?}"
        );
        assert_eq!(reading["source"], "statusline", "{name}");
        assert!(reading["observed_at"].as_i64().unwrap() >= t0, "{name}");
    }
    let d = &accounts["d"];
    assert_eq!(d["five_hour"]["used_percentage"], 20.0);
    assert_eq!(d["five_hour"]["resets_at"], f.base + 2 * 3600);
    assert_eq!(d["seven_day"]["used_percentage"], 30.0);
    assert_eq!(d["seven_day"]["resets_at"], f.base + 3 * 86_400);
    assert_eq!(d["week_models"][0]["label"], "Fable");
    assert_eq!(d["week_models"][0]["used_percentage"], 0.0);
    assert_eq!(d["week_models"][0]["resets_at"], f.base + 3 * 86_400);
    assert!(d["week_models"][0]["observed_at"].as_i64().unwrap() >= t0);
    assert_eq!(accounts["b"]["five_hour"]["used_percentage"], 100.0);
    assert_eq!(accounts["c"]["five_hour"]["used_percentage"], 5.0);
    assert_eq!(accounts["c"]["seven_day"]["used_percentage"], 10.0);
}

#[test]
fn not_set_up_records_nothing_and_says_so_only_in_table_mode() {
    let f = Fixture::new(false);
    let out = f.ok(&["profile", "usage"]);
    assert!(
        text(&out.stderr).contains("note: auto-switch not set up; usage record not updated"),
        "{}",
        text(&out.stderr)
    );
    assert!(!f.state().exists(), "no auto-switch state created");
    let (_, stderr) = f.json(&["profile", "usage", "--json"]);
    assert!(notes_other_than_sandbox(&stderr).is_empty(), "{stderr}");
    assert!(!f.state().exists());
}

#[test]
fn an_env_credential_skips_recording_and_is_named_not_echoed() {
    let f = Fixture::new(true);
    let out = f
        .cmd(&["profile", "usage", "--table"])
        .env("ANTHROPIC_API_KEY", ENV_KEY_VALUE)
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(table_rows(&text(&out.stdout)).len(), 4, "rows still shown");
    assert!(
        text(&out.stderr)
            .contains("auto-switch: ANTHROPIC_API_KEY is set; usage record not updated"),
        "{}",
        text(&out.stderr)
    );
    assert!(f.usage_json().is_none(), "nothing recorded");
    assert_no_secrets(&out);
    for stream in [&out.stdout, &out.stderr] {
        assert!(!text(stream).contains(ENV_KEY_VALUE), "value echoed");
    }
}

#[test]
fn an_env_credential_is_warned_about_even_without_auto_switch() {
    let f = Fixture::new(false);
    for args in [&["profile", "usage"][..], &["profile", "usage", "--json"]] {
        let out = f
            .cmd(args)
            .env("ANTHROPIC_API_KEY", ENV_KEY_VALUE)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        assert!(
            text(&out.stderr).contains(
                "warning: ANTHROPIC_API_KEY is set; claude may report that credential's usage, not each profile's"
            ),
            "{args:?}: {}",
            text(&out.stderr)
        );
        assert!(!f.state().exists(), "no auto-switch state created");
        for stream in [&out.stdout, &out.stderr] {
            assert!(!text(stream).contains(ENV_KEY_VALUE), "value echoed");
        }
    }
}

/// Plain words, so secret scanners do not mistake the test value for a key.
const ENV_KEY_VALUE: &str = "value-of-the-env-key";

#[test]
fn a_slow_profile_times_out_without_holding_up_the_others() {
    let f = Fixture::new(false);
    f.add_logged_in("e");
    fs::write(f.canned.join("e.slow"), "").unwrap();
    f.canned("e", "Current session: 1% used · resets 4pm (UTC)\n");
    // Only `e` may race the 2 s deadline: `a` is answered from a passive
    // reading and starts no `claude`. The reading is dated now, as the product
    // judges its age by the real clock, and stays fresh for 600 s, the
    // ceiling at which `output_within` gives up on the command.
    fs::create_dir_all(f.state()).unwrap();
    fs::set_permissions(f.state(), fs::Permissions::from_mode(0o700)).unwrap();
    let observed = now();
    private_file(
        &f.state().join("usage.json"),
        &serde_json::json!({"version": 1, "accounts": {"a": {
            "five_hour": {"used_percentage": 20, "resets_at": observed + 2 * 3600},
            "seven_day": {"used_percentage": 30, "resets_at": observed + 3 * 86_400},
            "observed_at": observed,
            "source": "statusline",
        }}})
        .to_string(),
    );
    let args = [
        "profile",
        "usage",
        "--json",
        "--timeout-secs",
        "2",
        "a",
        "e",
    ];
    let mut cmd = f.cmd(&args);
    cmd.env("AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS", "600");
    let out = output_within("profile usage", &mut cmd);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_no_secrets(&out);
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(f.recorded("asked.a"), None, "`a` must get no request");
    assert_eq!(f.recorded("args.a"), None, "`a` must start no claude");
    assert_eq!(f.recorded("slept.e"), None, "the slow probe was waited out");
    assert_eq!(names(&rows), ["a", "e"]);
    assert_eq!(rows[0]["state"], "ok");
    assert_eq!(rows[1]["state"], "timeout");
    assert_eq!(rows[1]["session"], serde_json::Value::Null);
}

#[test]
fn timeout_env_is_honoured_and_a_bad_value_warns() {
    let f = Fixture::new(false);
    f.add_logged_in("e");
    fs::write(f.canned.join("e.slow"), "").unwrap();
    let out = f
        .cmd(&["profile", "usage", "--json", "e"])
        .env("AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["state"], "timeout", "{rows:?}");
    assert_eq!(f.recorded("slept.e"), None, "the slow probe was waited out");

    let out = f
        .cmd(&["profile", "usage", "--json", "c"])
        .env("AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS", "soon")
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(
        text(&out.stderr).contains("warning: ignored AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_bad_parallel_value_warns_and_every_profile_is_still_probed() {
    // Issue #1698: the variable is set on the child only.
    let f = Fixture::new(false);
    let out = f
        .cmd(&["profile", "usage", "--json"])
        .env("AMPLIHACK_PROFILE_USAGE_PARALLEL", "lots")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stderr = text(&out.stderr);
    let warning = warning_lines(&stderr)
        .into_iter()
        .find(|l| l.contains("AMPLIHACK_PROFILE_USAGE_PARALLEL"))
        .unwrap_or_else(|| panic!("no parallel warning: {stderr}"));
    assert!(
        warning.starts_with(
            "warning: ignored AMPLIHACK_PROFILE_USAGE_PARALLEL \"lots\" (use 1 to 16); using "
        ),
        "{warning}"
    );
    let n: usize = warning.rsplit(' ').next().unwrap().parse().unwrap();
    assert!((2..=4).contains(&n), "derived bound {n}");
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert!(!rows.is_empty());
}

#[test]
fn a_valid_or_empty_parallel_value_prints_no_warning() {
    let f = Fixture::new(false);
    for v in ["1", "16", ""] {
        let out = f
            .cmd(&["profile", "usage", "--json"])
            .env("AMPLIHACK_PROFILE_USAGE_PARALLEL", v)
            .output()
            .unwrap();
        assert!(out.status.success(), "{v:?}: {}", text(&out.stderr));
        assert!(
            !text(&out.stderr).contains("AMPLIHACK_PROFILE_USAGE_PARALLEL"),
            "{v:?}: {}",
            text(&out.stderr)
        );
    }
}

#[test]
fn a_timed_out_profile_is_timeout_in_the_table_never_a_percentage() {
    let f = Fixture::new(false);
    f.add_logged_in("e");
    fs::write(f.canned.join("e.slow"), "").unwrap();
    f.canned("e", "Current session: 100% used · resets 4pm (UTC)\n");
    let out = f
        .cmd(&["profile", "usage", "--table", "e"])
        .env("AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS", "1")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stdout = text(&out.stdout);
    let row = table_rows(&stdout)
        .into_iter()
        .find(|l| first_word(l) == "e")
        .unwrap_or_else(|| panic!("no row for e: {stdout}"));
    assert!(row.split_whitespace().any(|w| w == "timeout"), "{row}");
    assert!(!row.contains('%'), "{row}");
}

#[test]
fn a_refused_profile_directory_is_an_error_row_not_a_failure() {
    let f = Fixture::new(false);
    fs::set_permissions(f.root.join("b"), fs::Permissions::from_mode(0o755)).unwrap();
    let out = f.ok(&["profile", "usage", "--json"]);
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(names(&rows), ["c", "a", "d", "b"], "error rows sort last");
    assert_eq!(rows[3]["state"], "error");
    assert_eq!(rows[3]["error"], "profile directory refused");
    assert!(
        text(&out.stderr).contains("warning: profile \"b\": profile directory refused"),
        "{}",
        text(&out.stderr)
    );
    assert!(
        !f.probed().contains("b"),
        "a refused directory is never spawned"
    );
}

#[test]
fn setup_failures_exit_non_zero_before_probing() {
    let f = Fixture::new(false);
    for (args, needle) in [
        (vec!["profile", "usage", "../x"], "invalid profile name"),
        (vec!["profile", "usage", "a", "nosuch"], "not found"),
    ] {
        let out = f.run(&args);
        let stderr = text(&out.stderr);
        assert_eq!(out.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(
            stderr.contains(needle) && stderr.contains("hint:"),
            "{args:?}: {stderr}"
        );
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(f.probed().is_empty(), "{args:?}: nothing probed");
    }
    for bad in ["0", "601", "soon"] {
        let out = f.run(&["profile", "usage", "--timeout-secs", bad]);
        assert_eq!(out.status.code(), Some(2), "--timeout-secs {bad}");
    }
    assert!(f.probed().is_empty());

    let empty = tempfile::tempdir().unwrap();
    let out = f
        .cmd(&["profile", "usage"])
        .env("AMPLIHACK_CLAUDE_BINARY_PATH", empty.path().join("claude"))
        .env("PATH", empty.path())
        .output()
        .unwrap();
    // Issue #1844: `claude` is looked up only when a row needs it, and a
    // missing one fails only those rows, not the command.
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(
        text(&out.stderr).contains(": claude not found"),
        "{}",
        text(&out.stderr)
    );
    assert!(f.probed().is_empty());
}

#[test]
fn no_profiles_prints_the_list_message_or_an_empty_array() {
    let f = Fixture::empty();
    let out = f.ok(&["profile", "usage"]);
    let stdout = text(&out.stdout);
    let first = stdout.lines().next().unwrap_or_default();
    assert_eq!(
        first, "no profiles; create one with `amplihack profile add <name>`",
        "{stdout}"
    );
    // Issue #2001: the Codex block follows, after one empty line.
    assert!(stdout.contains("\n\nCodex: no accounts under "), "{stdout}");
    let out = f.ok(&["profile", "usage", "--json"]);
    // Issue #2001 keeps `--json` the bare array, with no Codex rows.
    assert_eq!(text(&out.stdout).trim(), "[]");
}

impl Fixture {
    /// Moves `c`'s login into `~/.claude`, where `claude` reports 40/55.
    fn login_in_default_dir(&self) {
        fs::remove_file(self.root.join("c/.credentials.json")).unwrap();
        private_file(
            &self.home.join(".claude/.credentials.json"),
            r#"{"claudeAiOauth":{"accessToken":"SENTINEL-TOKEN-default"}}"#,
        );
        self.canned(
            ".claude",
            &format!(
                "{BANNER}\n\nCurrent session: 40% used · resets {}\n\
                 Current week (all models): 55% used · resets {}\n",
                reset_text(self.base + 3600),
                reset_text(self.base + 2 * 86_400)
            ),
        );
    }

    fn assert_c_is_live_in_default_dir(&self) {
        let (rows, _) = self.json(&["profile", "usage", "--json"]);
        let c = rows.iter().find(|r| r["profile"] == "c").unwrap();
        assert_eq!(c["live_in"], "~/.claude");
        assert_eq!(c["state"], "ok");
        assert_eq!(c["session"]["used_percentage"], 40.0);
        assert_eq!(c["week_all"]["used_percentage"], 55.0);
        let live: Vec<_> = rows.iter().filter(|r| !r["live_in"].is_null()).collect();
        assert_eq!(live.len(), 1);
        assert_eq!(
            fs::read_to_string(self.records.join("env..claude")).unwrap(),
            "CLAUDE_CONFIG_DIR=\n",
            "the variable is removed, never set to ~/.claude"
        );
        let u = self.usage_json().expect("usage.json written");
        assert_eq!(u["accounts"]["c"]["five_hour"]["used_percentage"], 40.0);
        assert_eq!(u["accounts"]["c"]["seven_day"]["used_percentage"], 55.0);

        let out = self.ok(&["profile", "usage", "--table"]);
        assert_no_secrets(&out);
        let stdout = text(&out.stdout);
        let row = table_rows(&stdout)
            .into_iter()
            .find(|l| first_word(l) == "c")
            .unwrap();
        assert!(row.contains("* live in ~/.claude"), "{row}");
        assert!(!stdout.contains(&*self.home.to_string_lossy()), "{stdout}");
    }
}

#[test]
fn rotator_ledger_marks_the_login_live_in_default_dir() {
    let f = Fixture::new(true);
    f.login_in_default_dir();
    let rotator = f.root.join(".rotator");
    private_file(
        &rotator.join("ledger.json"),
        r#"{"duplicate":null,"live":"c","live_hash":"SECRET-HASH","live_week_reset":0,"since":5}"#,
    );
    fs::set_permissions(&rotator, fs::Permissions::from_mode(0o700)).unwrap();
    let before = fs::read(rotator.join("ledger.json")).unwrap();
    f.assert_c_is_live_in_default_dir();
    assert_eq!(fs::read(rotator.join("ledger.json")).unwrap(), before);
    assert_eq!(
        fs::read_dir(&rotator).unwrap().count(),
        1,
        "nothing written under .rotator"
    );
}

#[test]
fn without_a_ledger_the_matching_account_is_live_in_default_dir() {
    let f = Fixture::new(true);
    f.login_in_default_dir();
    let acct = r#"{"oauthAccount":{"accountUuid":"uuid-c","emailAddress":"c@example.com"}}"#;
    private_file(&f.home.join(".claude.json"), acct);
    private_file(&f.root.join("c/.claude.json"), acct);
    f.assert_c_is_live_in_default_dir();
}

#[test]
fn no_ledger_is_quiet_and_marks_nothing_live() {
    let f = Fixture::new(true);
    f.login_in_default_dir();
    let rotator = f.root.join(".rotator");
    fs::create_dir_all(&rotator).unwrap();
    fs::set_permissions(&rotator, fs::Permissions::from_mode(0o700)).unwrap();
    // ~/.claude has an account; no profile's .claude.json matches it.
    private_file(
        &f.home.join(".claude.json"),
        r#"{"oauthAccount":{"accountUuid":"uuid-x","emailAddress":"x@example.com"}}"#,
    );
    let (rows, stderr) = f.json(&["profile", "usage", "--json"]);
    assert!(rows.iter().all(|r| r["live_in"].is_null()));
    assert!(warning_lines(&stderr).is_empty(), "{stderr}");
    // c is read through its own directory, not ~/.claude. That directory
    // has no credentials file, so on Linux (issue #2271) it reads as not
    // signed in without starting `claude`; elsewhere `claude` is started
    // there, and the fake, which does not check for a login, answers 5%.
    let c = rows.iter().find(|r| r["profile"] == "c").unwrap();
    if cfg!(target_os = "linux") {
        assert_eq!(c["state"], "not_logged_in", "{c}");
        assert_eq!(c["source"], "direct", "{c}");
        assert!(c["error"].is_null(), "{c}");
        assert!(!f.records.join("env.c").exists());
    } else {
        assert_eq!(c["session"]["used_percentage"], 5.0);
        assert!(f.records.join("env.c").exists());
    }
    assert!(!f.records.join("env..claude").exists());
}

#[test]
fn a_swap_during_the_probe_is_warned_and_not_recorded() {
    let f = Fixture::new(true);
    f.login_in_default_dir();
    let rotator = f.root.join(".rotator");
    private_file(&rotator.join("ledger.json"), r#"{"live":"c","since":1}"#);
    fs::set_permissions(&rotator, fs::Permissions::from_mode(0o700)).unwrap();
    let r = rotator.display();
    executable(
        &f.canned.join(".claude.hook"),
        &format!(
            "#!/bin/sh\numask 077\n\
             printf '%s' '{{\"live\":\"c\",\"since\":2}}' > '{r}/ledger.tmp'\n\
             mv '{r}/ledger.tmp' '{r}/ledger.json'\n"
        ),
    );
    let out = f.ok(&["profile", "usage", "--json"]);
    assert_no_secrets(&out);
    let stderr = text(&out.stderr);
    // Issue #1845 (D7): a note, not a warning.
    let warning = "note: the login in ~/.claude changed while profile \"c\" was probed; \
                   its usage was not recorded this run";
    assert!(
        !stderr.contains("warning: the login in ~/.claude changed while profile"),
        "the old warning text is gone: {stderr}"
    );
    assert_eq!(
        stderr.lines().filter(|l| *l == warning).count(),
        1,
        "{stderr}"
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    let c = rows.iter().find(|r| r["profile"] == "c").unwrap();
    assert_eq!(c["state"], "ok");
    assert_eq!(c["session"]["used_percentage"], 40.0);
    assert_eq!(c["week_all"]["used_percentage"], 55.0);
    let u = f.usage_json().expect("usage.json written");
    let keys: BTreeSet<&str> = u["accounts"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        BTreeSet::from(["b", "d"]),
        "c's swapped numbers are dropped; a's belong to d"
    );
}

#[test]
fn an_auto_switch_swap_during_the_probe_is_not_recorded() {
    let f = Fixture::new(true);
    // While `b` is probed, auto-switch moves `c`'s login into `b`'s
    // directory. `b`'s numbers were read before that, so they must not be
    // recorded under `b` or `c`.
    let state = f.state().display().to_string();
    let ledger = serde_json::json!({
        "version": 1,
        "hosts": {
            "a": {"live": "d", "swapped_at": now() - 1000, "pre_swap_fingerprint": null},
            "b": {"live": "c", "swapped_at": now(), "pre_swap_fingerprint": null}
        }
    });
    executable(
        &f.canned.join("b.hook"),
        &format!(
            "#!/bin/sh\numask 077\n\
             printf '%s' '{ledger}' > '{state}/ledger.tmp'\n\
             mv '{state}/ledger.tmp' '{state}/ledger.json'\n"
        ),
    );
    let out = f.ok(&["profile", "usage", "--json"]);
    assert_no_secrets(&out);
    let stderr = text(&out.stderr);
    assert!(
        stderr.contains(
            "auto-switch: profile \"b\" changed accounts during the probe; its usage was not recorded"
        ),
        "{stderr}"
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    let b = rows.iter().find(|r| r["profile"] == "b").unwrap();
    assert_eq!(b["account"], "b", "the account live when the probe started");
    let u = f.usage_json().expect("usage.json written");
    assert!(u["accounts"].get("b").is_none(), "{u}");
}

#[test]
fn malformed_ledger_warns_once_and_marks_nothing_live() {
    let f = Fixture::new(true);
    f.login_in_default_dir();
    private_file(&f.root.join(".rotator/ledger.json"), "not json");
    fs::set_permissions(f.root.join(".rotator"), fs::Permissions::from_mode(0o700)).unwrap();
    let (rows, stderr) = f.json(&["profile", "usage", "--json"]);
    assert!(rows.iter().all(|r| r["live_in"].is_null()));
    let warning = "warning: could not read the login rotator's ledger; no profile is marked live in ~/.claude";
    assert_eq!(warning_lines(&stderr), [warning], "{stderr}");
    assert_eq!(
        fs::read_to_string(f.root.join(".rotator/ledger.json")).unwrap(),
        "not json"
    );
}

// ---------------------------------------------------------------------------
// Issue #1698: the usage request, its `/usage` fallback and the method
// variable. `<p>.json` makes the fake answer `p`'s request; `a.out` reads
// 20/30, so a row at 42/17 came from the request.
// ---------------------------------------------------------------------------

const REQUEST_LINE: &str = r#"{"type":"control_request","request_id":"amplihack-usage","request":{"subtype":"get_usage","skip_behaviors":true}}"#;
const REQUEST_ARGS: &str = "7\n-p\n--input-format\nstream-json\n--output-format\nstream-json\n--verbose\n--no-session-persistence\n";
const SYSTEM_MARKER: &str = "SYSTEM-LINE-MARKER-1698";
const PROBE_ENV: &str = "AMPLIHACK_PROFILE_USAGE_PROBE";

/// An answer shaped as Claude Code 2.1.314 sends it, with invented figures.
fn answer(session: f64, week: f64, credits: bool) -> String {
    let at = |t: i64| {
        chrono::DateTime::from_timestamp(t, 0)
            .unwrap()
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
    };
    serde_json::json!({
        "type": "control_response",
        "response": {
            "subtype": "success",
            "request_id": "amplihack-usage",
            "response": {
                "rate_limits_available": true,
                "rate_limits": {
                    "five_hour": {"utilization": session, "resets_at": at(now() + 7200)},
                    "seven_day": {"utilization": week, "resets_at": at(now() + 3 * 86_400)},
                    "model_scoped": [
                        {"display_name": "Fable", "utilization": 3, "resets_at": at(now() + 3 * 86_400)}
                    ],
                    "extra_usage": {"is_enabled": credits}
                }
            }
        }
    })
    .to_string()
}

fn session(row: &serde_json::Value) -> &serde_json::Value {
    &row["session"]["used_percentage"]
}

#[test]
fn an_answered_request_gives_the_row_without_usage() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    let (rows, _) = f.json(&["profile", "usage", "--json", "a"]);
    assert_eq!(rows[0]["state"], "ok");
    assert_eq!(session(&rows[0]), 42.0);
    assert_eq!(rows[0]["week_all"]["used_percentage"], 17.0);
    assert_eq!(rows[0]["week_models"][0]["label"], "Fable");
    assert!(rows[0]["session"]["resets_at"].is_i64(), "{}", rows[0]);
    assert_eq!(f.recorded("args-request.a").as_deref(), Some(REQUEST_ARGS));
    assert_eq!(f.recorded("stdin.a"), Some(format!("{REQUEST_LINE}\n")));
    assert_eq!(f.recorded("args.a"), None, "/usage was not run");

    let out = f.ok(&["profile", "usage", "a"]);
    let stdout = text(&out.stdout);
    let row = table_rows(&stdout)[0];
    assert!(row.contains("42%") && row.contains("17%"), "{stdout}");
}

#[test]
fn an_error_answer_falls_back_to_usage() {
    let f = Fixture::new(false);
    f.answers(
        "a",
        r#"{"type":"control_response","response":{"subtype":"error","request_id":"amplihack-usage","error":"Unknown control request"}}"#,
    );
    let (rows, stderr) = f.json(&["profile", "usage", "--json", "a"]);
    assert_eq!(session(&rows[0]), 20.0, "read from /usage");
    assert!(f.recorded("args-request.a").is_some());
    assert_eq!(
        f.recorded("args.a").as_deref(),
        Some("3\n-p\n/usage\n--no-session-persistence\n")
    );
    assert!(!stderr.contains("Unknown control request"), "{stderr}");
}

#[test]
fn an_answer_with_usage_credits_on_falls_back_to_usage() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, true));
    let (rows, _) = f.json(&["profile", "usage", "--json", "a"]);
    assert_eq!(session(&rows[0]), 20.0, "read from /usage");
    assert!(f.recorded("args.a").is_some());
}

#[test]
fn text_mode_runs_only_usage() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    let out = f
        .cmd(&["profile", "usage", "--json", "a"])
        .env(PROBE_ENV, "text")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(session(&rows[0]), 20.0);
    assert_eq!(f.recorded("stdin.a"), None);
    assert_eq!(f.recorded("args-request.a"), None);
    assert!(
        !text(&out.stderr).contains(PROBE_ENV),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn a_bad_method_warns_once_and_still_uses_the_request() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    let out = f
        .cmd(&["profile", "usage", "--json", "a"])
        .env(PROBE_ENV, "Text")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let stderr = text(&out.stderr);
    let warnings: Vec<&str> = warning_lines(&stderr)
        .into_iter()
        .filter(|l| l.contains(PROBE_ENV))
        .collect();
    assert_eq!(
        warnings,
        [
            "warning: ignored AMPLIHACK_PROFILE_USAGE_PROBE \"Text\" (use direct, auto or text); using the default order"
        ]
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(session(&rows[0]), 42.0);
}

#[test]
fn a_slow_request_inside_the_deadline_is_used() {
    let f = Fixture::new(false);
    // The stand-in holds its answer until the test sends it, which the test
    // does once the stand-in has found no answer and says that it is waiting.
    // The deadline is the largest the product takes, so the host's speed
    // cannot end that wait first.
    let held = f.canned.join("a.held");
    let made = Command::new("mkfifo").arg(&held).status().unwrap();
    assert!(made.success(), "mkfifo: {made}");
    // Open for reading too, so neither this open nor the send below can block,
    // whatever became of the stand-in.
    let mut release = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&held)
        .unwrap();
    let mut cmd = f.cmd(&["profile", "usage", "--json", "--timeout-secs", "600", "a"]);
    let out = std::thread::scope(|scope| {
        let run = scope.spawn(move || output_within("profile usage", &mut cmd));
        wait_until("the stand-in to wait for its answer", || {
            f.recorded("held.a").is_some() || run.is_finished()
        });
        let ready = f.canned.join("a.json");
        fs::write(&ready, format!("{}\n", answer(42.0, 17.0, false))).unwrap();
        writeln!(release, "{}", ready.display()).unwrap();
        run.join().unwrap()
    });
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_no_secrets(&out);
    assert!(
        f.recorded("held.a").is_some(),
        "the stand-in never waited for its answer: {}",
        text(&out.stderr)
    );
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["state"], "ok");
    assert_eq!(session(&rows[0]), 42.0);
    assert_eq!(f.recorded("args.a"), None);
}

#[test]
fn a_request_past_the_deadline_is_timeout_and_usage_never_runs() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    fs::write(f.canned.join("a.wait"), "30").unwrap();
    let out = f.ok(&["profile", "usage", "--table", "--timeout-secs", "1", "a"]);
    assert_no_secrets(&out);
    let stdout = text(&out.stdout);
    let row = table_rows(&stdout)[0];
    let cells: Vec<&str> = row.split_whitespace().collect();
    assert_eq!(cells[0], "a");
    assert!(cells.contains(&"timeout"), "{row}");
    assert!(!row.contains('%'), "{row}");
    // SESSION, SESSION RESETS, WEEK and WEEK RESETS, then SPEND (#1856):
    // a timed-out fallback row cannot tell the spend.
    assert_eq!(
        cells[cells.len() - 5..],
        ["-", "-", "-", "-", "unknown"],
        "{row}"
    );
    assert_eq!(f.recorded("args.a"), None, "no /usage after the deadline");
    assert_eq!(f.recorded("slept.a"), None, "the request was waited out");
}

#[test]
fn the_bound_holds_with_the_request_and_its_fallback() {
    let f = Fixture::new(false);
    for p in ["e", "g"] {
        f.add_logged_in(p);
        f.canned(
            p,
            "Current session: 1% used\nCurrent week (all models): 1% used\n",
        );
    }
    fs::write(f.canned.join("marks"), "").unwrap();
    let out = f
        .cmd(&["profile", "usage", "--json"])
        .env("AMPLIHACK_PROFILE_USAGE_PARALLEL", "2")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    let marks = fs::read_to_string(f.records.join("marks")).unwrap();
    let (mut running, mut peak) = (0usize, 0usize);
    for line in marks.lines() {
        if line.starts_with("S ") {
            running += 1;
            peak = peak.max(running);
        } else {
            running -= 1;
        }
    }
    assert_eq!(marks.lines().filter(|l| l.starts_with("S ")).count(), 6);
    assert_eq!(peak, 2, "six profiles at a bound of 2: {marks}");
}

#[test]
fn the_system_line_is_shown_only_with_raw() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    let out = f.ok(&["profile", "usage", "a"]);
    for s in [text(&out.stdout), text(&out.stderr)] {
        assert!(!s.contains(SYSTEM_MARKER), "{s}");
    }
    let out = f.ok(&["profile", "usage", "--raw", "a"]);
    assert!(text(&out.stdout).contains(SYSTEM_MARKER));
    assert!(!text(&out.stderr).contains(SYSTEM_MARKER));
    assert_no_secrets(&out);
}

#[test]
fn an_overflow_profile_is_probed_with_usage_only() {
    let f = Fixture::new(false);
    f.answers("a", &answer(42.0, 17.0, false));
    f.ok(&["profile", "overflow", "add", "a"]);
    let (rows, _) = f.json(&["profile", "usage", "--json", "a"]);
    assert_eq!(rows[0]["overflow"], true);
    assert_eq!(session(&rows[0]), 20.0, "read from /usage");
    assert_eq!(f.recorded("stdin.a"), None);
    assert_eq!(f.recorded("args-request.a"), None);
}

/// Issue #3847: a credit login's `/usage` text shows no session or week
/// line, only its spend against a limit. A fresh read of it reports what
/// the login has, not `unparsed`: its state, its spend, and no session or
/// week figure.
#[test]
fn a_credit_login_read_by_usage_reports_its_state_not_unparsed() {
    let f = Fixture::new(false);
    f.ok(&["profile", "overflow", "add", "a"]);
    for (text, state, spend) in [
        ("Extra usage: $12.40 / $50.00 spent\n", "ok", "ok"),
        ("Extra usage\n\n  25% used\n", "ok", "ok"),
        (
            "Extra usage: $50.00 / $50.00 spent\n",
            "spend_limit",
            "limit_reached",
        ),
    ] {
        f.canned("a", &format!("{BANNER}\n\n{text}"));
        let (rows, _) = f.json(&["profile", "usage", "--json", "a"]);
        let r = &rows[0];
        assert_eq!(r["overflow"], true, "{r}");
        assert_eq!(r["source"], "fallback", "{r}");
        assert_eq!(r["state"], state, "{text}: {r}");
        assert_eq!(r["spend"], spend, "{text}: {r}");
        assert!(r["session"].is_null(), "{r}");
        assert!(r["week_all"].is_null(), "{r}");
        assert!(r["error"].is_null(), "{r}");
    }
}

/// Issue #3847: only a login marked as overflow is read for a spend
/// section. A plan login whose `/usage` text shows an `Extra usage` figure
/// and no usage line stays `unparsed`, so text that lost its usage lines is
/// never taken for room.
#[test]
fn a_plan_login_with_only_an_extra_usage_figure_stays_unparsed() {
    let f = Fixture::new(false);
    for body in [
        "Extra usage: $12.40 / $50.00 spent\n",
        "Extra usage: $50.00 / $50.00 spent\n",
    ] {
        f.canned("a", &format!("{BANNER}\n\n{body}"));
        let out = f
            .cmd(&["profile", "usage", "--json", "a"])
            .env(PROBE_ENV, "text")
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", text(&out.stderr));
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(rows[0]["overflow"], false, "{}", rows[0]);
        assert_eq!(rows[0]["state"], "unparsed", "{body}: {}", rows[0]);
    }
}

/// Issue #3847: text that does not parse stays `unparsed`, including text
/// near the credit form that has no spend figure.
#[test]
fn text_near_the_credit_form_without_a_figure_stays_unparsed() {
    let f = Fixture::new(false);
    f.ok(&["profile", "overflow", "add", "a"]);
    for text in [
        "Extra usage not enabled\n",
        "Extra usage\n\nTurn on extra usage to keep working\n",
        "Spent $12.40 this month\n",
        "Something else entirely\n",
    ] {
        f.canned("a", &format!("{BANNER}\n\n{text}"));
        let (rows, _) = f.json(&["profile", "usage", "--json", "a"]);
        assert_eq!(rows[0]["state"], "unparsed", "{text}: {}", rows[0]);
    }
}

// ---------------------------------------------------------------------------
// Issue #1813: the bar view is the default; `--table` keeps the old layout.
// ---------------------------------------------------------------------------

#[test]
fn the_default_is_the_bar_view_in_the_rotator_order_with_no_colour_when_piped() {
    let f = Fixture::new(true);
    let out = f
        .cmd(&["profile", "usage"])
        .env("TZ", "UTC")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_no_secrets(&out);
    let stdout = text(&out.stdout);
    let header: Vec<&str> = stdout.lines().next().unwrap().split_whitespace().collect();
    assert_eq!(
        header,
        ["PROFILE", "WEEK", "W-RESET", "SESSION", "S-RESET", "STATE"],
        "{stdout}"
    );
    assert!(
        !stdout.contains("\x1b["),
        "piped output is never coloured: {stdout:?}"
    );
    let rows = table_rows(&stdout);
    assert_eq!(
        rows.iter().map(|l| first_word(l)).collect::<Vec<_>>(),
        ["c", "a", "b", "d"],
        "{stdout}"
    );
    assert!(rows[0].contains("█"), "bars: {stdout}");
    assert!(rows[3].contains("no reading (not_logged_in)"), "{stdout}");
    // The footers end the bar view; the capacity summary (#1797) follows
    // after a blank line.
    let lines: Vec<&str> = stdout.lines().take_while(|l| !l.is_empty()).collect();
    assert_eq!(lines[lines.len() - 2], "times: UTC", "{stdout}");
    assert_eq!(lines[lines.len() - 1], ORDER_LINE, "{stdout}");
    assert!(
        stdout.contains(&format!("{ORDER_LINE}\n\n")),
        "the summary follows the order line: {stdout}"
    );
}

#[test]
fn utc_reset_cells_end_in_z_and_the_footer_says_utc() {
    let f = Fixture::new(true);
    let out = f.ok(&["profile", "usage", "--utc"]);
    let stdout = text(&out.stdout);
    let re = regex::Regex::new(r"\b\d{2}-\d{2} \d{2}:\d{2}Z\b").unwrap();
    let c = table_rows(&stdout)
        .into_iter()
        .find(|l| first_word(l) == "c")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert_eq!(re.find_iter(c).count(), 2, "both resets in UTC: {c}");
    assert!(stdout.lines().any(|l| l == "times: UTC"), "{stdout}");
}

#[test]
fn table_keeps_its_header_and_ends_with_the_order_line() {
    let f = Fixture::new(true);
    let stdout = text(&f.ok(&["profile", "usage", "--table"]).stdout);
    let header: Vec<&str> = stdout
        .lines()
        .next()
        .unwrap()
        .split("  ")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(
        header,
        [
            "PROFILE",
            "MARKS",
            "STATE",
            "SESSION",
            "SESSION RESETS",
            "WEEK",
            "WEEK RESETS",
            "SPEND"
        ]
    );
    // The table ends with the order line; the capacity summary (#1797)
    // follows after a blank line.
    assert_eq!(
        stdout.lines().take_while(|l| !l.is_empty()).last(),
        Some(ORDER_LINE),
        "{stdout}"
    );
    assert!(!stdout.contains("times:"), "{stdout}");
    assert!(!stdout.contains('█'), "{stdout}");
}

#[test]
fn conflicting_output_flags_exit_non_zero_before_probing() {
    let f = Fixture::new(false);
    for pair in [
        ["--table", "--json"],
        ["--utc", "--json"],
        ["--utc", "--table"],
        ["--summary-json", "--table"],
        ["--summary-json", "--utc"],
    ] {
        let out = f.run(&["profile", "usage", pair[0], pair[1]]);
        assert!(!out.status.success(), "{pair:?} accepted");
        assert!(
            text(&out.stderr).contains("cannot be used with"),
            "{pair:?}: {}",
            text(&out.stderr)
        );
    }
    assert!(f.probed().is_empty(), "nothing probed: {:?}", f.probed());
}

// ---------------------------------------------------------------------------
// Issue #2271: a login with no token starts no `claude`
//
// `tl` has a login file with no access token, holding only a canary
// refresh token. `xr` has an expired access token (a sentinel) and no
// refresh token. `nf` is a real profile directory with no login file: on
// Linux it is not signed in, elsewhere it falls back (D1). `rr` has an
// expired token and a refresh token; it still goes to `claude` (D3), and
// the test guard makes the endpoints unusable, which also checks that the
// login is judged before the endpoints (D4). The fake `claude` records a
// file for every start, so a start for any of them would be visible. No
// stream and no record file may hold the canary, a sentinel or the path
// of a login file.
// ---------------------------------------------------------------------------

const CANARY_2271: &str = "sk-ant-oat01-TEST-2271-CANARY";
const ACCESS_SENTINEL_2271: &str = "sk-ant-oat01-FAKE2271SENTINEL";
const REFRESH_SENTINEL_2271: &str = "sk-ant-ort01-FAKE2271REFRESH";

fn expired_ms() -> i64 {
    now() * 1000 - 60_000
}

/// The `Fixture::new(false)` profiles plus `tl`, `xr`, `nf` and `rr`.
fn token_less() -> Fixture {
    let f = Fixture::new(false);
    for p in ["tl", "xr", "nf", "rr"] {
        f.ok(&["profile", "add", p]);
        // Canned text that shows up only if `claude` is started.
        f.canned(p, "Not logged in · Please run /login\n");
    }
    private_file(
        &f.root.join("tl").join(".credentials.json"),
        &format!("{{\"claudeAiOauth\":{{\"refreshToken\":\"{CANARY_2271}\"}}}}"),
    );
    private_file(
        &f.root.join("xr").join(".credentials.json"),
        &format!(
            "{{\"claudeAiOauth\":{{\"accessToken\":\"{ACCESS_SENTINEL_2271}\",\"expiresAt\":{}}}}}",
            expired_ms()
        ),
    );
    private_file(
        &f.root.join("rr").join(".credentials.json"),
        &format!(
            "{{\"claudeAiOauth\":{{\"accessToken\":\"{ACCESS_SENTINEL_2271}\",\
             \"refreshToken\":\"{REFRESH_SENTINEL_2271}\",\"expiresAt\":{}}}}}",
            expired_ms()
        ),
    );
    f
}

/// Profiles without a usable login, with the reason and displayed state.
/// Missing OAuth tokens conclusively end the login (#3808). A missing
/// file or an expired access token alone does not establish that state.
fn not_signed_in_cases() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut v = vec![
        ("tl", "no oauth token", "sign-in ended"),
        ("xr", "no refresh token", "not_logged_in"),
    ];
    if cfg!(target_os = "linux") {
        v.push(("nf", "no credentials file", "not_logged_in"));
    }
    v
}

/// No start of any kind was recorded for `p`: neither `/usage` nor the
/// `get_usage` request.
fn assert_never_started(f: &Fixture, p: &str) {
    assert!(!f.probed().contains(p), "claude was started for {p}");
    assert_eq!(f.recorded(&format!("args-request.{p}")), None, "{p}");
    assert_eq!(f.recorded(&format!("env.{p}")), None, "{p}");
}

/// Neither the canary, a sentinel nor any login file's path reaches the
/// user or the fake `claude`'s record files.
fn assert_no_canary(f: &Fixture, out: &Output) {
    assert_no_secrets(out);
    let mut seen = vec![text(&out.stdout), text(&out.stderr)];
    for e in fs::read_dir(&f.records).unwrap() {
        seen.push(fs::read_to_string(e.unwrap().path()).unwrap_or_default());
    }
    for s in seen {
        for secret in [
            CANARY_2271,
            "TEST-2271",
            ACCESS_SENTINEL_2271,
            REFRESH_SENTINEL_2271,
            "FAKE2271",
        ] {
            assert!(!s.contains(secret), "{secret:?} printed: {s}");
        }
        assert!(!s.contains(".credentials.json"), "login path printed: {s}");
    }
    for s in [text(&out.stdout), text(&out.stderr)] {
        for p in ["tl", "xr", "nf"] {
            let dir = f.root.join(p);
            assert!(
                !s.contains(dir.to_str().unwrap()),
                "profile path printed: {s}"
            );
        }
    }
}

#[test]
fn a_token_less_profile_starts_no_claude_and_reads_not_signed_in() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--json"]);
    assert_no_canary(&f, &out);
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    let stderr = text(&out.stderr);
    let row = |p: &str| {
        rows.iter()
            .find(|r| r["profile"] == p)
            .unwrap_or_else(|| panic!("no row for {p}: {rows:?}"))
            .clone()
    };
    for (p, why, state) in not_signed_in_cases() {
        let r = row(p);
        assert_eq!(r["state"], state, "{r}");
        assert_eq!(r["source"], "direct", "{r}");
        assert_eq!(r["spend"], "unknown", "{r}");
        // D6: not an error row, so `error` stays `null`.
        assert!(r["error"].is_null(), "{why}: {r}");
        assert!(r["raw"].is_null(), "{r}");
        assert!(r["session"].is_null() && r["week_all"].is_null(), "{r}");
        // D7: the reason is in the row; no stderr warning repeats it.
        assert!(
            !stderr.contains(&format!("warning: profile \"{p}\"")),
            "{stderr}"
        );
        assert_never_started(&f, p);
    }
    // The profiles with a token still go to `claude`, as before.
    for p in ["a", "b", "c", "d"] {
        assert!(f.probed().contains(p), "{p} was probed");
    }
    assert_eq!(row("d")["state"], "not_logged_in");
    assert_eq!(row("d")["source"], "fallback", "d has a token");
}

/// D3: an expired token that has a refresh token still goes to `claude`.
#[test]
fn an_expired_login_with_a_refresh_token_still_starts_claude() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--json", "rr"]);
    assert_no_canary(&f, &out);
    assert!(f.probed().contains("rr"), "{:?}", f.probed());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["source"], "fallback", "{}", rows[0]);
}

/// D1: off Linux a missing login file may mean the login is in the
/// Keychain, so `nf` still goes to `claude`.
#[cfg(not(target_os = "linux"))]
#[test]
fn off_linux_a_missing_login_file_still_starts_claude() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--json", "nf"]);
    assert!(f.probed().contains("nf"), "{:?}", f.probed());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["source"], "fallback", "{}", rows[0]);
}

#[test]
fn a_token_less_profile_in_the_table_and_bar_view() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--table"]);
    assert_no_canary(&f, &out);
    let stdout = text(&out.stdout);
    let rows = table_rows(&stdout);
    let tl = rows
        .iter()
        .find(|l| first_word(l) == "tl")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(tl.contains("not signed in (no oauth token)"), "{tl}");
    assert!(tl.contains("sign-in ended"), "{tl}");
    assert!(!tl.contains("(fallback)") && !tl.contains('%'), "{tl}");

    let out = f.ok(&["profile", "usage"]);
    assert_no_canary(&f, &out);
    let stdout = text(&out.stdout);
    let xr = stdout
        .lines()
        .find(|l| first_word(l) == "xr")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(xr.contains("not signed in (no refresh token)"), "{xr}");
    assert_eq!(xr.matches("not signed in").count(), 1, "{xr}");
    assert!(
        !xr.contains("no reading") && !xr.contains("fallback"),
        "{xr}"
    );
    assert!(xr.contains("spend:unknown"), "{xr}");
    for (p, _, _) in not_signed_in_cases() {
        assert_never_started(&f, p);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_missing_login_file_on_linux_shows_not_signed_in_in_the_bar_view() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "nf"]);
    assert_no_canary(&f, &out);
    let stdout = text(&out.stdout);
    let nf = stdout
        .lines()
        .find(|l| first_word(l) == "nf")
        .unwrap_or_else(|| panic!("{stdout}"));
    assert!(nf.contains("not signed in (no credentials file)"), "{nf}");
    assert_never_started(&f, "nf");
}

#[test]
fn raw_adds_no_line_and_no_note_for_a_token_less_profile() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--table", "--raw", "tl", "xr", "a"]);
    assert_no_canary(&f, &out);
    let stdout = text(&out.stdout);
    assert!(!stdout.contains("no claude output"), "{stdout}");
    assert!(
        stdout.contains("  raw stdout:"),
        "a's text is kept: {stdout}"
    );
    let stderr = text(&out.stderr);
    for p in ["tl", "xr"] {
        assert!(
            !stderr.contains(&format!("note: profile \"{p}\"")),
            "{stderr}"
        );
        assert!(
            !stderr.contains(&format!("warning: profile \"{p}\"")),
            "{stderr}"
        );
        assert_never_started(&f, p);
    }
}

#[test]
fn direct_mode_gives_a_token_less_profile_the_same_row() {
    let f = token_less();
    let names: Vec<&str> = not_signed_in_cases().iter().map(|(p, _, _)| *p).collect();
    let mut args = vec!["profile", "usage", "--json"];
    args.extend(&names);
    let out = f
        .cmd(&args)
        .env("AMPLIHACK_PROFILE_USAGE_PROBE", "direct")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_no_canary(&f, &out);
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), names.len());
    for r in &rows {
        let (_, why, state) = not_signed_in_cases()
            .into_iter()
            .find(|(p, _, _)| r["profile"] == *p)
            .unwrap();
        assert_eq!(r["state"], state, "{r}");
        assert_eq!(r["source"], "direct", "{r}");
        // D6: not an error row, so `error` stays `null`.
        assert!(r["error"].is_null(), "{why}: {r}");
    }
    assert!(f.probed().is_empty(), "{:?}", f.probed());
}

/// `auto` does no direct read, so the token-less profile still reaches
/// `claude` there.
#[test]
fn auto_mode_still_starts_claude_for_a_token_less_profile() {
    let f = token_less();
    let out = f
        .cmd(&["profile", "usage", "--json", "tl"])
        .env("AMPLIHACK_PROFILE_USAGE_PROBE", "auto")
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(f.probed().contains("tl"), "{:?}", f.probed());
}

/// A token-less profile alone needs no `claude` at all, so a missing binary
/// changes nothing.
#[test]
fn a_token_less_profile_needs_no_claude_binary() {
    let f = token_less();
    let out = f
        .cmd(&["profile", "usage", "--json", "tl", "xr"])
        .env(
            "AMPLIHACK_CLAUDE_BINARY_PATH",
            f.tools.join("no-such-claude"),
        )
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_no_canary(&f, &out);
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), 2);
    for r in &rows {
        let (_, _, state) = not_signed_in_cases()
            .into_iter()
            .find(|(p, _, _)| r["profile"] == *p)
            .unwrap();
        assert_eq!(r["state"], state, "{r}");
        assert!(r["error"].is_null(), "{r}");
    }
}

/// `--summary-json` holds the same rows as `--json`.
#[test]
fn summary_json_gives_a_token_less_profile_the_same_row() {
    let f = token_less();
    let out = f.ok(&["profile", "usage", "--summary-json", "tl", "xr"]);
    assert_no_canary(&f, &out);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for r in v["profiles"].as_array().unwrap() {
        let (_, _, state) = not_signed_in_cases()
            .into_iter()
            .find(|(p, _, _)| r["profile"] == *p)
            .unwrap();
        assert_eq!(r["state"], state, "{r}");
        assert_eq!(r["source"], "direct", "{r}");
        assert!(r["error"].is_null(), "{r}");
    }
    for p in ["tl", "xr"] {
        assert_never_started(&f, p);
    }
}

// ---------------------------------------------------------------------------
// Issue #3459: a history write that cannot finish never changes the command
// ---------------------------------------------------------------------------

impl Fixture {
    /// `Fixture::new(true)` with every login signed out (issue #3672): each
    /// login file holds no token, so every row is a final `sign-in ended`
    /// read from that file alone and no `claude` or sandbox is started. A
    /// row read through a started process can come back as `transport` when
    /// a busy host cannot start it, and then two runs differ.
    fn signed_out() -> Self {
        let f = Self::new(true);
        for p in ["a", "b", "c", "d"] {
            private_file(
                &f.root.join(p).join(".credentials.json"),
                "{\"claudeAiOauth\":{}}",
            );
        }
        f
    }

    /// Replaces the fake `claude` with one that prints nothing and fails, as
    /// a `claude` that cannot start on a busy host would.
    fn claude_cannot_run(&self) {
        executable(&self.tools.join("claude"), "#!/bin/sh\nexit 1\n");
    }

    fn history_file(&self) -> PathBuf {
        self.state().join("usage-history.jsonl")
    }

    /// Runs `profile usage --json` under a file-size limit of `blocks`
    /// blocks, set by the shell that starts it.
    fn json_under_limit(&self, blocks: u32) -> Output {
        let mut c = Command::new("sh");
        c.arg("-c")
            .arg(format!("ulimit -f {blocks}; exec \"$0\" \"$@\""))
            .arg(amplihack_bin())
            .args(["profile", "usage", "--json"])
            .current_dir(&self.work)
            .env_clear();
        let probe = self.cmd(&[]);
        for (k, v) in probe.get_envs() {
            if let Some(v) = v {
                c.env(k, v);
            }
        }
        c.output().unwrap()
    }

    /// A history of about 200 KiB: the line one run writes, repeated. Returns
    /// what the file holds.
    fn padded_history(&self) -> Vec<u8> {
        self.ok(&["profile", "usage", "--json"]);
        let line = fs::read_to_string(self.history_file()).unwrap();
        let line = line.lines().last().unwrap().to_string();
        let mut body = String::new();
        while body.len() < 200 * 1024 {
            body.push_str(&line);
            body.push('\n');
        }
        private_file(&self.history_file(), &body);
        body.into_bytes()
    }
}

fn stderr_lines(out: &Output) -> usize {
    text(&out.stderr).lines().count()
}

#[test]
fn a_file_size_limit_below_the_history_leaves_the_reading_and_the_history() {
    let f = Fixture::signed_out();
    let seeded = f.padded_history();
    let reference = f.ok(&["profile", "usage", "--json"]);
    private_file(
        &f.history_file(),
        &String::from_utf8(seeded.clone()).unwrap(),
    );

    f.claude_cannot_run();
    let limited = f.json_under_limit(100);
    assert_eq!(limited.status.code(), Some(0), "{}", text(&limited.stderr));
    assert_eq!(limited.stdout, reference.stdout, "the same reading");
    assert_eq!(
        stderr_lines(&limited),
        stderr_lines(&reference) + 1,
        "one added warning: {}",
        text(&limited.stderr)
    );
    assert_eq!(
        fs::read(f.history_file()).unwrap(),
        seeded,
        "history unchanged"
    );
    for p in ["a", "b", "c", "d"] {
        assert_never_started(&f, p);
    }
}

#[test]
fn a_history_write_that_fails_another_way_leaves_the_reading_and_the_history() {
    let f = Fixture::signed_out();
    let seeded = f.padded_history();
    let reference = f.ok(&["profile", "usage", "--json"]);
    private_file(
        &f.history_file(),
        &String::from_utf8(seeded.clone()).unwrap(),
    );
    // The writers' lock cannot be opened, whatever the file-size limit.
    let lock = f.state().join("usage-history.lock");
    let _ = fs::remove_file(&lock);
    fs::create_dir(&lock).unwrap();

    f.claude_cannot_run();
    let failed = f.run(&["profile", "usage", "--json"]);
    assert_eq!(failed.status.code(), Some(0), "{}", text(&failed.stderr));
    assert_eq!(failed.stdout, reference.stdout, "the same reading");
    assert_eq!(stderr_lines(&failed), stderr_lines(&reference) + 1);
    assert_eq!(
        fs::read(f.history_file()).unwrap(),
        seeded,
        "history unchanged"
    );
    for p in ["a", "b", "c", "d"] {
        assert_never_started(&f, p);
    }
}
