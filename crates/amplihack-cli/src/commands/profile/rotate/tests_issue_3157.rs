//! Issue #3157: a shared record of each rotator's live login. Wired from
//! `prelude.rs`.
//!
//! Each test runs two rotators, A and B, each with its own temporary HOME
//! and profile root (`tests_issue_2910_fixture::fleet`: `work` live, `spare`
//! and the test's logins stored), over one temporary shared directory. A
//! cycle is the real `run_cycle` in `Mode::Watch` with the real
//! `measure_and_decide_by`, and a stand-in reader answers every read from
//! the test's table, so no login is read, no `claude` starts and no request
//! is made. The decision clock is synthetic.
//!
//! `run_cycle` sets `Ctx::watch` from its mode, and `measure_and_decide_by`
//! takes the watch walk (`walk_read.rs`) only when it is set. [`cycle`]
//! runs `Mode::OneShot`, so those tests read every login at once, as the
//! one-shot `rotate` does. [`watch_cycle`] runs `Mode::Watch`, so its tests
//! run the walk a running `profile rotate start` runs: the read order of
//! `walk_order.rs`, and a walk that stops at the first confirmed candidate
//! when the move is not due.
//!
//! The assertions are on cycle outcomes, the live login and the records in
//! the shared directory, and on log text only for the due walk's reason,
//! compared with `Won::words`, and for a record set aside, compared with
//! `shared_live::skip_line`.

use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::event_read::measure_and_decide_by;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading};
use crate::commands::profile::rotate::log::wake_msg::Won;
use crate::commands::profile::rotate::measure::{Gathered, Live, ProbeLabel};
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of};
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use super::shared_live::{self, SharedLive, Skip};
use crate::commands::profile::rotate::switch::{Switched, switch_live};
use crate::commands::profile::rotate::{TuneFlags, daemon, settings};
use crate::commands::profile::sign_in_end::Claude;

thread_local! {
    /// What each login gives when it is read.
    static TABLE: RefCell<BTreeMap<String, Probed>> = const { RefCell::new(BTreeMap::new()) };
    /// Run once, at the next read of the candidates: another rotator's
    /// cycle, which then runs inside this one's usage reads.
    static DURING_READ: RefCell<Option<Box<dyn FnOnce()>>> = const { RefCell::new(None) };
}

fn set(who: &str, p: Probed) {
    TABLE.with(|t| t.borrow_mut().insert(who.into(), p));
}

fn answer(who: &str) -> Probed {
    TABLE
        .with(|t| t.borrow().get(who).cloned())
        .unwrap_or_else(|| panic!("no reading for {who}"))
}

/// The stand-in for `measure::measure_ordered`. A candidate whose reading
/// failed answered HTTP 429.
fn read(
    _: &Ctx,
    _: &Snap,
    live: Live<'_>,
    (candidates, _): (&[ProfileName], &[ProfileName]),
    _: i64,
    _: Instant,
) -> Gathered {
    if let Some(during) = DURING_READ.with(|d| d.borrow_mut().take()) {
        during();
    }
    let live = match live {
        Live::Profile(who) => answer(who.as_str()),
        Live::Done => Probed::platform(),
        _ => panic!("the live login is a profile in these tests"),
    };
    let others: Vec<_> = candidates
        .iter()
        .map(|who| (who.clone(), answer(who.as_str())))
        .collect();
    let refused = others.iter().filter(|(_, p)| p.reading == Reading::Failed);
    let labels = refused.map(|(who, _)| (who.clone(), ProbeLabel::Http429));
    let labels = labels.collect();
    (live, None, others, labels)
}

/// The confirming read of a swap target.
fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (answer(who.as_str()), None)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, read)
}

/// One one-shot cycle of the rotator `f`, with the shared directory
/// `shared` (`None`: the setting is off), in the rotator's private
/// environment.
fn cycle(f: &Fleet, shared: Option<&Path>) -> CycleOutcome {
    cycle_in(f, shared, Mode::OneShot)
}

/// [`cycle`] as the background watch runs it: `Mode::Watch`, so the cycle
/// reads through the walk (`walk_read.rs`).
fn watch_cycle(f: &Fleet, shared: Option<&Path>) -> CycleOutcome {
    cycle_in(f, shared, Mode::Watch)
}

fn cycle_in(f: &Fleet, shared: Option<&Path>, mode: Mode) -> CycleOutcome {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    cycle_env_held(f, shared, mode)
}

/// [`cycle_in`] with the environment lock already held: for a cycle run
/// inside another rotator's reads, whose environment it restores after.
fn cycle_env_held(f: &Fleet, shared: Option<&Path>, mode: Mode) -> CycleOutcome {
    let (_env, mut c) = ctx_env(f, shared);
    set_clock(clock() + 60);
    run_cycle(&mut c, mode).expect("the cycle runs")
}

/// The context of the rotator `f` with the shared directory `shared`, and
/// the guard that keeps its private environment set while it is used. The
/// caller holds the environment lock.
fn ctx_env(f: &Fleet, shared: Option<&Path>) -> (EnvGuard, Ctx) {
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
    ]);
    for var in [
        "CLAUDE_CONFIG_DIR",
        "AMPLIHACK_HOME",
        "CODEX_HOME",
        shared_live::VAR,
    ] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    let mut c = ctx_with(&f.e, measure);
    c.settings = reporter();
    c.now = clock;
    c.reread = Some(reread);
    c.settings.shared_live = SharedLive::of(shared);
    (g, c)
}

/// The live login at its session threshold, so a swap is due.
fn at_threshold() -> Probed {
    rd(99.0, 50.0, None)
}

/// The live login with room, so no swap is due.
fn with_room() -> Probed {
    rd(10.0, 20.0, None)
}

/// Readings for one test: `aa` and `bb` equal, `spare` with less room, and
/// the live login `work` as given.
fn table(work: Probed) {
    TABLE.with(|t| t.borrow_mut().clear());
    set("work", work);
    set("aa", rd(10.0, 20.0, None));
    set("bb", rd(10.0, 20.0, None));
    set("spare", rd(60.0, 60.0, None));
}

/// Two rotators over the same logins.
fn pair() -> (Fleet, Fleet) {
    (fleet(&["aa", "bb"], &[]), fleet(&["aa", "bb"], &[]))
}

fn shared() -> tempfile::TempDir {
    tempfile::tempdir().unwrap()
}

/// The `live` of every record in `dir`, by file name.
fn records(dir: &Path) -> BTreeMap<String, serde_json::Value> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            let v = serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap();
            (p.file_name().unwrap().to_string_lossy().into_owned(), v)
        })
        .collect()
}

/// The name of the record the rotator `f` writes.
fn own(f: &Fleet) -> String {
    shared_live::own_file(f.e.store.root(), &shared_live::host_name())
}

/// B swaps onto `aa` and records it as live.
fn b_goes_live_on_aa(b: &Fleet, dir: &Path) {
    table(at_threshold());
    assert_eq!(
        cycle(b, Some(dir)),
        CycleOutcome::Swapped,
        "{}",
        log_of(&b.e)
    );
    assert!(b.live_is("aa"), "{}", log_of(&b.e));
}

// --- The record ---------------------------------------------------------------------

#[test]
fn each_rotator_records_its_live_login_in_its_own_file() {
    let (a, b) = pair();
    let dir = shared();
    table(with_room());
    assert_eq!(cycle(&a, Some(dir.path())), CycleOutcome::Stayed);
    b_goes_live_on_aa(&b, dir.path());

    let recs = records(dir.path());
    assert_eq!(recs.len(), 2, "{recs:?}");
    assert_ne!(own(&a), own(&b), "two rotators never share a file");
    let of = |f: &Fleet| recs.get(&own(f)).unwrap_or_else(|| panic!("{recs:?}"));
    for (f, live) in [(&a, "work"), (&b, "aa")] {
        let r = of(f);
        assert_eq!(r["version"], 1, "{r}");
        assert_eq!(r["live"], live, "{r}");
        assert!(r["at"].as_i64().is_some(), "{r}");
    }
    // Each rotator reads the other's login and not its own.
    let names = |own: &str| -> Vec<String> {
        shared_live::read_dir(dir.path(), own)
            .0
            .into_iter()
            .map(|n| n.as_str().to_string())
            .collect()
    };
    assert_eq!(names(&own(&a)), ["aa"]);
    assert_eq!(names(&own(&b)), ["work"]);
}

// --- The ranking --------------------------------------------------------------------

/// `aa` and `bb` are equal and `aa` comes first by name, so without the
/// record A would take `aa`. B is live on `aa`, so A takes `bb`.
#[test]
fn of_two_equal_candidates_the_one_live_elsewhere_ranks_second() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// The live login has room, so no swap is due, but `aa` and `bb` have
/// enough more for an upgrade.
fn upgradable() -> Probed {
    rd(70.0, 20.0, None)
}

/// The background watch, not due: its walk stops at the first confirmed
/// candidate, so the read order decides which of two equal logins it
/// reads. B is live on `aa`, so A's walk reads `bb` first and upgrades to
/// it.
#[test]
fn a_watch_walk_not_due_reads_the_login_live_elsewhere_after_an_equal_one() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("work", upgradable());
    assert_eq!(
        watch_cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// The same walk without the record takes `aa`, first by name, so the test
/// above turns on the record and not on the fixture.
#[test]
fn a_watch_walk_not_due_takes_the_first_by_name_without_the_record() {
    let (a, _) = pair();
    let dir = shared();
    table(upgradable());
    assert_eq!(
        watch_cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// The background watch, due: its walk reads every plan login and ranks
/// them with the record. `spare` has no room, so `aa` is the next after
/// `bb` and the record is why `bb` won.
#[test]
fn a_watch_walk_due_ranks_the_login_live_elsewhere_second() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("spare", rd(100.0, 100.0, None));
    assert_eq!(
        watch_cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    let log = log_of(&a.e);
    assert!(a.live_is("bb"), "{log}");
    // The wake line names the record, not name order, as the reason.
    assert!(log.contains(Won::NotLiveElsewhere.words()), "{log}");
    assert!(!log.contains(Won::Name.words()), "{log}");
}

#[test]
fn a_login_live_elsewhere_is_chosen_when_it_is_the_only_candidate() {
    let a = fleet(&["aa"], &[]);
    let b = fleet(&["aa"], &[]);
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    // `spare` has no room left, so `aa` is the only candidate.
    set("spare", rd(100.0, 100.0, None));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// Ruling 12: `aa` has the most room and is live in the first rotator, so
/// the second takes `bb`, which has less room but room.
#[test]
fn a_login_live_elsewhere_ranks_after_a_login_with_less_room() {
    let (a, b) = pair();
    let dir = shared();
    table(at_threshold());
    set("bb", rd(50.0, 40.0, None));
    assert_eq!(cycle(&b, Some(dir.path())), CycleOutcome::Swapped);
    assert!(b.live_is("aa"), "{}", log_of(&b.e));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// Ruling 12: when `aa`, live in the first rotator, is the only login with
/// room (`bb`'s session is past `--session-at` and `spare` is full), the
/// second rotator takes it.
#[test]
fn a_login_live_elsewhere_is_taken_when_no_other_has_room() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    set("bb", rd(90.0, 20.0, None));
    set("spare", rd(100.0, 100.0, None));
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

/// Ruling 4: a cycle held by a `profile switch` pin writes the record too,
/// naming the login the switch made live.
#[test]
fn a_held_cycle_after_a_switch_records_the_switched_login() {
    let (a, _) = pair();
    let dir = shared();
    table(with_room());
    assert_eq!(cycle(&a, Some(dir.path())), CycleOutcome::Stayed);
    assert_eq!(records(dir.path())[&own(&a)]["live"], "work");
    {
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let _g = EnvGuard::set([
            ("HOME", a.e.home.to_str().unwrap()),
            ("AMPLIHACK_CLAUDE_PROFILE_ROOT", a.e.root.to_str().unwrap()),
        ]);
        let got = switch_live(&a.e.store, &a.e.home, &name("bb"), Claude::CacheOnly);
        assert!(matches!(got, Ok(Ok(Switched::Moved { .. }))), "{got:?}");
    }
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Held,
        "{}",
        log_of(&a.e)
    );
    assert_eq!(records(dir.path())[&own(&a)]["live"], "bb");
}

#[test]
fn a_rotators_own_record_does_not_demote_its_own_choice() {
    let (a, _) = pair();
    let dir = shared();
    shared_live::write(dir.path(), &own(&a), Some("aa"), clock()).unwrap();
    table(at_threshold());
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

// --- Records that cannot be read ----------------------------------------------------

/// A runs at its threshold with `dir` as its shared directory and takes
/// `aa`, the first of two equal candidates: nothing there counts as live
/// elsewhere.
fn a_takes_aa_with(dir: &Path) {
    let (a, _) = pair();
    table(at_threshold());
    assert_eq!(
        cycle(&a, Some(dir)),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
}

#[test]
fn a_missing_shared_directory_counts_as_not_live_elsewhere() {
    let dir = shared();
    a_takes_aa_with(&dir.path().join("absent"));
    assert!(
        !dir.path().join("absent").exists(),
        "a missing directory is not made"
    );
}

#[test]
fn an_unreadable_record_counts_as_not_live_elsewhere() {
    // A record whose read fails for any user: it names `aa`, but a byte
    // that is not UTF-8 makes reading it as text fail. Were the bad byte
    // replaced rather than the read failed, `aa` would count as live
    // elsewhere and A would take `bb`.
    let dir = shared();
    let mut body = br#"{"version":1,"live":"aa","at":1,"pad":""#.to_vec();
    body.extend_from_slice(&[0xff, b'"', b'}']);
    std::fs::write(dir.path().join("other.json"), &body).unwrap();
    assert!(std::fs::read_to_string(dir.path().join("other.json")).is_err());
    a_takes_aa_with(dir.path());
}

#[test]
fn an_unreadable_shared_directory_counts_as_not_live_elsewhere() {
    // A shared location that cannot be listed for any user: it is a file.
    let dir = shared();
    let path = dir.path().join("not-a-directory");
    std::fs::write(&path, b"kept").unwrap();
    assert!(std::fs::read_dir(&path).is_err());
    a_takes_aa_with(&path);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        b"kept",
        "the file is left alone"
    );
}

/// Ruling 3: a record of another version is set aside with a `skip:` line
/// naming its file and the reason, and counts as not live elsewhere.
#[test]
fn a_record_of_another_version_is_set_aside_with_a_skip_line() {
    let dir = shared();
    let body = r#"{"version":2,"live":"aa","at":1}"#;
    std::fs::write(dir.path().join("other.json"), body).unwrap();
    let (a, _) = pair();
    table(at_threshold());
    assert_eq!(cycle(&a, Some(dir.path())), CycleOutcome::Swapped);
    let log = log_of(&a.e);
    assert!(a.live_is("aa"), "{log}");
    let line = shared_live::skip_line("other.json", &Skip::Version);
    assert_eq!(log.matches(&line).count(), 1, "{log}");
}

/// Ruling 3: each record set aside is named with its reason; a writer's
/// temporary file and a file not ending in `.json` are not records.
#[test]
fn each_record_set_aside_is_named_with_its_reason() {
    let dir = shared();
    let put = |n: &str, b: &[u8]| std::fs::write(dir.path().join(n), b).unwrap();
    put("json.json", b"{not json");
    put("version.json", br#"{"version":2,"live":"aa","at":1}"#);
    put("profile.json", br#"{"version":1,"live":"../aa","at":1}"#);
    put("long.json", "x".repeat(5000).as_bytes());
    put("utf8.json", &[b'{', 0xff, b'}']);
    put("good.json", br#"{"version":1,"live":"bb","at":1}"#);
    put(".good.json.1.tmp", b"{");
    put("notes.txt", b"{");
    let (live, mut skips) = shared_live::read_dir(dir.path(), "own.json");
    let live: Vec<&str> = live.iter().map(ProfileName::as_str).collect();
    assert_eq!(live, ["bb"]);
    skips.sort_by(|x, y| x.0.cmp(&y.0));
    let want = [
        ("json.json", Skip::NotJson),
        ("long.json", Skip::TooLong),
        ("profile.json", Skip::Profile),
        ("utf8.json", Skip::NotUtf8),
        ("version.json", Skip::Version),
    ];
    let want: Vec<(String, Skip)> = want.into_iter().map(|(n, w)| (n.into(), w)).collect();
    assert_eq!(skips, want);
    let (live, skips) = shared_live::read_dir(&dir.path().join("good.json"), "own.json");
    assert!(live.is_empty());
    assert!(
        matches!(skips.as_slice(), [(_, Skip::NotListed(_))]),
        "{skips:?}"
    );
}

#[test]
fn a_malformed_record_counts_as_not_live_elsewhere() {
    let padded = format!(
        r#"{{"version":1,"live":"aa","at":1,"pad":"{}"}}"#,
        "x".repeat(5000)
    );
    let bodies = [
        "{not json".to_string(),
        r#"{"version":2,"live":"aa","at":1}"#.to_string(),
        r#"{"live":"aa","at":1}"#.to_string(),
        r#"{"version":1,"live":7,"at":1}"#.to_string(),
        r#"{"version":1,"live":"../aa","at":1}"#.to_string(),
        padded,
    ];
    for body in bodies {
        let dir = shared();
        std::fs::write(dir.path().join("other.json"), &body).unwrap();
        a_takes_aa_with(dir.path());
    }
}

// --- The setting off ----------------------------------------------------------------

/// With the setting off a rotator neither writes nor reads the shared
/// directory: B leaves no record, and A takes `aa` though a record there
/// names it.
#[test]
fn with_the_setting_off_nothing_is_written_or_read() {
    let (a, b) = pair();
    let dir = shared();
    table(at_threshold());
    assert_eq!(cycle(&b, None), CycleOutcome::Swapped, "{}", log_of(&b.e));
    assert!(records(dir.path()).is_empty());
    shared_live::write(dir.path(), "other.json", Some("aa"), clock()).unwrap();
    assert_eq!(cycle(&a, None), CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is("aa"), "{}", log_of(&a.e));
    assert_eq!(records(dir.path()).len(), 1, "only the test's own record");
}

// --- The setting --------------------------------------------------------------------

fn env_of(v: Option<&'static str>) -> impl Fn(&str) -> Option<OsString> {
    move |k: &str| {
        (k == shared_live::VAR)
            .then_some(v)
            .flatten()
            .map(OsString::from)
    }
}

#[test]
fn the_flag_comes_before_the_variable_and_an_empty_variable_is_unset() {
    let r = |flag, var| shared_live::resolve(flag, &env_of(var));
    assert_eq!(r(None, None).unwrap(), None);
    assert_eq!(r(None, Some("")).unwrap(), None);
    assert_eq!(r(None, Some("/v")).unwrap(), Some(PathBuf::from("/v")));
    assert_eq!(
        r(Some("/f"), Some("/v")).unwrap(),
        Some(PathBuf::from("/f"))
    );
}

#[test]
fn an_empty_or_relative_setting_is_a_config_error() {
    let r = |flag, var| shared_live::resolve(flag, &env_of(var));
    for (flag, var) in [(Some(""), None), (Some("rel"), None), (None, Some("rel"))] {
        assert!(
            matches!(r(flag, var), Err(ProfileError::RotateConfig(_))),
            "{flag:?} {var:?}"
        );
    }
}

/// Ruling 1: `start` resolves the directory with the other settings and
/// passes it to the background `watch` as the flag; off, it passes none.
#[test]
fn start_passes_the_directory_to_the_background_watch_as_a_flag() {
    let tune = TuneFlags {
        shared_live_dir: Some("/s".into()),
        ..TuneFlags::default()
    };
    let s = settings::resolve(&tune, None, &env_of(None)).unwrap();
    let args = daemon::spawned_args(&s);
    let i = args.iter().position(|a| a == shared_live::FLAG);
    assert_eq!(i.map(|i| args[i + 1].as_str()), Some("/s"), "{args:?}");
    let off = settings::resolve(&TuneFlags::default(), None, &env_of(None)).unwrap();
    let args = daemon::spawned_args(&off);
    assert!(!args.iter().any(|a| a == shared_live::FLAG), "{args:?}");
}

/// Issue #4034: the credit fallback comes after every other plan login.
#[path = "tests_issue_4034.rs"]
mod credit_fallback_last;
/// The round 11 rulings on ruling 12, with this file's fixture.
#[path = "tests_issue_3157_room.rs"]
mod room;

/// Ruling B of round 11 and minors 6 and 9, with this file's fixture.
#[path = "tests_issue_3157_overlap.rs"]
mod overlap;
