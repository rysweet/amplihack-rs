//! Issue #3754: a step's usage-limit wait follows the rotator's swaps of the
//! shared `~/.claude` login.
//!
//! On the host of the issue a recipe step waited on login A's session limit,
//! two hours from its reset, while the rotator moved `~/.claude` from A to B
//! (which read 95%, above `--session-at`) and then to a credit-backed
//! overflow login. The wait logged nothing for 13 minutes and started no wait
//! for either login. These tests pin what a step does now:
//!
//! - a swap the rotator records with room for the login it moved in ends the
//!   wait, and the step retries: a plan login after a session or a weekly
//!   limit, and an overflow login moved onto (`overflow:"in"`) or stayed on
//!   (`overflow:"on"`, outcome `stayed`);
//! - a swap onto a login the rotator records with no room ends the wait with
//!   no retry (`end reason=login full`), and a wait for that login starts at
//!   once, naming it in the recipe log's `account=` and the limit the swap
//!   record read on it in `limit=`. A later record of room for that login
//!   ends that wait, and the step retries, as does a later swap to a
//!   different login with room (the issue's own A → B → overflow sequence);
//! - every `start` line names its limit and what may end it (`limit=`,
//!   `ends_on=`).
//!
//! The rotator is a stand-in: each stage writes the rotate ledger and the
//! swap record under the fixture's profile root, privately and by rename,
//! as the rotator does. Stages fire on the wait's own `progress` lines,
//! never on a delay. The fixture's HOME is private; nothing reads or writes
//! the real `~/.claude`, `~/.amplihack`, a real rotator or tmux. Assertions
//! read `key=value` fields, call counts and the exit status, never wording.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, WAIT_PREFIX, describe, private_file};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::{real_clock, real_now, x_is_live};
use crate::support::wait::{CEILING, wait_until};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc::{RecvTimeoutError, channel};

const RECIPE_LOG_ENV: &str = "AMPLIHACK_RECIPE_LOG";
/// A weekly limit that states no reset that parses: a capacity wait with no
/// deadline, which only an event ends.
const WEEKLY_NO_RESET: &str = "You've hit your weekly limit · resets Oct 8 (America/Los_Angeles)";
/// The marked overflow login the stand-in rotator moves in.
const CREDITS: &str = "credits";

pub(crate) type Stage = Box<dyn FnOnce() + Send>;

// --- the stand-in rotator -----------------------------------------------------

fn rotate_dir(profiles: &Path) -> PathBuf {
    profiles.join(".auto-switch.d").join("rotate")
}

/// Writes `name` in the rotate directory privately, by one rename from the
/// fixture's root, which the wait does not watch.
pub(crate) fn replace(profiles: &Path, name: &str, body: &str) {
    let dir = rotate_dir(profiles);
    for d in [profiles.join(".auto-switch.d"), dir.clone()] {
        fs::create_dir_all(&d).unwrap();
        fs::set_permissions(&d, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let tmp = profiles
        .parent()
        .expect("the profile root is inside the fixture")
        .join(format!("{name}.new"));
    private_file(&tmp, body);
    fs::rename(&tmp, dir.join(name)).unwrap();
}

/// One cycle's record: `live` live after an `outcome` cycle stamped now,
/// with the overflow tag `overflow` (`in`, `on` or none) and `room` as its
/// `live_room`.
pub(crate) fn cycle(
    profiles: &Path,
    live: &str,
    outcome: &str,
    overflow: Option<&str>,
    room: bool,
) {
    let at = real_now();
    let tag = overflow.map_or(String::new(), |t| format!(r#","overflow":"{t}""#));
    replace(
        profiles,
        "ledger.json",
        &format!(
            r#"{{"version":1,"live":"{live}","alert":null,"last_cycle":{{"at":{at},"measured_at":{at},"outcome":"{outcome}"{tag},"live_room":{room}}}}}"#
        ),
    );
}

/// The swap record of a swap from X to `live`, with its reading and, for a
/// marked overflow login, whether it met a spend limit that cycle (the
/// record's `spend_block` field).
pub(crate) fn swap_record(
    profiles: &Path,
    live: &str,
    session: u8,
    week: u8,
    spend_block: Option<bool>,
) {
    let at = real_now();
    let overflow = spend_block.map_or(String::new(), |b| {
        format!(r#","overflow":{{"tier":2,"spend_block":{b}}}"#)
    });
    replace(
        profiles,
        "swap.json",
        &format!(
            r#"{{"seq":1,"live_login":"{live}","from_login":"X","swapped_at":{at},"reading":{{"session":{session},"week":{week},"measured_at":{at}}}{overflow}}}"#
        ),
    );
}

/// A swap the rotator recorded: the swap record first, then the ledger that
/// makes `live` live, so the ledger's rename is the change the wait sees.
#[allow(clippy::too_many_arguments)]
pub(crate) fn swap(
    profiles: &Path,
    live: &str,
    outcome: &str,
    overflow: Option<&str>,
    room: bool,
    reading: (u8, u8),
    spend_block: Option<bool>,
) {
    swap_record(profiles, live, reading.0, reading.1, spend_block);
    cycle(profiles, live, outcome, overflow, room);
}

// --- the step -----------------------------------------------------------------

/// A step on `$HOME/.claude` with X live, limited once with `message`, on
/// the real clock sped up, writing its wait lines to a recipe log.
pub(crate) fn home_step(f: &Fixture, message: &str) -> (Command, PathBuf) {
    fs::create_dir_all(f.home.join(".claude")).unwrap();
    x_is_live(f);
    let log = f.root.join("recipe-logs").join("run.log");
    private_file(&log, "");
    let mut c = f.step();
    c.env_remove("CLAUDE_CONFIG_DIR")
        .env("LIMIT_MESSAGE", message)
        .env("LIMIT_CALLS", "1")
        .env(RECIPE_LOG_ENV, &log);
    real_clock(&mut c);
    c.env("AMPLIHACK_USAGE_LIMIT_WAIT_TEST_SCALE", "100");
    (c, log)
}

/// A session limit whose reset is 15 minutes away on the real clock: about
/// nine seconds of real time at this scale if nothing ends the wait first.
pub(crate) fn session_message() -> String {
    format!("Claude AI usage limit reached|{}", real_now() + 900)
}

/// The step's wait line that fires a stage.
#[derive(Clone, Copy)]
pub(crate) enum On {
    /// The `n`-th `progress` line.
    Progress(usize),
    /// The `n`-th `start` line.
    Start(usize),
}

/// Runs `c`, firing each stage in order on its line, in the second after
/// that line, so what the stage stamps is after it. A stage the run ends
/// before reaching is not fired.
pub(crate) fn run_on_lines(f: &Fixture, c: &mut Command, stages: Vec<(On, Stage)>) -> Output {
    let triggers: Vec<On> = stages.iter().map(|(on, _)| *on).collect();
    let (tx, rx) = channel::<i64>();
    let writer = std::thread::spawn(move || {
        for (k, (_, stage)) in stages.into_iter().enumerate() {
            match rx.recv_timeout(CEILING) {
                Ok(at) => {
                    wait_until("the second after the line", || real_now() > at);
                    stage();
                }
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {
                    panic!("stage {k} was never reached within {CEILING:?}")
                }
            }
        }
    });
    let progress = format!("{WAIT_PREFIX}progress ");
    let start = format!("{WAIT_PREFIX}start ");
    let (mut progresses, mut starts_seen, mut sent) = (0usize, 0usize, 0usize);
    let mut tx = Some(tx);
    let out = f.run_watching(c, |line| {
        if line.starts_with(&progress) {
            progresses += 1;
        } else if line.starts_with(&start) {
            starts_seen += 1;
        } else {
            return;
        }
        let Some(on) = triggers.get(sent) else {
            return;
        };
        let reached = match *on {
            On::Progress(n) => progresses >= n,
            On::Start(n) => starts_seen >= n,
        };
        if reached {
            if let Some(tx) = &tx {
                tx.send(real_now()).expect("the writer is waiting");
            }
            sent += 1;
            if sent == triggers.len() {
                tx = None;
            }
        }
    });
    drop(tx);
    if let Err(panic) = writer.join() {
        std::panic::resume_unwind(panic);
    }
    out
}

/// Runs `c`, firing `stages` in order, stage `k` on the `2 + 2k`-th
/// `progress` line, in the second after it, as the #2857 tests do. A stage
/// the run ends before reaching is not fired.
fn run_in_stages(f: &Fixture, c: &mut Command, stages: Vec<Stage>) -> Output {
    let stages = stages
        .into_iter()
        .enumerate()
        .map(|(k, stage)| (On::Progress(2 + 2 * k), stage))
        .collect();
    run_on_lines(f, c, stages)
}

// --- reading the lines --------------------------------------------------------

/// One wait line: its event token and its `key=value` fields. A value runs
/// to the next ` key=`, so a time or an end reason with spaces is one value.
#[derive(Debug)]
pub(crate) struct Line {
    pub(crate) event: String,
    fields: BTreeMap<String, String>,
}

impl Line {
    pub(crate) fn get(&self, key: &str) -> &str {
        self.fields.get(key).map_or("", String::as_str)
    }
}

fn parse(body: &str) -> Line {
    let mut words = body.split(' ');
    let event = words.next().unwrap_or_default().to_string();
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    let mut last: Option<String> = None;
    for w in words {
        match w.split_once('=') {
            Some((k, v))
                if !k.is_empty() && k.bytes().all(|b| b.is_ascii_lowercase() || b == b'_') =>
            {
                fields.insert(k.to_string(), v.to_string());
                last = Some(k.to_string());
            }
            _ => {
                if let Some(k) = &last {
                    let v = fields.get_mut(k).expect("the field was inserted");
                    v.push(' ');
                    v.push_str(w);
                }
            }
        }
    }
    Line { event, fields }
}

fn wait_lines(text: &str) -> Vec<Line> {
    text.lines()
        .filter_map(|l| l.strip_prefix(WAIT_PREFIX))
        .map(parse)
        .filter(|l| l.event != "progress")
        .collect()
}

/// The recipe log's wait lines: each wait's `start` and `end`.
pub(crate) fn recipe_lines(log: &Path) -> Vec<Line> {
    wait_lines(&fs::read_to_string(log).unwrap_or_default())
}

/// The step's stderr wait lines, without `progress`.
pub(crate) fn stderr_lines(out: &Output) -> Vec<Line> {
    wait_lines(&String::from_utf8_lossy(&out.stderr))
}

pub(crate) fn starts(lines: &[Line]) -> Vec<&Line> {
    lines.iter().filter(|l| l.event == "start").collect()
}

pub(crate) fn ends(lines: &[Line]) -> Vec<&str> {
    lines
        .iter()
        .filter(|l| l.event == "end")
        .map(|l| l.get("reason"))
        .collect()
}

fn resumes(lines: &[Line]) -> Vec<&str> {
    lines
        .iter()
        .filter(|l| l.event == "resume")
        .map(|l| l.get("attempt"))
        .collect()
}

/// The ends that earn a retry because something recorded room.
fn ended_on_room(reason: &str) -> bool {
    matches!(reason, "rotator capacity" | "login changed")
}

/// The step waited once on X, for `limit` with `ends_on`, the swap ended
/// that wait with a retry, and the retry succeeded.
fn assert_one_wait_then_retry(f: &Fixture, out: &Output, log: &Path, limit: &str, ends_on: &str) {
    assert!(out.status.success(), "{}", describe(out));
    assert_eq!(f.count("0"), 2, "one attempt, one retry: {}", describe(out));
    let recipe = recipe_lines(log);
    let s = starts(&recipe);
    assert_eq!(s.len(), 1, "{recipe:?}");
    assert_eq!(
        (s[0].get("account"), s[0].get("limit"), s[0].get("ends_on")),
        ("X", limit, ends_on),
        "{recipe:?}"
    );
    let e = ends(&recipe);
    assert_eq!(e.len(), 1, "{recipe:?}");
    assert!(ended_on_room(e[0]), "{recipe:?}");
    let stderr = stderr_lines(out);
    assert_eq!(resumes(&stderr), ["2"], "{}", describe(out));
    assert!(!ends(&stderr).contains(&"login full"), "{}", describe(out));
}

// --- a swap onto a login with room ends the wait --------------------------------

#[test]
fn a_session_limit_wait_ends_when_the_rotator_swaps_to_a_plan_login_with_room() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let p = f.profiles.clone();
    let stage: Stage = Box::new(move || swap(&p, "Y", "swapped", None, true, (10, 20), None));
    let out = run_in_stages(&f, &mut c, vec![stage]);
    assert_one_wait_then_retry(&f, &out, &log, "session", "reset_or_room");
}

#[test]
fn a_weekly_limit_wait_ends_when_the_rotator_swaps_to_a_plan_login_with_room() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, WEEKLY_NO_RESET);
    let p = f.profiles.clone();
    let stage: Stage = Box::new(move || swap(&p, "Y", "swapped", None, true, (10, 20), None));
    let out = run_in_stages(&f, &mut c, vec![stage]);
    assert_one_wait_then_retry(&f, &out, &log, "weekly", "room");
}

/// The second swap of the issue: onto a credit-backed overflow login, which
/// reads 100% of its plan week while in use. The rotator records its room as
/// whether it met a spend limit that cycle, and it did not.
#[test]
fn a_wait_ends_when_the_rotator_moves_onto_an_overflow_login_with_room() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let p = f.profiles.clone();
    let stage: Stage = Box::new(move || {
        swap(
            &p,
            CREDITS,
            "swapped",
            Some("in"),
            true,
            (0, 100),
            Some(false),
        );
    });
    let out = run_in_stages(&f, &mut c, vec![stage]);
    assert_one_wait_then_retry(&f, &out, &log, "session", "reset_or_room");
}

#[test]
fn a_wait_ends_on_a_cycle_that_stays_on_an_overflow_login_with_room() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, WEEKLY_NO_RESET);
    let p = f.profiles.clone();
    let stage: Stage = Box::new(move || cycle(&p, CREDITS, "stayed", Some("on"), true));
    let out = run_in_stages(&f, &mut c, vec![stage]);
    assert_one_wait_then_retry(&f, &out, &log, "weekly", "room");
}

// --- a swap onto a full login starts that login's wait ----------------------------

/// The step waited on X, the swap onto the full `login` ended that wait with
/// no retry, a wait for `login` started with `limit`, and the later record of
/// room for `login` ended it with the one retry.
fn assert_waited_on_the_full_login(
    f: &Fixture,
    out: &Output,
    log: &Path,
    login: &str,
    limit: &str,
) {
    assert!(out.status.success(), "{}", describe(out));
    assert_eq!(
        f.count("0"),
        2,
        "no retry at the swap, one when room was recorded: {}",
        describe(out)
    );
    let recipe = recipe_lines(log);
    let s = starts(&recipe);
    assert_eq!(s.len(), 2, "{recipe:?}");
    assert_eq!(s[0].get("account"), "X", "{recipe:?}");
    assert_eq!(
        (s[1].get("account"), s[1].get("limit"), s[1].get("ends_on")),
        (login, limit, "reset_or_room"),
        "{recipe:?}"
    );
    assert_eq!(
        s[1].get("until"),
        s[0].get("until"),
        "the new wait keeps the old deadline: {recipe:?}"
    );
    let e = ends(&recipe);
    assert_eq!(e.len(), 2, "{recipe:?}");
    assert_eq!(e[0], "login full", "{recipe:?}");
    assert!(ended_on_room(e[1]), "{recipe:?}");
    let events: Vec<&str> = recipe.iter().map(|l| l.event.as_str()).collect();
    assert_eq!(events, ["start", "end", "start", "end"], "{recipe:?}");
    let stderr = stderr_lines(out);
    assert_eq!(resumes(&stderr), ["2"], "one retry: {}", describe(out));
    assert_eq!(ends(&stderr), e, "both sinks agree: {}", describe(out));
}

#[test]
fn a_swap_onto_a_full_login_starts_its_own_wait_which_room_then_ends() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let (p1, p2) = (f.profiles.clone(), f.profiles.clone());
    // B read 95%, above `--session-at`: no room.
    let full: Stage = Box::new(move || swap(&p1, "Y", "swapped", None, false, (95, 40), None));
    let room: Stage = Box::new(move || cycle(&p2, "Y", "stayed", None, true));
    let out = run_in_stages(&f, &mut c, vec![full, room]);
    assert_waited_on_the_full_login(&f, &out, &log, "Y", "session");
}

#[test]
fn a_full_logins_wait_names_a_weekly_limit_the_swap_record_read() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let (p1, p2) = (f.profiles.clone(), f.profiles.clone());
    let full: Stage = Box::new(move || swap(&p1, "Y", "swapped", None, false, (30, 100), None));
    let room: Stage = Box::new(move || cycle(&p2, "Y", "stayed", None, true));
    let out = run_in_stages(&f, &mut c, vec![full, room]);
    assert_waited_on_the_full_login(&f, &out, &log, "Y", "weekly");
}

/// The issue's own sequence: X's wait, a swap onto the full Y, then a swap
/// onto a different login, a credit-backed overflow login with room. The
/// second swap is a change away from Y, the login the full-login wait is
/// anchored on, so it ends Y's wait on room and the step retries once.
#[test]
fn a_full_logins_wait_ends_when_the_rotator_swaps_to_another_login_with_room() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let (p1, p2) = (f.profiles.clone(), f.profiles.clone());
    // B read 95%, above `--session-at`: no room.
    let full: Stage = Box::new(move || swap(&p1, "Y", "swapped", None, false, (95, 40), None));
    let room: Stage = Box::new(move || {
        swap(
            &p2,
            CREDITS,
            "swapped",
            Some("in"),
            true,
            (0, 100),
            Some(false),
        );
    });
    let out = run_in_stages(&f, &mut c, vec![full, room]);
    assert_waited_on_the_full_login(&f, &out, &log, "Y", "session");
    let stderr = stderr_lines(&out);
    assert_eq!(
        ends(&stderr).iter().filter(|r| **r == "login full").count(),
        1,
        "the swap to a login with room is not a second full login: {}",
        describe(&out)
    );
}

/// An overflow login that met a spend limit is full; its wait is for spend.
#[test]
fn a_swap_onto_a_spend_limited_overflow_login_starts_a_spend_wait() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let (p1, p2) = (f.profiles.clone(), f.profiles.clone());
    let full: Stage = Box::new(move || {
        swap(
            &p1,
            CREDITS,
            "swapped",
            Some("in"),
            false,
            (0, 100),
            Some(true),
        );
    });
    let room: Stage = Box::new(move || cycle(&p2, CREDITS, "stayed", Some("on"), true));
    let out = run_in_stages(&f, &mut c, vec![full, room]);
    assert_waited_on_the_full_login(&f, &out, &log, CREDITS, "spend");
}

/// With no record of room the full login's wait runs to the deadline it
/// inherited, and only then does the step retry: a full login never
/// triggers a retry.
#[test]
fn a_full_logins_wait_with_no_room_runs_to_its_deadline() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let p = f.profiles.clone();
    let full: Stage = Box::new(move || swap(&p, "Y", "swapped", None, false, (95, 40), None));
    let out = run_in_stages(&f, &mut c, vec![full]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "{}", describe(&out));
    let recipe = recipe_lines(&log);
    assert_eq!(
        ends(&recipe),
        ["login full", "inherited deadline"],
        "{recipe:?}"
    );
    let s = starts(&recipe);
    assert_eq!(
        (s.len(), s[1].get("account"), s[1].get("limit")),
        (2, "Y", "session"),
        "{recipe:?}"
    );
}
