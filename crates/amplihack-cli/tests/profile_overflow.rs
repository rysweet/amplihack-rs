//! Issue #1606: credit-backed overflow profiles, end to end through the
//! binary. Every run uses the rotate `Fixture` (temporary HOME and profile
//! root, a fake `claude`, `isolated(..)`): `work` is live at 90/40, `spare`
//! reads 10/20 and `extra` 50/50 unless a test changes them.
//!
//! Contract:
//! - `profile overflow add <name>` marks an existing profile, writing
//!   `overflow=` last in `<root>/.auto-switch`; idempotent. Warns when the
//!   name is also excluded or is the `.default` profile. Prints the cost
//!   note (real money, https://claude.ai/settings/usage).
//! - `profile overflow remove <name>`: idempotent, any valid name.
//! - `profile overflow list`: the names in config order, with any block.
//! - `profile overflow clear <name>`: lifts a spend block under the rotate
//!   state lock (`<root>/.auto-switch.d/lock`), retrying ~10 s, then fails
//!   with "rotator busy, retry". No block: exit 0, ledger untouched.
//! - A corrupt `.auto-switch` is an error and is never rewritten.
//! - `profile rotate` moves onto an overflow profile only when every plan
//!   login is out (`reason=overflow-in`, `last_cycle.overflow = "in"`),
//!   stays on it (`"on"`), and moves off as soon as a plan login has
//!   capacity (`reason=overflow-out`, `"out"`).
//! - A spend-limit reading on a credit login writes no block (issue #3627).
//!   A spend-limit answer to the call before a move onto it stores one block in
//!   `overflow_blocked` with `reason: "spend_limit"` and writes one log line
//!   containing `ALERT` and `spend limit`; Claude's own text is never logged.
//! - With no plan reset known, nothing moves onto overflow unless
//!   `--overflow-unknown-reset 1` is given.
//! - `profile overflow add <name> --tier N` sets the tier; `list` prints
//!   `name  tier N  marked` in tier order (issue #1804).
//! - `rotate status` prints `overflow:` and `on overflow:` lines;
//!   `profile usage --json` rows carry `overflow` and
//!   `overflow_blocked_until`.

#![cfg(target_os = "linux")]

use crate::support::profile_rotate::*;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SPEND_LIMIT_OUT: &str = "You've hit your org's monthly spend limit · contact your admin\n";

fn auto_switch(f: &Fixture) -> PathBuf {
    f.root.join(".auto-switch")
}

fn stdout(out: &std::process::Output) -> String {
    text(&out.stdout)
}

fn stderr(out: &std::process::Output) -> String {
    text(&out.stderr)
}

fn mark(f: &Fixture, name: &str) {
    f.ok(&["profile", "overflow", "add", name]);
}

/// `extra` is overflow; every plan login (work, spare) is exhausted and
/// resets in 3 hours, beyond the default 30-minute wait.
fn all_plan_logins_out(f: &Fixture) {
    mark(f, "extra");
    f.usage_resetting("work", 100, 40, 3);
    f.usage_resetting("spare", 100, 100, 3);
    f.usage("extra", 100, 100);
}

/// As [`all_plan_logins_out`], with no plan reset time known.
fn all_plan_logins_out_unknown_reset(f: &Fixture) {
    mark(f, "extra");
    f.usage("work", 100, 40);
    f.usage("spare", 100, 100);
    f.usage("extra", 100, 100);
}

fn spend_limited(f: &Fixture, p: &str) {
    fs::write(f.canned.join(format!("{}.out", email(p))), SPEND_LIMIT_OUT).unwrap();
}

// --- Marking ---------------------------------------------------------------

#[test]
fn add_writes_overflow_last_and_is_idempotent() {
    let f = Fixture::new();
    let out = f.ok(&["profile", "overflow", "add", "extra"]);
    let note = format!("{}{}", stdout(&out), stderr(&out));
    assert!(note.contains("https://claude.ai/settings/usage"), "{note}");
    assert!(note.contains("billed"), "{note}");
    assert!(note.contains("tier 1"), "{note}");
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=off\nthreshold=90\nexclude=\noverflow=extra\n"
    );
    f.ok(&["profile", "overflow", "add", "extra"]);
    f.ok(&["profile", "overflow", "add", "spare"]);
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=off\nthreshold=90\nexclude=\noverflow=extra,spare\n",
        "no duplicate; config order kept"
    );
    let out = f.ok(&["profile", "overflow", "add", "spare", "--tier", "2"]);
    assert!(
        stdout(&out).contains("moved from tier 1 to tier 2"),
        "{}",
        stdout(&out)
    );
    f.ok(&["profile", "overflow", "add", "spare"]);
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=off\nthreshold=90\nexclude=\noverflow=extra,spare:2\n",
        "a repeated add without --tier keeps the tier"
    );
    let list = stdout(&f.ok(&["profile", "overflow", "list"]));
    assert!(
        list.starts_with("extra  tier 1  marked\nspare  tier 2  marked"),
        "{list}"
    );
    let out = f.run(&["profile", "overflow", "add", "spare", "--tier", "10"]);
    assert!(!out.status.success(), "tier 10 is out of range");
}

#[test]
fn add_keeps_the_existing_switch_settings() {
    let f = Fixture::new();
    private_file(&auto_switch(&f), "enabled=on\nthreshold=75\nexclude=work\n");
    mark(&f, "extra");
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=on\nthreshold=75\nexclude=work\noverflow=extra\n"
    );
}

#[test]
fn add_of_an_unknown_profile_fails_and_names_it() {
    let f = Fixture::new();
    let out = f.run(&["profile", "overflow", "add", "nosuch"]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("nosuch"), "{}", stderr(&out));
    assert!(!auto_switch(&f).exists(), "nothing written");
}

#[test]
fn add_of_an_invalid_name_fails() {
    let f = Fixture::new();
    for bad in ["../x", ".hidden", "a/b"] {
        let out = f.run(&["profile", "overflow", "add", bad]);
        assert!(!out.status.success(), "{bad}");
    }
    assert!(!auto_switch(&f).exists());
}

#[test]
fn remove_is_idempotent_and_accepts_any_valid_name() {
    let f = Fixture::new();
    mark(&f, "extra");
    mark(&f, "spare");
    f.ok(&["profile", "overflow", "remove", "extra"]);
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=off\nthreshold=90\nexclude=\noverflow=spare\n"
    );
    f.ok(&["profile", "overflow", "remove", "extra"]);
    f.ok(&["profile", "overflow", "remove", "never-existed"]);
    f.ok(&["profile", "overflow", "remove", "spare"]);
    assert_eq!(
        fs::read_to_string(auto_switch(&f)).unwrap(),
        "enabled=off\nthreshold=90\nexclude=\n",
        "an empty list leaves no overflow= line"
    );
}

#[test]
fn list_prints_the_names_in_config_order() {
    let f = Fixture::new();
    let out = f.ok(&["profile", "overflow", "list"]);
    assert_eq!(stdout(&out), "overflow: none\n");
    mark(&f, "spare");
    mark(&f, "extra");
    let s = stdout(&f.ok(&["profile", "overflow", "list"]));
    let (a, b) = (s.find("spare").unwrap(), s.find("extra").unwrap());
    assert!(a < b, "{s}");
}

#[test]
fn add_warns_when_the_profile_is_excluded() {
    let f = Fixture::new();
    private_file(
        &auto_switch(&f),
        "enabled=on\nthreshold=90\nexclude=extra\n",
    );
    let out = f.ok(&["profile", "overflow", "add", "extra"]);
    let e = stderr(&out);
    assert!(e.contains("warning") && e.contains("exclude"), "{e}");
}

#[test]
fn add_warns_when_the_profile_is_the_default() {
    let f = Fixture::new();
    f.ok(&["profile", "switch", "extra"]);
    let out = f.ok(&["profile", "overflow", "add", "extra"]);
    let e = stderr(&out);
    assert!(e.contains("warning") && e.contains("default"), "{e}");
}

#[test]
fn a_corrupt_switch_file_is_an_error_and_is_not_rewritten() {
    let f = Fixture::new();
    let body = "enabled=sometimes\n";
    private_file(&auto_switch(&f), body);
    for args in [
        &["profile", "overflow", "add", "extra"][..],
        &["profile", "overflow", "remove", "extra"],
        &["profile", "overflow", "list"],
    ] {
        let out = f.run(args);
        assert!(!out.status.success(), "{args:?}");
        assert_eq!(
            fs::read_to_string(auto_switch(&f)).unwrap(),
            body,
            "{args:?}"
        );
    }
}

#[test]
fn auto_switch_exclude_keeps_the_overflow_mark() {
    let f = Fixture::new();
    mark(&f, "extra");
    f.ok(&["profile", "auto-switch", "exclude", "work"]);
    let raw = fs::read_to_string(auto_switch(&f)).unwrap();
    assert!(raw.contains("exclude=work\n"), "{raw}");
    assert!(raw.ends_with("overflow=extra\n"), "{raw}");
}

// --- clear -----------------------------------------------------------------

#[test]
fn clear_without_a_block_is_a_no_op() {
    let f = Fixture::new();
    f.ok(&["profile", "overflow", "clear", "extra"]);
    f.ok(&["profile", "overflow", "clear", "not-a-profile"]);
    assert!(f.ledger().is_none(), "clear never creates the ledger");
}

#[test]
fn clear_while_the_state_lock_is_held_fails_busy() {
    use fs4::fs_std::FileExt;
    let f = Fixture::new();
    f.ok(&["profile", "rotate"]); // creates the state directory and ledger
    let before = fs::read(f.rotate_dir().join("ledger.json")).unwrap();
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(f.root.join(".auto-switch.d").join("lock"))
        .unwrap();
    assert!(FileExt::try_lock_exclusive(&lock).unwrap());
    let start = Instant::now();
    let out = f.run(&["profile", "overflow", "clear", "extra"]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("rotator busy, retry"),
        "{}",
        stderr(&out)
    );
    assert!(
        start.elapsed() >= Duration::from_secs(5),
        "it retries first"
    );
    assert_eq!(
        fs::read(f.rotate_dir().join("ledger.json")).unwrap(),
        before,
        "never written without the lock"
    );
}

// --- Rotator policy --------------------------------------------------------

#[test]
fn an_overflow_profile_is_not_chosen_while_a_plan_login_has_capacity() {
    let f = Fixture::new();
    mark(&f, "spare"); // 10/20: the best reading, but credit-backed
    let out = f.ok(&["profile", "rotate"]);
    assert!(
        stdout(&out).contains("swap work->extra") && stdout(&out).contains("reason=threshold"),
        "{}",
        stdout(&out)
    );
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    let ledger = f.ledger().unwrap();
    assert!(ledger["last_cycle"].get("overflow").is_none(), "{ledger}");
}

#[test]
fn moves_onto_overflow_when_every_plan_login_is_out() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    let out = f.ok(&["profile", "rotate"]);
    let s = stdout(&out);
    assert!(
        s.contains("swap work->extra") && s.contains("reason=overflow-in"),
        "{s}"
    );
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    assert!(
        s.contains("overflow: on extra; no measured plan login below 100%"),
        "{s}"
    );
    f.assert_each_login_once();
    let ledger = f.ledger().unwrap();
    assert_eq!(ledger["live"], "extra");
    assert_eq!(ledger["last_cycle"]["outcome"], "swapped");
    assert_eq!(ledger["last_cycle"]["overflow"], "in");
    assert!(
        ledger.get("alert").is_none(),
        "capacity for the hook: {ledger}"
    );
}

#[test]
fn a_known_plan_reset_is_logged_with_the_move() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("overflow: on extra"), "{s}");
    assert!(!s.contains("next plan reset unknown"), "{s}");
}

#[test]
fn an_unknown_plan_reset_spends_nothing_by_default() {
    let f = Fixture::new();
    all_plan_logins_out_unknown_reset(&f);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("ALERT: no profile has capacity"), "{s}");
    assert!(!s.contains("reason=overflow-in"), "{s}");
    assert_eq!(ino(&f.home_login()), Some(f.live_ino), "nothing moved");
}

#[test]
fn an_unknown_plan_reset_spends_only_with_the_opt_in() {
    let f = Fixture::new();
    all_plan_logins_out_unknown_reset(&f);
    let s = stdout(&f.ok(&["profile", "rotate", "--overflow-unknown-reset", "1"]));
    assert!(s.contains("reason=overflow-in"), "{s}");
    assert!(
        s.contains(
            "overflow: on extra; no measured plan login below 100%, next plan reset unknown"
        ),
        "{s}"
    );
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
}

#[test]
fn a_dry_run_onto_overflow_moves_nothing() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    let out = f.ok(&["profile", "rotate", "--dry-run"]);
    assert!(stdout(&out).contains("would"), "{}", stdout(&out));
    assert_eq!(ino(&f.home_login()), Some(f.live_ino));
}

#[test]
fn stays_on_overflow_then_moves_off_when_a_plan_login_recovers() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    // Issue #3504: extra is below a full session window, which would block it.
    f.usage("extra", 50, 50);
    f.ok(&["profile", "rotate"]);
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));

    let out = f.ok(&["profile", "rotate"]);
    assert!(!stdout(&out).contains("swap "), "{}", stdout(&out));
    let ledger = f.ledger().unwrap();
    assert_eq!(ledger["last_cycle"]["outcome"], "stayed");
    assert_eq!(ledger["last_cycle"]["overflow"], "on");

    // spare is back, only just under the thresholds; the hold (default 1h)
    // and upgrade margin do not apply to leaving credits. Issue #3181: in a
    // later window, since use never falls in the window it was read at 100% in.
    f.usage_resetting("spare", 80, 80, 5);
    let out = f.ok(&["profile", "rotate"]);
    let s = stdout(&out);
    assert!(
        s.contains("swap extra->spare") && s.contains("reason=overflow-out"),
        "{s}"
    );
    assert!(
        s.contains("overflow: off extra; back on plan profile spare"),
        "{s}"
    );
    assert_eq!(ino(&f.home_login()), Some(f.spare_ino));
    let ledger = f.ledger().unwrap();
    assert_eq!(ledger["last_cycle"]["overflow"], "out");

    // And it does not flap back.
    let out = f.ok(&["profile", "rotate"]);
    assert!(!stdout(&out).contains("swap "), "{}", stdout(&out));
    assert!(f.ledger().unwrap()["last_cycle"].get("overflow").is_none());
}

#[test]
fn unmarking_mid_run_takes_effect_next_cycle() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "overflow", "remove", "extra"]);
    let out = f.ok(&["profile", "rotate"]);
    assert!(!stdout(&out).contains("swap "), "{}", stdout(&out));
    assert_eq!(ino(&f.home_login()), Some(f.live_ino));
    assert_eq!(f.ledger().unwrap()["last_cycle"]["outcome"], "alerted");
}

#[test]
fn a_spend_reading_on_the_live_credit_login_writes_no_block() {
    // Issue #3627: the probe cannot see a member's individual spend limit,
    // so a credit login is blocked only by a declined call, never by its
    // reading.
    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "rotate"]);
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));

    spend_limited(&f, "extra");
    for _ in 0..3 {
        f.ok(&["profile", "rotate"]);
    }
    let ledger = f.ledger().unwrap();
    assert!(ledger.get("overflow_blocked").is_none(), "{ledger}");
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    let log = f.log();
    assert!(
        !log.contains("You've hit"),
        "Claude's text is never logged: {log}"
    );
}

#[test]
fn a_spend_limit_answer_to_the_entry_call_keeps_the_rotator_off_a_candidate() {
    // Issue #3627: the fake `claude` answers the entry call on `extra` with
    // the spend-limit text. The first cycle has no ledger yet, so the block
    // is handed on and the next cycle applies it.
    let f = Fixture::new();
    all_plan_logins_out(&f);
    spend_limited(&f, "extra");
    for _ in 0..2 {
        let out = f.ok(&["profile", "rotate"]);
        assert!(!stdout(&out).contains("swap "), "{}", stdout(&out));
    }
    assert_eq!(ino(&f.home_login()), Some(f.live_ino));
    let ledger = f.ledger().unwrap();
    assert_eq!(
        ledger["overflow_blocked"]["extra"]["reason"], "spend_limit",
        "{ledger}"
    );
    let block = &ledger["overflow_blocked"]["extra"];
    assert!(block["until"].as_i64().unwrap() > block["at"].as_i64().unwrap());

    // list shows the block; clear lifts it.
    let s = stdout(&f.ok(&["profile", "overflow", "list"]));
    assert!(s.contains("extra") && s.contains("spend_limit"), "{s}");
    f.ok(&["profile", "overflow", "clear", "extra"]);
    let ledger = f.ledger().unwrap();
    assert!(ledger.get("overflow_blocked").is_none(), "{ledger}");
}

// --- Display ---------------------------------------------------------------

#[test]
fn rotate_status_shows_overflow_and_whether_it_is_used() {
    let f = Fixture::new();
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("overflow: -\n"), "{s}");
    assert!(s.contains("on overflow: "), "{s}");

    all_plan_logins_out(&f);
    f.ok(&["profile", "rotate"]);
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("overflow: extra"), "{s}");
    assert!(s.contains("on overflow: yes (extra)"), "{s}");
    assert!(s.contains(" overflow=in"), "{s}");
}

#[test]
fn profile_usage_json_marks_overflow_rows() {
    let f = Fixture::new();
    mark(&f, "extra");
    let out = f.ok(&["profile", "usage", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    let rows = v.as_array().expect("still a top-level array");
    assert!(!rows.is_empty());
    for row in rows {
        let name = row["profile"].as_str().unwrap();
        assert_eq!(row["overflow"], (name == "extra"), "{row}");
        assert!(row.get("overflow_blocked_until").is_some(), "{row}");
        assert!(row["overflow_blocked_until"].is_null(), "{row}");
    }
}

#[test]
fn profile_usage_table_marks_overflow_and_running_on_overflow() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    let s = stdout(&f.ok(&["profile", "usage"]));
    assert!(s.contains("overflow"), "{s}");
    assert!(!s.contains("running on overflow"), "{s}");
    f.ok(&["profile", "rotate"]);
    let s = stdout(&f.ok(&["profile", "usage"]));
    assert!(s.contains("running on overflow: extra"), "{s}");
}

#[test]
fn a_damaged_ledger_never_moves_onto_overflow() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "rotate", "--dry-run"]); // creates the parent state directory
    fs::create_dir_all(f.rotate_dir()).unwrap();
    fs::set_permissions(f.rotate_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    // Version 0 is unsupported; unknown fields are accepted (#1659).
    private_file(
        &f.rotate_dir().join("ledger.json"),
        "{\"version\":0,\"surprise\":1}",
    );
    let _ = f.run(&["profile", "rotate"]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.live_ino),
        "fail closed on spend"
    );
    f.assert_each_login_once();
}

#[test]
fn an_unknown_ledger_field_does_not_block_overflow() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "rotate", "--dry-run"]);
    fs::create_dir_all(f.rotate_dir()).unwrap();
    fs::set_permissions(f.rotate_dir(), fs::Permissions::from_mode(0o700)).unwrap();
    private_file(
        &f.rotate_dir().join("ledger.json"),
        "{\"version\":1,\"surprise\":1}",
    );
    let out = f.ok(&["profile", "rotate"]);
    let s = stdout(&out);
    assert!(
        s.contains("swap work->extra") && s.contains("reason=overflow-in"),
        "{s}"
    );
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    f.assert_each_login_once();
    let ledger = f.ledger().unwrap();
    assert_eq!(ledger["live"], "extra");
    assert_eq!(ledger["last_cycle"]["outcome"], "swapped");
    assert_eq!(ledger["last_cycle"]["overflow"], "in");
}

#[test]
fn rotate_help_documents_overflow_wait_and_the_subcommand_exists() {
    let f = Fixture::new();
    let s = stdout(&f.ok(&["profile", "rotate", "--help"]));
    assert!(s.contains("--overflow-wait"), "{s}");
    let s = stdout(&f.ok(&["profile", "overflow", "--help"]));
    for sub in ["add", "remove", "list", "clear"] {
        assert!(s.contains(sub), "{sub}: {s}");
    }
}

// --- Evidence for "on credits" and list details (issue #1606, step 7) ------

/// Rotates onto `extra` for plan reasons, then marks it: `extra` is live and
/// marked, but the ledger has no overflow tag, so it is not on credits.
fn live_on_a_marked_profile_with_capacity(f: &Fixture) {
    f.usage("spare", 100, 100);
    f.usage("extra", 10, 20);
    let out = f.ok(&["profile", "rotate"]);
    assert!(
        stdout(&out).contains("reason=threshold"),
        "{}",
        stdout(&out)
    );
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    mark(f, "extra");
}

#[test]
fn rotate_status_needs_a_ledger_tag_to_say_on_overflow() {
    let f = Fixture::new();
    live_on_a_marked_profile_with_capacity(&f);
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("overflow: extra"), "{s}");
    assert!(!s.contains("on overflow: yes"), "no in/on tag: {s}");
    assert!(s.contains("on overflow: no"), "{s}");
}

#[test]
fn rotate_status_says_on_overflow_while_staying_on_them() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    // Issue #3504: extra is below a full session window, which would block it.
    f.usage("extra", 50, 50);
    f.ok(&["profile", "rotate"]);
    f.ok(&["profile", "rotate"]);
    let ledger = f.ledger().unwrap();
    assert_eq!(ledger["last_cycle"]["overflow"], "on", "{ledger}");
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("on overflow: yes (extra)"), "{s}");
}

#[test]
fn profile_usage_needs_a_reached_limit_to_say_running_on_overflow() {
    let f = Fixture::new();
    live_on_a_marked_profile_with_capacity(&f);
    let s = stdout(&f.ok(&["profile", "usage"]));
    assert!(s.contains("overflow"), "{s}");
    assert!(!s.contains("running on overflow"), "capacity remains: {s}");
}

#[test]
fn rotate_status_names_a_default_that_is_an_overflow_profile() {
    // D7: `.default` bypasses the rotator, so status says so.
    let f = Fixture::new();
    f.ok(&["profile", "switch", "extra"]);
    mark(&f, "extra");
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("default: extra"), "{s}");
    f.ok(&["profile", "overflow", "remove", "extra"]);
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(!s.contains("default: "), "{s}");
}

/// `extra` is overflow and `spare` (10/20) still has capacity.
fn plan_capacity_left(f: &Fixture) {
    mark(f, "extra");
}

/// A `profile switch` pin wins over the overflow policy in both directions
/// ("Pin and overflow"): switched onto overflow `extra` with plan capacity
/// left, the cycle holds and status says credits are being spent; switched
/// onto plan login `spare` with every plan login out, the cycle holds and
/// never moves onto credits. `switch --none` hands the choice back.
#[test]
fn a_switch_pin_wins_over_the_overflow_policy() {
    let f = Fixture::new();
    plan_capacity_left(&f);
    f.ok(&["profile", "switch", "extra"]);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("skip: held by switch to extra"), "{s}");
    assert!(!s.contains("reason=overflow-out"), "{s}");
    let l = f.ledger().unwrap();
    assert_eq!(l["live"], "extra", "{l}");
    let st = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(
        st.contains("on overflow: yes (extra, held by switch)"),
        "{st}"
    );
    f.ok(&["profile", "switch", "--none"]);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("reason=overflow-out"), "released: {s}");

    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "switch", "spare"]);
    let s = stdout(&f.ok(&["profile", "rotate"]));
    assert!(s.contains("skip: held by switch to spare"), "{s}");
    assert!(!s.contains("reason=overflow-in"), "{s}");
    let l = f.ledger().unwrap();
    assert_eq!(l["live"], "spare", "{l}");
    assert!(l["last_cycle"].get("overflow").is_none(), "{l}");
    let st = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(st.contains("on overflow: no"), "{st}");
}

/// D7: `.default` bypasses the rotator for launches, and the rotator's
/// verdict does not depend on it. A `profile switch` pin does change it; that
/// is `rotate::tests_pin_overflow`. The same cycle, with `.default` unset or
/// naming the overflow profile or a plan profile, moves the same login with
/// the same reason and records the same overflow tag.
///
/// Issue #1860: each run reads a private, empty process table, so a session
/// running elsewhere on the host cannot change one run's verdict and not
/// another's. A failure prints the rotator's stdout, which has already passed
/// `assert_no_secrets`.
#[test]
fn the_default_pointer_does_not_change_the_rotators_verdict() {
    type Setup = fn(&Fixture);
    let setups: [(&str, Setup); 2] = [
        ("every plan login out", all_plan_logins_out),
        ("plan capacity left", plan_capacity_left),
    ];
    for (what, setup) in setups {
        let verdict = |default: Option<&str>| {
            let f = Fixture::new();
            setup(&f);
            if let Some(d) = default {
                // The pointer alone, as an older `profile switch` or a hand
                // edit leaves it. Since #1701 `profile switch` also moves the
                // login and pins rotation, and the pin holds every cycle
                // (see "Pin and overflow"), so it cannot set up this case.
                private_file(&f.root.join(".default"), &format!("{d}\n"));
            }
            let s = stdout(&f.ok(&["profile", "rotate"]));
            let reason = s
                .split_whitespace()
                .find(|w| w.starts_with("reason="))
                .map(str::to_string);
            let l = f.ledger().unwrap();
            (
                (
                    reason,
                    l["live"].clone(),
                    l["last_cycle"]["outcome"].clone(),
                    l["last_cycle"].get("overflow").cloned(),
                ),
                s,
            )
        };
        let (base, base_out) = verdict(None);
        assert!(
            base.0.is_some(),
            "{what}: the cycle swaps: {base:?}\nstdout:\n{base_out}"
        );
        for d in ["extra", "work", "spare"] {
            let (got, out) = verdict(Some(d));
            assert_eq!(
                got, base,
                "{what}, .default = {d}\nstdout:\n{out}\nbaseline stdout:\n{base_out}"
            );
        }
    }
}

/// Issue #1860: the rotator's session check reads the fixture's process
/// table, not the host's. A synthetic session holding `spare` makes `spare`
/// a running session, so the cycle does not move `work`'s login onto it;
/// without that session the same fixture moves onto `spare`. Before the fix
/// the scan read the host's `/proc`, saw neither, and the verdict depended
/// on whatever else ran on the machine.
#[test]
fn the_rotator_sees_sessions_only_through_the_fixtures_process_table() {
    // Issue #3988: a session on spare no longer keeps the rotator off it
    // where a link can be made; the move leaves the link in spare's folder.
    // With an empty table and with a session, the rotator moves the same.
    let free = Fixture::new();
    let s = stdout(&free.ok(&["profile", "rotate"]));
    let l = free.ledger().unwrap();
    assert_eq!(
        l["live"], "spare",
        "an empty table leaves spare free: live={} outcome={}\nstdout:\n{s}",
        l["live"], l["last_cycle"]["outcome"]
    );

    let held = Fixture::new();
    let fake = crate::support::fake_proc::FakeProc::new();
    fake.process(crate::support::fake_proc::FAKE_PID_BASE)
        .cmdline(&["claude"])
        .status('S')
        .environ(&[(
            "CLAUDE_CONFIG_DIR",
            held.root.join("spare").to_str().unwrap(),
        )]);
    held.with_proc(&fake);
    let s = stdout(&held.ok(&["profile", "rotate"]));
    let l = held.ledger().unwrap();
    assert_eq!(
        l["live"], "spare",
        "a session on spare keeps nothing out: live={} outcome={}\nstdout:\n{s}",
        l["live"], l["last_cycle"]["outcome"]
    );
    assert!(
        crate::support::profile_rotate::is_link(&held.slot("spare")),
        "spare's folder holds the link\nstdout:\n{s}"
    );
}

#[test]
fn list_marks_a_profile_with_no_directory_as_missing() {
    let f = Fixture::new();
    private_file(
        &auto_switch(&f),
        "enabled=off\nthreshold=90\nexclude=\noverflow=extra,ghost\n",
    );
    let s = stdout(&f.ok(&["profile", "overflow", "list"]));
    let ghost = s
        .lines()
        .find(|l| l.starts_with("ghost"))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(ghost.contains("missing"), "{s}");
    let extra = s
        .lines()
        .find(|l| l.starts_with("extra"))
        .unwrap_or_else(|| panic!("{s}"));
    assert!(!extra.contains("missing"), "{s}");
    assert!(s.find("extra").unwrap() < s.find("ghost").unwrap(), "{s}");
}

#[test]
fn list_with_a_damaged_ledger_warns_and_still_lists() {
    let f = Fixture::new();
    mark(&f, "extra");
    f.ok(&["profile", "rotate", "--dry-run"]);
    fs::create_dir_all(f.rotate_dir()).unwrap();
    private_file(&f.rotate_dir().join("ledger.json"), "{not json");
    let out = f.ok(&["profile", "overflow", "list"]);
    assert!(stdout(&out).contains("extra"), "{}", stdout(&out));
    assert!(stderr(&out).contains("warning"), "{}", stderr(&out));
}

#[test]
fn rotate_status_with_a_damaged_ledger_says_blocks_are_unknown() {
    let f = Fixture::new();
    mark(&f, "extra");
    f.ok(&["profile", "rotate", "--dry-run"]);
    fs::create_dir_all(f.rotate_dir()).unwrap();
    private_file(&f.rotate_dir().join("ledger.json"), "{not json");
    let s = stdout(&f.ok(&["profile", "rotate", "status"]));
    assert!(s.contains("overflow: extra (blocks unknown)\n"), "{s}");
    assert!(s.contains("live: - (ledger unreadable)"), "{s}");
}

#[test]
fn add_and_remove_of_an_unchanged_mark_do_not_rewrite_the_file() {
    let f = Fixture::new();
    mark(&f, "extra");
    let before = fs::symlink_metadata(auto_switch(&f)).unwrap();
    mark(&f, "extra");
    f.ok(&["profile", "overflow", "remove", "spare"]);
    let after = fs::symlink_metadata(auto_switch(&f)).unwrap();
    use std::os::unix::fs::MetadataExt;
    assert_eq!(before.ino(), after.ino(), "idempotent calls do not write");
}

#[test]
fn a_switch_file_writable_by_others_is_refused_and_not_rewritten() {
    use std::os::unix::fs::PermissionsExt;
    let f = Fixture::new();
    let body = "enabled=on\nthreshold=90\nexclude=\noverflow=extra\n";
    private_file(&auto_switch(&f), body);
    fs::set_permissions(auto_switch(&f), fs::Permissions::from_mode(0o602)).unwrap();
    let out = f.run(&["profile", "overflow", "add", "spare"]);
    assert!(!out.status.success(), "{}", stdout(&out));
    assert_eq!(fs::read_to_string(auto_switch(&f)).unwrap(), body);
    // And the rotator treats it as no overflow profiles.
    all_plan_logins_out_unmarked(&f);
    f.ok(&["profile", "rotate"]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.live_ino),
        "fail closed on spend"
    );
}

fn all_plan_logins_out_unmarked(f: &Fixture) {
    f.usage("work", 100, 40);
    f.usage("spare", 100, 100);
    f.usage("extra", 100, 100);
}

#[test]
fn the_spend_limit_alert_carries_no_probe_text() {
    let f = Fixture::new();
    all_plan_logins_out(&f);
    f.ok(&["profile", "rotate"]);
    spend_limited(&f, "extra");
    f.ok(&["profile", "rotate"]);
    let log = f.log();
    for line in log.lines().filter(|l| l.contains("spend limit")) {
        for probe in ["You've hit", "contact your admin", "\u{b7}"] {
            assert!(!line.contains(probe), "{line}");
        }
    }
    let ledger = f.ledger().unwrap().to_string();
    assert!(!ledger.contains("contact your admin"), "{ledger}");
}
