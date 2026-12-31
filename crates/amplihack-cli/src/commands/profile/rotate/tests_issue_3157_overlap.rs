//! Issue #3157: ruling B of round 11 (the record written as soon as the
//! rotate lock is released and when the watch starts, and the folder read
//! again before the confirming read), and minor finding 9 (`skip:` lines
//! once per change, in `--dry-run` too). With the fixture of
//! `tests_issue_3157.rs`, from which this file is wired. No timer is used:
//! an overlap of two cycles is made by running the second rotator's cycle
//! inside the first one's stand-in reader.

use super::*;
use crate::commands::profile::rotate::decide::{Reading, Win, Windows};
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

/// Ruling B, through the watch's start path (minor 6 of round 12): the
/// context the watch makes when it starts (`daemon::start::ctx`) writes the
/// record of the live login its ledger last noted, before its first cycle;
/// with the setting off it writes none.
#[test]
fn the_watch_records_its_live_login_when_it_starts() {
    let (_, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    std::fs::remove_file(dir.path().join(own(&b))).unwrap();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let start = |c: &Ctx| daemon::start::ctx(&c.store, b.e.home.clone(), c.settings, &stop);
    let (_off_env, off) = ctx_env(&b, None);
    start(&off);
    assert!(records(dir.path()).is_empty());
    let (_env, on) = ctx_env(&b, Some(dir.path()));
    start(&on);
    let recs = records(dir.path());
    assert_eq!(recs.get(&own(&b)).map(|r| &r["live"]), Some(&"aa".into()));
}

/// A stand-in for the rotate lock: when it is released, the folder holds
/// no record yet.
struct Lock<'a>(&'a Path, &'a std::cell::Cell<bool>);

impl Drop for Lock<'_> {
    fn drop(&mut self) {
        assert!(records(self.0).is_empty(), "written under the lock");
        self.1.set(true);
    }
}

/// Ruling B and ruling 5 of round 10 (minor 6 of round 12): a cycle's
/// record is written as soon as the rotate lock is released, by `release`
/// itself, before the rest of the cycle runs; never while the lock is held.
#[test]
fn the_record_is_written_when_the_lock_is_released() {
    let (a, _) = pair();
    let dir = shared();
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, c) = ctx_env(&a, Some(dir.path()));
    shared_live::stage(&c, Some("aa"), clock());
    assert!(records(dir.path()).is_empty(), "staged, not written");
    let released = std::cell::Cell::new(false);
    shared_live::release(&c, Lock(dir.path(), &released));
    assert!(released.get());
    let recs = records(dir.path());
    assert_eq!(recs.get(&own(&a)).map(|r| &r["live"]), Some(&"aa".into()));
}

/// Minor 9: a record set aside is named once, not once a read: a watch
/// may read the folder several times, but even across cycles the line
/// appears again only when the reason changes.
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

/// The live session full in a window whose reset passed a minute before
/// `t`, read from the cache three minutes before that (#3774).
fn full_before_reset(t: i64) -> Probed {
    let win = |used, resets_at| Some(Win { used, resets_at });
    Probed {
        reading: Reading::Exhausted {
            session: Some(100.0),
            week: Some(24.0),
        },
        windows: Windows {
            session: win(100.0, Some(t - 60)),
            week: win(24.0, Some(t + 3 * 86_400)),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        passive: true,
        text: false,
        observed_at: Some(t - 240),
        ..Probed::platform()
    }
}

/// Ruling 2 of round 12. The live login's reading is one the live step
/// does not judge on: its reset has passed (#3774), or it is an hour old.
/// Its re-read fails and nothing shows high use, so the live step keeps it
/// for the cycle (#3458, #3489). The second rotator's record of `aa`
/// appears during the first one's reads, so the set of logins live
/// elsewhere changes. The folder is read again only for a swap, so the
/// step's stay stands and the first rotator stays on `work`. Decided again
/// on the readings it has, the refused figures would bring back a swap.
#[test]
fn a_live_login_kept_after_a_failed_live_read_stays_when_the_set_changes() {
    for passed in [true, false] {
        let (a, b) = pair();
        let dir = shared();
        b_goes_live_on_aa(&b, dir.path());
        let rec = dir.path().join(own(&b));
        let body = std::fs::read(&rec).unwrap();
        std::fs::remove_file(&rec).unwrap();
        let t = clock() + 60;
        let live = if passed {
            full_before_reset(t)
        } else {
            Probed {
                observed_at: Some(t - 3_660),
                ..at_threshold()
            }
        };
        set("work", live);
        DURING_READ.with(|d| {
            *d.borrow_mut() = Some(Box::new(move || std::fs::write(&rec, &body).unwrap()));
        });
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let (_env, mut c) = ctx_env(&a, Some(dir.path()));
        c.reread_live = Some(|_, _, _| (Probed::failed(), None));
        set_clock(t);
        let out = run_cycle(&mut c, Mode::OneShot).expect("the cycle runs");
        assert!(
            DURING_READ.with(|d| d.borrow().is_none()),
            "passed={passed}: the record appeared during the first rotator's reads"
        );
        assert!(
            matches!(out, CycleOutcome::Stayed | CycleOutcome::StayedUnread),
            "passed={passed}: {out:?}: {}",
            log_of(&a.e)
        );
        assert!(a.live_is("work"), "passed={passed}: {}", log_of(&a.e));
    }
}

/// The folder is read again after the live step. The live login's cached
/// reading is an hour old and shows room, so the measurement stays; its
/// fresh re-read shows it at its threshold, so the live step swaps, onto
/// `aa`, first by name. The second rotator's record of `aa` appears during
/// the first one's reads, so the second read of the folder, made for that
/// swap, sees it and the first rotator takes `bb`. Read before the live
/// step, when the decision was still a stay, the folder would not have
/// been read again and the step would take `aa`.
#[test]
fn a_swap_the_live_step_makes_is_decided_on_the_second_read_of_the_folder() {
    let (a, b) = pair();
    let dir = shared();
    b_goes_live_on_aa(&b, dir.path());
    let rec = dir.path().join(own(&b));
    let body = std::fs::read(&rec).unwrap();
    std::fs::remove_file(&rec).unwrap();
    let t = clock() + 60;
    set("work", rd(10.0, 20.0, Some(t - 3_660)));
    DURING_READ.with(|d| {
        *d.borrow_mut() = Some(Box::new(move || std::fs::write(&rec, &body).unwrap()));
    });
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(&a, Some(dir.path()));
    c.reread_live = Some(|_, _, _| (at_threshold(), None));
    set_clock(t);
    let out = run_cycle(&mut c, Mode::OneShot).expect("the cycle runs");
    assert!(DURING_READ.with(|d| d.borrow().is_none()));
    assert_eq!(out, CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is("bb"), "{}", log_of(&a.e));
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

/// Publish the competing record in the locked snapshot, after the gate
/// confirms the cached favourite. The next best reading is also cached,
/// so only the walk's direct read of the spare can offer another target.
fn late_record_cycle(
    mode: Mode,
    work: Probed,
    sharing: bool,
    spare: impl FnOnce() -> Probed,
) -> (CycleOutcome, Fleet) {
    use crate::commands::profile::auto_switch::kit::Liveness;

    thread_local! {
        static PUBLISH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    let a = fleet(&["aa", "bb"], &[]);
    let dir = a.e.home.join("shared");
    std::fs::create_dir(&dir).unwrap();
    table(work);
    set("aa", rd(10.0, 20.0, Some(clock())));
    set("bb", rd(20.0, 30.0, Some(clock())));
    set("spare", spare());
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (_env, mut c) = ctx_env(&a, sharing.then_some(&dir));
    c.reread = Some(|ctx, who, _| {
        assert_eq!(who.as_str(), "aa", "only the original target needs a read");
        PUBLISH.set(Some(ctx.home.join("shared")));
        (with_room(), None)
    });
    c.scan = |_| {
        if let Some(dir) = PUBLISH.take() {
            shared_live::write(&dir, "other.json", Some("aa"), clock()).unwrap();
            shared_live::LISTED.set(false);
        }
        Liveness::Known(Default::default())
    };
    set_clock(clock() + 60);
    let outcome = run_cycle(&mut c, mode).unwrap();
    assert!(
        dir.join("other.json").is_file(),
        "record appeared after confirmation"
    );
    assert_eq!(shared_live::LISTED.get(), sharing);
    (outcome, a)
}

fn swap_after_confirmation(sharing: bool, confirmed_spare: bool, expected: &str) {
    let spare = || rd(40.0, 50.0, (!confirmed_spare).then(clock));
    let (outcome, a) = late_record_cycle(Mode::Watch, at_threshold(), sharing, spare);
    assert_eq!(outcome, CycleOutcome::Swapped, "{}", log_of(&a.e));
    assert!(a.live_is(expected), "expected {expected}, {}", log_of(&a.e));
}

#[test]
fn late_record_prefers_another_confirmed_login_with_room() {
    swap_after_confirmation(true, true, "spare");
}

#[test]
fn late_record_keeps_the_target_without_another_confirmed_login() {
    swap_after_confirmation(true, false, "aa");
}

#[test]
fn late_record_is_not_listed_when_sharing_is_off() {
    swap_after_confirmation(false, true, "aa");
}

/// Only the target qualifies for an upgrade. The one-shot cycle confirms
/// it alone. The watch also confirms a spare with too little improvement.
#[test]
fn late_record_keeps_the_live_login_when_no_other_upgrade_qualifies() {
    for mode in [Mode::OneShot, Mode::Watch] {
        let spare = || rd(60.0, 60.0, None);
        let (outcome, a) = late_record_cycle(mode, upgradable(), true, spare);
        assert_eq!(outcome, CycleOutcome::Stayed, "{mode:?}: {}", log_of(&a.e));
        assert!(a.live_is("work"), "{mode:?}: {}", log_of(&a.e));
    }
}
