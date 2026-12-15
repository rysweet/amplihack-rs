//! Issue #3157: ruling B of round 11 (the record written as soon as the
//! rotate lock is released and when the watch starts, and the folder read
//! again before the confirming read), and minor finding 9 (`skip:` lines
//! once per change, in `--dry-run` too). With the fixture of
//! `tests_issue_3157.rs`, from which this file is wired. No timer is used:
//! an overlap of two cycles is made by running the second rotator's cycle
//! inside the first one's stand-in reader.

use super::*;
use std::rc::Rc;

/// Ruling B: the second rotator's cycle runs inside the first one's usage
/// reads. It takes `aa`, first by name, and records it once its lock is
/// released. The first read the folder before that record existed, so it
/// first decides on `aa` too; it reads the folder again before its
/// confirming read, decides again, and takes `bb`.
#[test]
fn a_login_another_rotator_took_during_the_reads_is_seen_before_the_swap() {
    let (a, b) = pair();
    let dir = shared();
    table(at_threshold());
    let b = Rc::new(b);
    let (inner, path) = (Rc::clone(&b), dir.path().to_path_buf());
    DURING_READ.with(|d| {
        *d.borrow_mut() = Some(Box::new(move || {
            let out = cycle_env_held(&inner, Some(&path), Mode::OneShot);
            assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&inner.e));
        }));
    });
    assert_eq!(
        cycle(&a, Some(dir.path())),
        CycleOutcome::Swapped,
        "{}",
        log_of(&a.e)
    );
    assert!(
        DURING_READ.with(|d| d.borrow().is_none()),
        "the second cycle ran inside the first one's reads"
    );
    assert!(b.live_is("aa"), "{}", log_of(&b.e));
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
}

/// Ruling B: when the watch starts, it writes the record of the live login
/// its ledger last noted, before its first cycle; with the setting off it
/// writes none.
#[test]
fn the_watch_records_its_live_login_when_it_starts() {
    let (_, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    std::fs::remove_file(dir.path().join(own(&b))).unwrap();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_off_env, off) = ctx_env(&b, None);
    shared_live::start(&off);
    assert!(records(dir.path()).is_empty());
    let (_env, on) = ctx_env(&b, Some(dir.path()));
    shared_live::start(&on);
    let recs = records(dir.path());
    assert_eq!(recs.get(&own(&b)).map(|r| &r["live"]), Some(&"aa".into()));
}

/// Minor 9: a record set aside is named once, not once a read: a watch
/// reads the folder twice a cycle, and two cycles name it once. Its line
/// is written again when the reason changes.
#[test]
fn a_record_set_aside_is_named_once_until_it_changes() {
    let (a, _) = pair();
    let dir = shared();
    table(with_room());
    let file = dir.path().join("zz.json");
    std::fs::write(&file, "not json").unwrap();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(&a, Some(dir.path()));
    let mut run = || {
        set_clock(clock() + 60);
        run_cycle(&mut c, Mode::Watch).expect("the cycle runs")
    };
    let named = |why: &Skip| {
        let line = shared_live::skip_line("zz.json", why);
        log_of(&a.e).matches(&line).count()
    };
    run();
    run();
    assert_eq!(named(&Skip::NotJson), 1, "{}", log_of(&a.e));
    std::fs::write(&file, r#"{"version":2,"live":"aa","at":0}"#).unwrap();
    run();
    assert_eq!(named(&Skip::Version), 1, "{}", log_of(&a.e));
    assert_eq!(named(&Skip::NotJson), 1, "{}", log_of(&a.e));
}

/// Every file in `dir` with its bytes.
fn contents(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| {
            let name = p.file_name().unwrap().to_string_lossy().into_owned();
            (name, std::fs::read(&p).unwrap())
        })
        .collect()
}

/// Minor 9: `--dry-run` reads the folder as a cycle does, prints the
/// `skip:` line of a record set aside, and writes nothing to the folder.
#[test]
fn a_dry_run_names_a_record_set_aside_and_writes_nothing() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    std::fs::write(dir.path().join("zz.json"), "not json").unwrap();
    let before = contents(dir.path());
    shared_live::PRINTED.with(|p| p.borrow_mut().clear());
    assert_eq!(
        cycle_in(&a, Some(dir.path()), Mode::DryRun),
        CycleOutcome::Swapped
    );
    let line = shared_live::skip_line("zz.json", &Skip::NotJson);
    let printed = shared_live::PRINTED.with(|p| p.borrow().clone());
    assert_eq!(
        printed.iter().filter(|l| **l == line).count(),
        1,
        "{printed:?}"
    );
    assert_eq!(contents(dir.path()), before, "a dry run writes no record");
    assert!(a.live_is("work"));
}

/// The live login's reading is an hour old, its re-read fails and nothing
/// shows high use, so the live step keeps it for the cycle (#3458). The
/// second rotator's record of `aa` appears during the first one's reads, so
/// the first decides again on the new set. That happens before the live
/// step, so the step's stay stands and the first rotator stays on `work`.
/// Decided again after the step, the stale reading would bring back a swap.
#[test]
fn a_live_login_kept_after_a_failed_live_read_stays_when_the_set_changes() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    let rec = dir.path().join(own(&b));
    let body = std::fs::read(&rec).unwrap();
    std::fs::remove_file(&rec).unwrap();
    let mut old = at_threshold();
    old.observed_at = Some(clock() - 3_600);
    set("work", old);
    DURING_READ.with(|d| {
        *d.borrow_mut() = Some(Box::new(move || std::fs::write(&rec, &body).unwrap()));
    });
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(&a, Some(dir.path()));
    c.reread_live = Some(|_, _, _| (Probed::failed(), None));
    set_clock(clock() + 60);
    let out = run_cycle(&mut c, Mode::OneShot).expect("the cycle runs");
    assert!(
        DURING_READ.with(|d| d.borrow().is_none()),
        "the record appeared during the first rotator's reads"
    );
    assert_eq!(out, CycleOutcome::Stayed, "{}", log_of(&a.e));
    assert!(a.live_is("work"), "{}", log_of(&a.e));
}

/// An unreadable ledger when the watch starts names no login, so the
/// rotator's record is left as it is, not removed.
#[test]
fn an_unreadable_ledger_at_watch_start_leaves_the_record() {
    let (_, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    let ledger = b.e.store.root().join(".auto-switch.d/rotate/ledger.json");
    assert!(ledger.is_file(), "{}", ledger.display());
    std::fs::write(&ledger, b"{").unwrap();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, on) = ctx_env(&b, Some(dir.path()));
    shared_live::start(&on);
    let recs = records(dir.path());
    assert_eq!(recs.get(&own(&b)).map(|r| &r["live"]), Some(&"aa".into()));
}
