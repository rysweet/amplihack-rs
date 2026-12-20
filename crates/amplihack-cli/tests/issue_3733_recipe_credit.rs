//! Issue #3733: a recipe step and the rotator's credit pointer.
//!
//! The live login is spent and the only credit login has a session running
//! from its own folder, so the rotator refuses to swap it in and instead
//! writes the default pointer naming it, recording that it wrote it in a
//! file beside the pointer (`.default.rotator`). The unit tests in `rotate/tests_issue_3733_cycle.rs`
//! drive that cycle. Here the profile root holds the state that cycle
//! leaves, and a recipe step (`AMPLIHACK_RECIPE_RUN_ID` set) is launched:
//!
//! - it runs on the credit login's folder, and no login file moves;
//! - a pointer a person set is still skipped, as #3406 wants;
//! - its usage-limit wait follows `~/.claude`, so the rotator's next move
//!   ends it and the retry runs on `~/.claude`, not on the old pointer;
//! - a session, weekly or spend limit the step meets there is handed on for the
//!   credit login, not on the spent login in `~/.claude`, so the rotator
//!   sees when the credit login stops answering;
//! - a step that inherits a `CLAUDE_CONFIG_DIR` set by hand keeps it, and so
//!   does a launch outside a recipe run;
//! - a `CLAUDE_CONFIG_DIR` naming `~/.claude` is no folder of the step's own:
//!   the step takes the pointer, and the spent login's limit is not handed on
//!   for the credit login;
//! - a check that refuses the pointer's login leaves the step to run with
//!   no profile, as it did before the pointer existed;
//! - the step's Claude is not pinned to the credit login
//!   (`AMPLIHACK_CLAUDE_PROFILE` stays unset), and a launch nested in it
//!   goes back to `~/.claude` once the rotator has cleared the pointer.
//!
//! Profile `X` is the spent live login, `Y` the credit login in use and
//! `Z` a login that later has room.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, SPEND_TEXT, WAIT_PREFIX, describe, private_file};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{real_now, write_cycle};
use crate::support::profile_default::set_default;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture() -> Fixture {
    let f = with_profiles();
    let out = f.run(&mut f.cmd(&["profile", "add", "Z"]));
    assert!(out.status.success(), "profile add Z: {}", describe(&out));
    let dir = f.profiles.join("Z");
    private_file(
        &dir.join(".credentials.json"),
        r#"{"claudeAiOauth":{"accessToken":"SENTINEL-Z"}}"#,
    );
    private_file(
        &dir.join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"z@example.invalid","accountUuid":"uuid-Z"}}"#,
    );
    copy_login_to_host(&f, "X");
    f
}

fn copy_login_to_host(f: &Fixture, profile: &str) {
    let profile = f.profiles.join(profile);
    let host_config = f.home.join(".claude");
    fs::create_dir_all(&host_config).unwrap();
    let tmp = host_config.join(".credentials.json.tmp");
    fs::copy(profile.join(".credentials.json"), &tmp).unwrap();
    fs::rename(&tmp, host_config.join(".credentials.json")).unwrap();
    fs::copy(profile.join(".claude.json"), f.home.join(".claude.json")).unwrap();
}

/// The ledger a pointing cycle leaves, cut to the fields a launch reads.
const ROTATOR_LEDGER: &str = r#"{"version":1,"live":"X","alert":null}"#;

fn rotate_dir(f: &Fixture) -> PathBuf {
    f.profiles.join(".auto-switch.d").join("rotate")
}

/// The state the cycle leaves: `X` live, the pointer naming `Y`, and the
/// record beside it that the rotator wrote it. The unit test
/// `t12_a_real_cycle_then_a_launch_runs_on_the_credit_login` runs a real
/// cycle into the same files and resolves a launch from them.
fn rotator_pointed_at_credit(f: &Fixture) {
    for dir in [f.profiles.join(".auto-switch.d"), rotate_dir(f)] {
        fs::create_dir_all(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    }
    private_file(&rotate_dir(f).join("ledger.json"), ROTATOR_LEDGER);
    private_file(&f.profiles.join(".default.rotator"), "Y\n");
    set_default(&f.profiles, "Y");
}

fn recipe_step(f: &Fixture) -> Command {
    let mut cmd = f.step();
    cmd.env_remove("CLAUDE_CONFIG_DIR")
        .env_remove("AMPLIHACK_CLAUDE_PROFILE")
        .env("AMPLIHACK_RECIPE_RUN_ID", "test-3733")
        .env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "0");
    cmd
}

/// A login file's inode and bytes.
fn login_file(dir: &Path) -> (u64, Vec<u8>) {
    let path = dir.join(".credentials.json");
    (fs::metadata(&path).unwrap().ino(), fs::read(&path).unwrap())
}

fn config_dir_of(f: &Fixture, attempt: u32) -> String {
    f.call("0", attempt)["CLAUDE_CONFIG_DIR"].clone()
}

/// The logins the limit hand-offs waiting for the rotator name (issue
/// #3997), sorted.
fn handed_on_logins(f: &Fixture) -> Vec<String> {
    let Ok(entries) = fs::read_dir(rotate_dir(f).join("handoff")) else {
        return Vec::new();
    };
    let mut logins: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| {
            let v: serde_json::Value =
                serde_json::from_slice(&fs::read(e.path()).unwrap()).unwrap();
            v["login"].as_str().unwrap().to_string()
        })
        .collect();
    logins.sort();
    logins
}

/// What the step left before the rotator's next move: the attempts made,
/// and the logins it handed a limit on for.
#[derive(Debug, Default, PartialEq)]
struct BeforeMove {
    attempts: Vec<u32>,
    limited: Vec<String>,
}

/// Runs the step until its first wait, then makes the rotator's next move:
/// a swap onto `Z`, a login with room, which clears its pointer and its
/// record and rewrites the ledger. The hand-offs are read just before that.
fn run_until_the_rotators_next_move(
    f: &Fixture,
    cmd: &mut Command,
) -> (std::process::Output, BeforeMove) {
    let progress = format!("{WAIT_PREFIX}progress ");
    let mut before = BeforeMove::default();
    let out = f.run_watching(cmd, |line| {
        if line.starts_with(&progress) && before.attempts.is_empty() {
            before.attempts.push(f.count("0"));
            before.limited = handed_on_logins(f);
            copy_login_to_host(f, "Z");
            fs::remove_file(f.profiles.join(".default")).unwrap();
            fs::remove_file(f.profiles.join(".default.rotator")).unwrap();
            write_cycle(&f.profiles, "Z", real_now());
        }
    });
    (out, before)
}

#[test]
fn recipe_step_runs_on_the_rotators_credit_pointer_and_moves_no_login_file() {
    let f = fixture();
    rotator_pointed_at_credit(&f);
    let credit = login_file(&f.profiles.join("Y"));
    let host = login_file(&f.home.join(".claude"));

    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_CALLS", "0");
    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 1);
    assert_eq!(
        config_dir_of(&f, 1),
        f.profiles.join("Y").display().to_string(),
        "{}",
        describe(&out)
    );
    assert_eq!(login_file(&f.profiles.join("Y")), credit);
    assert_eq!(login_file(&f.home.join(".claude")), host);
    // The temporary pointer is not passed on to the step's descendants.
    assert_eq!(f.call("0", 1)["PROFILE"], "<unset>", "{}", describe(&out));
}

/// A launch inside the step's Claude: it inherits that Claude's
/// `CLAUDE_CONFIG_DIR` and the mark that the folder came from the
/// rotator's credit pointer.
fn nested_in_credit_step(f: &Fixture) -> Command {
    let credit_dir = f.profiles.join("Y");
    let mut cmd = recipe_step(f);
    cmd.env("LIMIT_CALLS", "0")
        .env("CLAUDE_CONFIG_DIR", &credit_dir)
        .env("AMPLIHACK_CREDIT_POINTER_DIR", &credit_dir);
    cmd
}

#[test]
fn a_nested_launch_stays_on_the_credit_pointer_while_the_rotator_keeps_it() {
    let f = fixture();
    rotator_pointed_at_credit(&f);

    let out = f.run(&mut nested_in_credit_step(&f));

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        f.profiles.join("Y").display().to_string(),
        "{}",
        describe(&out)
    );
    assert_eq!(f.call("0", 1)["PROFILE"], "<unset>");
}

#[test]
fn a_nested_launch_returns_to_the_host_login_once_the_rotator_cleared_the_pointer() {
    let f = fixture();
    let credit = login_file(&f.profiles.join("Y"));

    let out = f.run(&mut nested_in_credit_step(&f));

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(config_dir_of(&f, 1), "<unset>", "{}", describe(&out));
    assert_eq!(f.call("0", 1)["PROFILE"], "<unset>");
    assert_eq!(login_file(&f.profiles.join("Y")), credit);
}

#[test]
fn a_config_dir_a_person_set_is_kept_when_no_profile_resolves() {
    let f = fixture();
    let credit_dir = f.profiles.join("Y");
    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_CALLS", "0")
        .env("CLAUDE_CONFIG_DIR", &credit_dir);

    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        credit_dir.display().to_string(),
        "{}",
        describe(&out)
    );
}

/// Finding 3 of the review at 559dcf1e: with the rotator's pointer in
/// place, a step that inherits a `CLAUDE_CONFIG_DIR` naming another
/// profile's folder, set by hand, runs on that folder, as its wait watches.
#[test]
fn a_config_dir_a_person_set_is_kept_over_the_rotators_pointer() {
    let f = fixture();
    rotator_pointed_at_credit(&f);
    let own = f.profiles.join("Z");
    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_CALLS", "0").env("CLAUDE_CONFIG_DIR", &own);

    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        own.display().to_string(),
        "{}",
        describe(&out)
    );
}

#[test]
fn recipe_step_still_skips_a_pointer_a_person_set() {
    let f = fixture();
    set_default(&f.profiles, "Y");

    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_CALLS", "0");
    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(config_dir_of(&f, 1), "<unset>");
}

/// The credit login is marked as overflow, as every login the rotator
/// points at is. A session limit met there is handed on for that login,
/// which ends the pointer at the rotator's next alerting cycle.
#[test]
fn recipe_step_wait_on_the_credit_pointer_ends_at_the_rotators_next_move() {
    let f = fixture();
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "Y"]));
    assert!(out.status.success(), "overflow add Y: {}", describe(&out));
    rotator_pointed_at_credit(&f);
    let credit = login_file(&f.profiles.join("Y"));
    let mut cmd = recipe_step(&f);
    // Hours on the fixture's virtual clock before the stated reset.
    cmd.env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_SCALE", "20").env(
        "LIMIT_MESSAGE",
        "You've hit your session limit · resets 11am (America/Los_Angeles)",
    );

    let (out, before) = run_until_the_rotators_next_move(&f, &mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(before.attempts, [1], "{}", describe(&out));
    // Attempt 1 ran on Y, so its limit is Y's, not the spent X's.
    assert_eq!(before.limited, ["Y"], "{}", describe(&out));
    assert_eq!(f.count("0"), 2);
    assert_eq!(
        config_dir_of(&f, 1),
        f.profiles.join("Y").display().to_string()
    );
    assert_eq!(config_dir_of(&f, 2), "<unset>");
    assert_eq!(login_file(&f.profiles.join("Y")), credit);
}

/// The case the rotator's arrangement must see end: the credit login meets
/// its spend limit. The step hands the limit on for that login, where the
/// rotator reads it (`credit_pointer::pointable`), not on the spent plan
/// login in `~/.claude`.
#[test]
fn a_spend_limit_on_the_credit_pointer_is_handed_on_for_the_credit_login() {
    let f = fixture();
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "Y"]));
    assert!(out.status.success(), "overflow add Y: {}", describe(&out));
    rotator_pointed_at_credit(&f);
    let credit = login_file(&f.profiles.join("Y"));
    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_MESSAGE", SPEND_TEXT);

    let (out, before) = run_until_the_rotators_next_move(&f, &mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(before.attempts, [1], "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        f.profiles.join("Y").display().to_string()
    );
    assert_eq!(before.limited, ["Y"], "{}", describe(&out));
    assert_eq!(login_file(&f.profiles.join("Y")), credit);
}

/// Ruling 1 on review round 2: outside a recipe run, a launch that inherits
/// a `CLAUDE_CONFIG_DIR` set by hand keeps it, and is not pinned to the
/// credit login, while the rotator's pointer is in place.
#[test]
fn a_launch_outside_a_recipe_run_keeps_a_config_dir_a_person_set() {
    let f = fixture();
    rotator_pointed_at_credit(&f);
    let own = f.profiles.join("Z");
    let mut cmd = f.step();
    cmd.env_remove("AMPLIHACK_CLAUDE_PROFILE")
        .env_remove("AMPLIHACK_RECIPE_RUN_ID")
        .env("AMPLIHACK_CLAUDE_AUTO_SWITCH", "0")
        .env("LIMIT_CALLS", "0")
        .env("CLAUDE_CONFIG_DIR", &own);

    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        own.display().to_string(),
        "{}",
        describe(&out)
    );
    assert_eq!(f.call("0", 1)["PROFILE"], "<unset>", "{}", describe(&out));
}

/// Ruling 2 on review round 2: a step whose `CLAUDE_CONFIG_DIR` names
/// `~/.claude` takes the pointer, as its wait expects. The stand-in meets
/// a session limit only in `~/.claude`, where the spent login is; the step
/// runs on the credit login instead and nothing is handed on for it.
#[test]
fn a_config_dir_naming_the_home_folder_takes_the_pointer_and_books_nothing_on_the_credit_login() {
    let f = fixture();
    let out = f.run(&mut f.cmd(&["profile", "overflow", "add", "Y"]));
    assert!(out.status.success(), "overflow add Y: {}", describe(&out));
    rotator_pointed_at_credit(&f);
    let home_config = f.home.join(".claude");
    let mut cmd = recipe_step(&f);
    cmd.env("CLAUDE_CONFIG_DIR", &home_config)
        .env("LIMIT_CONFIG_DIR", &home_config)
        .env("LIMIT_CALLS", "1")
        .env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_SCALE", "20")
        .env(
            "LIMIT_MESSAGE",
            "You've hit your session limit · resets 11am (America/Los_Angeles)",
        );

    let (out, before) = run_until_the_rotators_next_move(&f, &mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        config_dir_of(&f, 1),
        f.profiles.join("Y").display().to_string(),
        "{}",
        describe(&out)
    );
    assert!(
        !before.limited.contains(&"Y".to_string()),
        "{}",
        describe(&out)
    );
    assert!(
        !handed_on_logins(&f).contains(&"Y".to_string()),
        "{}",
        describe(&out)
    );
}

/// Ruling 3 on review round 2: the pointer's login fails the profile-kind
/// check (its login file is gone). The step runs with no profile, as on
/// main, instead of failing to start.
#[test]
fn a_check_that_refuses_the_pointers_login_leaves_the_step_to_run_without_a_profile() {
    let f = fixture();
    rotator_pointed_at_credit(&f);
    fs::remove_file(f.profiles.join("Y").join(".credentials.json")).unwrap();
    let host = login_file(&f.home.join(".claude"));
    let mut cmd = recipe_step(&f);
    cmd.env("LIMIT_CALLS", "0");

    let out = f.run(&mut cmd);

    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 1, "{}", describe(&out));
    assert_eq!(config_dir_of(&f, 1), "<unset>", "{}", describe(&out));
    assert_eq!(f.call("0", 1)["PROFILE"], "<unset>");
    assert_eq!(login_file(&f.home.join(".claude")), host);
}
