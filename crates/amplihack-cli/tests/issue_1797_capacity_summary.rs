//! Issue #1797: the capacity summary of `profile usage`, `--summary-json`,
//! the usage history and the `capacity:` line of `rotate status`, end to end
//! through the binary with the rotate `Fixture` (temporary HOME and profile
//! root, a fake `claude`, `isolated(..)`; never a real `claude` or profile
//! root).
//!
//! The fixture: `work` is live in `~/.claude` at 90/40, `spare` 10/20 and
//! `extra` 50/50. A wrapper around the fake `claude` counts every start in
//! `$RECORD_DIR/starts`, so a run that should start nothing can be checked.
//!
//! Contract:
//! - The summary adds no probe: a table run, a `--json` run and a
//!   `--summary-json` run start `claude` the same number of times, one
//!   `/usage` per profile.
//! - Six lines follow a blank line after the table. `--json` is unchanged
//!   and has no summary; `--summary-json` holds the `--json` array.
//! - History is written only when `.auto-switch.d` exists, no names were
//!   given, no `--raw` and no credential variable; it never holds an e-mail
//!   address, even one Claude printed. The rotator writes nothing under a
//!   credential variable either.
//! - A history that exists but is refused (group-writable here) is read as
//!   empty, with one fixed warning on stderr, by `profile usage` and by
//!   `rotate status`; a missing one gives no warning.
//! - `--summary-json`'s `at` and the history line's `at` are taken after the
//!   window probes (and before any `--spend` probe).
//! - `rotate status` prints `capacity:` from the history and starts nothing.

#![cfg(target_os = "linux")]

use crate::support::exec_stub::write_executable;
use crate::support::profile_rotate::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Output;

const THRESHOLD_ENV: &str = "AMPLIHACK_PROFILE_USAGE_USABLE_SESSION_PCT";
const BANNER: &str = "You are currently using your subscription to power your Claude Code usage";

/// Wraps the fixture's fake `claude` so every start is counted.
fn counting(f: &Fixture) {
    let real = f.tools.join("claude.real");
    fs::rename(f.tools.join("claude"), &real).unwrap();
    write_executable(
        &f.tools.join("claude"),
        format!(
            "#!/bin/sh\necho start >> \"$RECORD_DIR/starts\"\nexec '{}' \"$@\"\n",
            real.display()
        ),
        0o755,
    );
}

/// Issue #3717: the figures of a `capacity:` line, read field by field so a
/// test checks the figures rather than the sentence: the headroom in
/// login-weeks, `N`, the usable count, the unknown count, the count from
/// older readings and the runway (`unknown`, or `~H h` and what follows).
fn capacity_figures(cap: &str) -> (String, u32, u32, u32, u32, String) {
    let (body, runway) = cap.split_once(", runway ").expect("a runway field");
    let runway = runway.split(" (as of ").next().unwrap_or_default();
    let words =
        |clause: &str| -> Vec<String> { clause.split_whitespace().map(str::to_string).collect() };
    let count = |clause: &str| words(clause)[0].parse::<u32>().expect("a count");
    let mut fields = (String::new(), 0, 0, 0, 0, runway.to_string());
    for clause in body.split(", ") {
        let w = words(clause);
        if let Some(rest) = clause.strip_prefix("capacity: headroom ") {
            let w = words(rest);
            fields.0 = w[0].clone();
            fields.1 = w[3].parse().expect("N");
        } else if clause.starts_with("usable ") {
            fields.2 = w[1].parse().expect("usable");
        } else if clause.ends_with(" unknown") {
            fields.3 = count(clause);
        } else if clause.contains(" from older readings ") {
            fields.4 = count(clause);
        }
    }
    fields
}

fn starts(f: &Fixture) -> usize {
    fs::read_to_string(f.records.join("starts"))
        .unwrap_or_default()
        .lines()
        .count()
}

fn state_dir(f: &Fixture) -> PathBuf {
    f.root.join(".auto-switch.d")
}

fn history(f: &Fixture) -> PathBuf {
    state_dir(f).join("usage-history.jsonl")
}

fn history_lines(f: &Fixture) -> Vec<String> {
    fs::read_to_string(history(f))
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .collect()
}

/// Turns recording on the way `profile usage` checks for it: a private
/// `.auto-switch.d`.
fn recording_on(f: &Fixture) {
    fs::create_dir_all(state_dir(f)).unwrap();
    fs::set_permissions(state_dir(f), fs::Permissions::from_mode(0o700)).unwrap();
}

fn usage(f: &Fixture, args: &[&str], env: &[(&str, &str)]) -> Output {
    let mut all = vec!["profile", "usage"];
    all.extend_from_slice(args);
    let mut c = f.cmd(&all);
    for (k, v) in env {
        c.env(k, v);
    }
    let out = c.output().unwrap();
    assert_no_secrets(&out);
    out
}

fn usage_ok(f: &Fixture, args: &[&str], env: &[(&str, &str)]) -> String {
    let out = usage(f, args, env);
    assert!(
        out.status.success(),
        "{}\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    text(&out.stdout)
}

/// Claude's `/usage` output for `p`, with an e-mail address in it.
fn usage_with_email(f: &Fixture, p: &str, session: u32, week: u32) {
    fs::write(
        f.canned.join(format!("{}.out", email(p))),
        format!(
            "{BANNER}\nLogged in as {}\n\nCurrent session: {session}% used\n\
             Current week (all models): {week}% used\n",
            email(p)
        ),
    )
    .unwrap();
}

const REFUSED: &str = "warning: usage history ignored (unsafe file)";

/// One history line `hours_ago` hours back, with every fixture profile at
/// `w`% of the week.
fn old_line(hours_ago: i64, w: u32) -> String {
    let at = chrono::Utc::now() - chrono::Duration::hours(hours_ago);
    let p = format!(r#"{{"s":0,"w":{w},"w_reset":null}}"#);
    format!(
        r#"{{"at":"{}","profiles":{{"work":{p},"spare":{p},"extra":{p}}}}}"#,
        at.format("%Y-%m-%dT%H:%M:%SZ")
    )
}

fn seed_history(f: &Fixture, body: &str, mode: u32) {
    fs::write(history(f), body).unwrap();
    fs::set_permissions(history(f), fs::Permissions::from_mode(mode)).unwrap();
}

/// The table row for profile `p`: the line whose first field is its name.
/// The live profile's label is `<name> (live)`, so the name is still the
/// first field.
fn row<'a>(out: &'a str, p: &str) -> &'a str {
    out.lines()
        .find(|l| l.split_whitespace().next() == Some(p))
        .unwrap_or_else(|| panic!("no row for {p}:\n{out}"))
}

fn summary_lines(stdout: &str) -> Vec<&str> {
    let (_, block) = stdout
        .split_once("\n\nweekly headroom")
        .unwrap_or_else(|| panic!("no summary after a blank line: {stdout}"));
    let mut v = vec!["weekly headroom"];
    // The Codex block (issue #2001) follows after one empty line.
    v.extend(block.lines().skip(1).take_while(|l| !l.is_empty()));
    v
}

#[test]
fn the_summary_follows_the_table_and_adds_no_probe() {
    let f = Fixture::new();
    counting(&f);
    let table = usage_ok(&f, &[], &[]);
    let after_table = starts(&f);
    for p in PROFILES {
        assert_eq!(f.usage_probes(p), 1, "{p} probed once");
    }
    // 60 + 80 + 50 points left of 300.
    assert!(
        table.contains("\n\nweekly headroom      1.90 login-weeks of 3 (63%)\n"),
        "{table}"
    );
    let lines = summary_lines(&table);
    assert_eq!(lines.len(), 6, "{table}");
    assert!(
        table.contains("\nusable now           3 of 3 logins (session < 95% and weekly < 100%)\n")
    );
    assert!(table.contains("\nnext session reset   none\n"), "{table}");
    assert!(
        table.contains("\nrunway               unknown\n"),
        "{table}"
    );
    assert!(table.contains(
        "\nunknown              0 profiles (no valid reading; excluded from all figures)\n"
    ));
    assert!(
        table.find("PROFILE").unwrap() < table.find("weekly headroom").unwrap(),
        "table first"
    );

    usage_ok(&f, &["--json"], &[]);
    let after_json = starts(&f) - after_table;
    usage_ok(&f, &["--summary-json"], &[]);
    let after_summary = starts(&f) - after_table - after_json;
    assert_eq!(
        after_table, after_json,
        "the table run starts no extra claude"
    );
    assert_eq!(
        after_summary, after_json,
        "--summary-json starts no extra claude"
    );
}

#[test]
fn json_has_no_summary_and_summary_json_holds_the_same_array() {
    let f = Fixture::new();
    let json: serde_json::Value = serde_json::from_str(&usage_ok(&f, &["--json"], &[])).unwrap();
    // Issue #2001 keeps `--json` a bare array of Claude rows.
    assert!(json.is_array(), "{json}");
    let both: serde_json::Value =
        serde_json::from_str(&usage_ok(&f, &["--summary-json"], &[])).unwrap();
    assert_eq!(both["profiles"], json, "the same rows in the same order");
    assert_eq!(both["codex"], serde_json::json!([]));
    let at = both["at"].as_str().unwrap();
    assert!(at.ends_with('Z') && at.len() == 20, "{at}");
    let s = &both["summary"];
    assert_eq!(s["valid_readings"], 3);
    assert_eq!(s["weekly_headroom_login_weeks"], 1.9);
    assert_eq!(s["weekly_headroom_pct"], 63.3);
    assert_eq!(s["usable_now"], 3);
    assert_eq!(s["unknown"], serde_json::json!([]));
    assert!(s["rate_login_weeks_per_hour"].is_null());
    assert!(s["runway_hours"].is_null());
}

/// Issue #2019: only `extra` is probed here. `work` and `spare` are
/// answered from fresh passive readings, which take no child process and
/// no socket, so neither of them races the 2 s deadline this test sets:
/// the one thing left on the clock is `extra`'s 30 s sleep against that
/// deadline, and a busy host can only make a sleep longer. The deadline is
/// the trigger, and the assertions are on the outcome, as
/// `docs/howto/keep-tests-passing-under-host-load.md` ("Test that a timeout
/// fires") requires.
///
/// Every assertion below is therefore one a slower host can only make
/// surer: the two passive profiles start no probe, and `extra`'s row is
/// the parent's own `timeout`. Nothing here counts `extra`'s record file,
/// which its stub writes only once it has spawned, inside the window the
/// deadline is cutting.
#[test]
fn a_timed_out_profile_is_unknown_never_zero_or_one_hundred() {
    let f = Fixture::new();
    f.passive(&[("work", 90, 40), ("spare", 10, 20)]);
    fs::write(f.canned.join(format!("{}.slow", email("extra"))), "").unwrap();
    let out = usage_ok(
        &f,
        &[],
        &[
            ("AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS", "300"),
            ("AMPLIHACK_PROFILE_USAGE_TIMEOUT_SECS", "2"),
        ],
    );
    // work 60 + spare 80 of 200; extra is out of every figure.
    assert!(
        out.contains("\nweekly headroom      1.40 login-weeks of 2 (70%)\n"),
        "{out}"
    );
    assert!(out.contains("\nunknown              1 profile ("), "{out}");
    // The passive rows kept their two profiles off the clock entirely. A
    // probe that never starts leaves no record, so a slower host only makes
    // these two more certainly 0.
    for p in ["work", "spare"] {
        assert_eq!(
            f.usage_probes(p),
            0,
            "{p} was read passively and must start no probe:\n{out}"
        );
    }
    // That `extra` was probed is read from its row rather than from the
    // stub's record file. `no reading (timeout)` is the parent's own
    // account of having started a probe and reached the deadline without an
    // answer, and it distinguishes `extra` from a profile that was never
    // probed at all, which is what the record file was here to rule out.
    // The record (`usage_probes("extra")`) is written by the child only
    // after it spawns, finds its e-mail address and redirects, all inside
    // the same 2 s window, so any assertion on that count, exactly one or
    // at least one alike, would reinstate the race this test exists to
    // remove.
    assert!(
        row(&out, "extra").contains("no reading (timeout)"),
        "extra is the row the deadline cut:\n{out}"
    );
    for p in ["work", "spare"] {
        assert!(
            !row(&out, p).contains("no reading"),
            "{p} was answered passively:\n{out}"
        );
    }
}

#[test]
fn the_threshold_flag_and_variable_change_usable_now() {
    let f = Fixture::new();
    let out = usage_ok(&f, &["--usable-session-pct", "80"], &[]);
    assert!(
        out.contains("\nusable now           2 of 3 logins (session < 80% and weekly < 100%)\n"),
        "work is at 90%: {out}"
    );
    let out = usage_ok(&f, &[], &[(THRESHOLD_ENV, "50")]);
    assert!(
        out.contains("usable now           1 of 3 logins (session < 50%"),
        "{out}"
    );
    let out = usage(&f, &[], &[(THRESHOLD_ENV, "most")]);
    assert!(out.status.success());
    assert!(
        text(&out.stderr).contains(&format!(
            "warning: ignored {THRESHOLD_ENV} \"most\" (use 1 to 100); using 95"
        )),
        "{}",
        text(&out.stderr)
    );
    assert!(text(&out.stdout).contains("(session < 95% and weekly < 100%)"));
}

#[test]
fn conflicting_or_out_of_range_flags_are_usage_errors() {
    let f = Fixture::new();
    counting(&f);
    for args in [
        &["--summary-json", "--json"][..],
        &["--summary-json", "--raw"],
        &["--usable-session-pct", "0"],
        &["--usable-session-pct", "101"],
        &["--usable-session-pct", "most"],
    ] {
        let out = usage(&f, args, &[]);
        assert_eq!(
            out.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    assert_eq!(starts(&f), 0, "a usage error probes nothing");
}

#[test]
fn raw_prints_no_summary() {
    let f = Fixture::new();
    let out = usage_ok(&f, &["--raw"], &[]);
    assert!(!out.contains("weekly headroom"), "{out}");
}

#[test]
fn history_is_written_only_for_a_whole_unfiltered_run_with_recording_on() {
    let f = Fixture::new();
    // Issue #1753: the fixture records each profile's account in this directory.
    fs::remove_dir_all(state_dir(&f)).unwrap();
    usage_ok(&f, &[], &[]);
    assert!(
        !state_dir(&f).exists(),
        "profile usage never creates .auto-switch.d"
    );

    recording_on(&f);
    usage_ok(&f, &[], &[]);
    let lines = history_lines(&f);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let v: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let names: Vec<&str> = v["profiles"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(names, ["extra", "spare", "work"]);
    assert_eq!(v["profiles"]["work"]["s"], 90);
    assert_eq!(v["profiles"]["work"]["w"], 40);
    assert_eq!(
        fs::metadata(history(&f)).unwrap().permissions().mode() & 0o777,
        0o600
    );

    usage_ok(&f, &["spare"], &[]);
    usage_ok(&f, &["--raw"], &[]);
    usage_ok(&f, &[], &[("ANTHROPIC_API_KEY", "sk-test-not-real")]);
    assert_eq!(
        history_lines(&f).len(),
        1,
        "filtered, raw and credential runs record nothing"
    );

    usage_ok(&f, &["--json"], &[]);
    usage_ok(&f, &["--summary-json"], &[]);
    assert_eq!(
        history_lines(&f).len(),
        3,
        "--json and --summary-json record"
    );
}

#[test]
fn an_email_claude_printed_reaches_neither_the_summary_nor_the_history() {
    let f = Fixture::new();
    recording_on(&f);
    for (p, s, w) in [("work", 90, 40), ("spare", 10, 20), ("extra", 50, 50)] {
        usage_with_email(&f, p, s, w);
    }
    let table = usage_ok(&f, &[], &[]);
    assert!(
        table.contains("weekly headroom      1.90 login-weeks of 3"),
        "{table}"
    );
    let both: serde_json::Value =
        serde_json::from_str(&usage_ok(&f, &["--summary-json"], &[])).unwrap();
    let summary = both["summary"].to_string();
    for p in PROFILES {
        assert!(!summary.contains(&email(p)), "{summary}");
    }
    assert!(!summary.contains('@'), "{summary}");
    let body = fs::read_to_string(history(&f)).unwrap();
    assert!(!body.contains('@'), "{body}");
    assert!(!body.contains("uuid-"), "{body}");
    assert!(!body.contains("SENTINEL"), "{body}");
}

#[test]
fn a_rotator_cycle_appends_one_line_of_the_profiles_it_measured() {
    let f = Fixture::new();
    f.ok(&["profile", "rotate"]);
    let lines = history_lines(&f);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let v: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    let p = v["profiles"].as_object().unwrap();
    assert!(
        p.contains_key("work"),
        "the live login under its profile: {v}"
    );
    assert!(p.contains_key("spare") && p.contains_key("extra"), "{v}");
    assert!(!lines[0].contains('@'), "{}", lines[0]);
}

#[test]
fn rotate_status_prints_the_capacity_line_and_starts_nothing() {
    let f = Fixture::new();
    counting(&f);
    let status = |f: &Fixture| text(&f.ok(&["profile", "rotate", "status"]).stdout);

    let out = status(&f);
    assert!(out.contains("\ncapacity: no recorded cycle\n"), "{out}");

    recording_on(&f);
    let at = chrono::Utc::now() - chrono::Duration::minutes(3);
    let line = format!(
        r#"{{"at":"{}","profiles":{{"work":{{"s":20,"w":30,"w_reset":null}},"spare":{{"s":100,"w":68,"w_reset":null}}}}}}"#,
        at.format("%Y-%m-%dT%H:%M:%SZ")
    );
    fs::write(history(&f), format!("{line}\n")).unwrap();
    fs::set_permissions(history(&f), fs::Permissions::from_mode(0o600)).unwrap();

    let out = status(&f);
    let cap = out
        .lines()
        .find(|l| l.starts_with("capacity: "))
        .unwrap_or_else(|| panic!("no capacity line: {out}"));
    assert!(
        cap.starts_with(
            "capacity: headroom 1.02 login-weeks of 2 (51%), usable 1 of 2 logins, runway unknown (as of "
        ),
        "{cap}"
    );
    assert!(cap.ends_with(", 3m ago)"), "{cap}");
    let last = out.find("\nlast cycle: ").expect("last cycle line");
    assert!(
        last < out.find("\ncapacity: ").unwrap(),
        "after last cycle: {out}"
    );
    assert_eq!(starts(&f), 0, "status started claude");

    // Issue #3717: a rotator line that did not read `spare` and marked
    // `extra` spent. `spare` counts from the `profile usage` line two hours
    // earlier, `extra` with no room. The status reads the history and
    // changes nothing: no byte of it, no writers' lock, no `claude`.
    let time = |ago: chrono::Duration| (chrono::Utc::now() - ago).format("%Y-%m-%dT%H:%M:%SZ");
    let p = |w: u32| format!(r#"{{"s":10,"w":{w},"w_reset":null}}"#);
    let body = format!(
        "{}\n{}\n",
        format_args!(
            r#"{{"at":"{}","by":"usage","profiles":{{"work":{},"spare":{},"extra":{}}}}}"#,
            time(chrono::Duration::hours(2)),
            p(30),
            p(40),
            p(50)
        ),
        format_args!(
            r#"{{"at":"{}","by":"rotate","profiles":{{"work":{}}},"unknown":["spare"],"spent":{{"extra":{{"reset_in":172800,"w_after":0}}}}}}"#,
            time(chrono::Duration::minutes(1)),
            p(31)
        ),
    );
    fs::write(history(&f), &body).unwrap();
    fs::set_permissions(history(&f), fs::Permissions::from_mode(0o600)).unwrap();
    let out = status(&f);
    let cap = out
        .lines()
        .find(|l| l.starts_with("capacity: "))
        .unwrap_or_else(|| panic!("no capacity line: {out}"));
    // 69 + 60 + 0 points of 3 logins, `spare` from the older line. It had
    // room, so the runway is that line's, which has no history for a rate.
    assert_eq!(
        capacity_figures(cap),
        ("1.29".to_string(), 3, 2, 0, 1, "unknown".to_string()),
        "{cap}"
    );
    assert_eq!(fs::read_to_string(history(&f)).unwrap(), body, "unchanged");
    assert!(
        !state_dir(&f).join("usage-history.lock").exists(),
        "status took no writers' lock"
    );
    assert_eq!(starts(&f), 0, "status started claude");
}

#[test]
fn a_rotator_cycle_under_a_credential_variable_records_nothing() {
    let f = Fixture::new();
    let out = f
        .cmd(&["profile", "rotate"])
        .env("ANTHROPIC_API_KEY", "sk-test-not-real")
        .output()
        .unwrap();
    assert_no_secrets(&out);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert!(
        state_dir(&f).is_dir(),
        "the rotator set up its state directory"
    );
    assert!(!history(&f).exists(), "{:?}", history_lines(&f));
}

#[test]
fn a_group_writable_history_is_ignored_with_one_warning_by_profile_usage() {
    let f = Fixture::new();
    recording_on(&f);
    // Every profile was at 0% five hours ago, so a trusted history gives a
    // rate.
    seed_history(&f, &format!("{}\n", old_line(5, 0)), 0o600);
    let out = usage(&f, &["--summary-json"], &[]);
    assert!(out.status.success());
    assert!(
        !text(&out.stderr).contains(REFUSED),
        "{}",
        text(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(
        v["summary"]["rate_login_weeks_per_hour"].is_number(),
        "control: {v}"
    );

    seed_history(&f, &format!("{}\n", old_line(5, 0)), 0o664);
    let out = usage(&f, &["--summary-json"], &[]);
    assert!(out.status.success());
    let err = text(&out.stderr);
    assert_eq!(err.matches(REFUSED).count(), 1, "{err}");
    assert!(!err.contains(&*f.root.to_string_lossy()), "no path: {err}");
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(v["summary"]["rate_login_weeks_per_hour"].is_null(), "{v}");
    assert!(v["summary"]["runway_hours"].is_null(), "{v}");

    let table = usage(&f, &[], &[]);
    assert_eq!(text(&table.stderr).matches(REFUSED).count(), 1);
    assert!(
        text(&table.stdout).contains("\nrunway               unknown\n"),
        "{}",
        text(&table.stdout)
    );
}

#[test]
fn a_missing_history_gives_no_warning() {
    let f = Fixture::new();
    recording_on(&f);
    let out = usage(&f, &["--summary-json"], &[]);
    assert!(
        !text(&out.stderr).contains("usage history"),
        "{}",
        text(&out.stderr)
    );
    let out = f.ok(&["profile", "rotate", "status"]);
    assert!(
        !text(&out.stderr).contains("usage history"),
        "{}",
        text(&out.stderr)
    );
}

#[test]
fn rotate_status_ignores_a_group_writable_history_with_one_warning() {
    let f = Fixture::new();
    recording_on(&f);
    seed_history(&f, &format!("{}\n", old_line(1, 30)), 0o664);
    let out = f.ok(&["profile", "rotate", "status"]);
    let stdout = text(&out.stdout);
    assert!(
        stdout.contains("\ncapacity: no recorded cycle\n"),
        "{stdout}"
    );
    let err = text(&out.stderr);
    assert_eq!(err.matches(REFUSED).count(), 1, "{err}");
}

#[test]
fn the_summary_and_history_time_is_taken_after_the_probes() {
    let f = Fixture::new();
    recording_on(&f);
    let real = f.tools.join("claude.real");
    fs::rename(f.tools.join("claude"), &real).unwrap();
    write_executable(
        &f.tools.join("claude"),
        format!(
            "#!/bin/sh\ncase \"$1\" in --version) exec '{0}' \"$@\" ;; esac\nsleep 1\nexec '{0}' \"$@\"\n",
            real.display()
        ),
        0o755,
    );
    let t0 = chrono::Utc::now().timestamp();
    let v: serde_json::Value =
        serde_json::from_str(&usage_ok(&f, &["--summary-json"], &[])).unwrap();
    let at = v["at"].as_str().unwrap();
    let secs = chrono::DateTime::parse_from_rfc3339(at)
        .unwrap()
        .timestamp();
    // At least one second after `t0`, in whole seconds.
    assert!(secs > t0, "at {at} is before the probes ended ({t0})");
    let lines = history_lines(&f);
    assert_eq!(lines.len(), 1, "{lines:?}");
    let h: serde_json::Value = serde_json::from_str(&lines[0]).unwrap();
    assert_eq!(h["at"], at, "the history line has the same time");
}
