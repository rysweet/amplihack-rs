//! Issue #2085 (T2): the swap record the rotator writes after a swap, read
//! by the limit-resume hook to resume a session stopped by a usage limit.
//!
//! Contract (design C2, D1, D2):
//! - `swap_record::record_swap(rs, out, from, to, reading, measured_at, t) ->
//!   Result<(), ProfileError>` writes `<rotate dir>/swap.json` through
//!   `RotateState::write` (0600, temp file then rename) for every reading
//!   (issue #3798). A finite `Reading::Measured` is written as read. Any
//!   other reading, with no probe windows, writes the reading's finite
//!   session figure and 100 for each unknown figure, never 0 (S8).
//!   Percentages are `ceil().clamp(0, 255)`. `seq` is the previous record's
//!   `seq + 1`, or 1 when there is none or it cannot be read; a previous
//!   record that exists but cannot be read or parsed is one log line
//!   (`swap record seq restarts at 1: …`) on `out`.
//! - `run_cycle` calls it only in the `Swapped` arm, after the ledger is
//!   saved and before the lock is dropped. A failure is one log line
//!   (`swap record not written: …`) and never changes the cycle outcome.
//! - No record on a stay, an ALERT, a refused swap, a failed cycle or a
//!   manual `profile switch`.
//!
//! The swap, ledger and log are the real ones under a temporary HOME and
//! profile root (`tests_swap::env()`: `work` live, `spare` stored). Probing
//! is stubbed with `Ctx::measure` calling the real decision. No test reads
//! a login, starts `claude`, uses the network or a tmux server.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::Reading;
use super::super::ledger::RotateState;
use super::super::log::Sink;
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::swap_record::record_swap;
use super::super::tests_issue_1870::{exh, rd};
use super::super::tests_revalidate_cause::{add_stored, ctx_with, log_of, probes_for, spent};
use super::super::tests_swap::{Env, env, ino_at, n};
use super::super::tests_switch::switch;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use amplihack_utils::rotator_status::swap_record::{
    Judgement, SwapRecord, judge, parse_swap, read_swap,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;

const T: i64 = 1_792_592_000;

fn swap_file(rs: &RotateState) -> std::path::PathBuf {
    rs.dir.join("swap.json")
}

fn on_disk(rs: &RotateState) -> SwapRecord {
    let raw = fs::read(swap_file(rs)).expect("a swap record");
    parse_swap(&raw, now() + 1).expect("the hook parses the swap record")
}

fn measured(session: f64, week: f64) -> Reading {
    Reading::Measured { session, week }
}

/// The rotate dir holds nothing but the files named here.
fn assert_only(rs: &RotateState, want: &[&str]) {
    let mut got: Vec<String> = fs::read_dir(&rs.dir)
        .map(|d| {
            d.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    got.sort();
    let mut want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(got, want, "no temp file is left behind");
}

/// A sink that writes nowhere, for direct `record_swap` calls.
fn quiet() -> Sink {
    Sink::new(None, false, false)
}

fn rs_in(tmp: &tempfile::TempDir) -> RotateState {
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    RotateState::new(tmp.path())
}

// ── record_swap ─────────────────────────────────────────────────────────────

#[test]
fn a_measured_reading_writes_a_private_record() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        &measured(12.2, 40.0),
        T - 30,
        T,
    )
    .unwrap();
    let meta = fs::symlink_metadata(swap_file(&rs)).unwrap();
    assert!(meta.file_type().is_file());
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let r = parse_swap(&fs::read(swap_file(&rs)).unwrap(), T).unwrap();
    assert_eq!(r.seq, 1);
    assert_eq!(r.live_login, "spare");
    assert_eq!(r.from_login, "work");
    assert_eq!(r.swapped_at, T);
    assert_eq!(r.reading.measured_at, T - 30);
    assert_eq!((r.reading.session, r.reading.week), (13, 40), "ceil");
    assert_only(&rs, &["swap.json"]);
}

#[test]
fn the_json_key_set_is_exactly_the_schema() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        &measured(1.0, 2.0),
        T - 1,
        T,
    )
    .unwrap();
    let v: serde_json::Value = serde_json::from_slice(&fs::read(swap_file(&rs)).unwrap()).unwrap();
    let mut top: Vec<_> = v.as_object().unwrap().keys().cloned().collect();
    top.sort();
    assert_eq!(
        top,
        ["from_login", "live_login", "reading", "seq", "swapped_at"]
    );
    let mut reading: Vec<_> = v["reading"].as_object().unwrap().keys().cloned().collect();
    reading.sort();
    assert_eq!(reading, ["measured_at", "session", "week"]);
}

#[test]
fn seq_counts_up_from_the_previous_record() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    for want in 1..=3 {
        record_swap(
            &rs,
            &mut quiet(),
            &n("work"),
            &n("spare"),
            &measured(1.0, 1.0),
            T - 1,
            T,
        )
        .unwrap();
        assert_eq!(on_disk(&rs).seq, want);
    }
}

#[test]
fn an_unreadable_previous_record_restarts_seq_at_one() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    rs.ensure().unwrap();
    fs::write(swap_file(&rs), b"not json").unwrap();
    fs::set_permissions(swap_file(&rs), fs::Permissions::from_mode(0o600)).unwrap();
    record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        &measured(1.0, 1.0),
        T - 1,
        T,
    )
    .unwrap();
    assert_eq!(on_disk(&rs).seq, 1);
}

#[test]
fn percentages_are_rounded_up_and_clamped() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    for ((s, w), want) in [
        ((0.0, 0.0), (0, 0)),
        ((0.1, 99.01), (1, 100)),
        ((-3.0, 300.0), (0, 255)),
        ((100.0, 255.5), (100, 255)),
    ] {
        record_swap(
            &rs,
            &mut quiet(),
            &n("work"),
            &n("spare"),
            &measured(s, w),
            T - 1,
            T,
        )
        .unwrap();
        let r = on_disk(&rs);
        assert_eq!((r.reading.session, r.reading.week), want, "{s}/{w}");
    }
}

/// The figures `record_swap` writes for `reading` in a fresh rotate dir.
fn figures_for(reading: &Reading) -> (u8, u8) {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        reading,
        T - 1,
        T,
    )
    .unwrap();
    let r = on_disk(&rs);
    (r.reading.session, r.reading.week)
}

#[test]
fn a_reading_that_is_not_measured_is_recorded_with_unknown_figures_as_100() {
    // Issue #3798: every swap is recorded. Without probe windows the week
    // is unknown, and so is the session unless the reading states it.
    for reading in [
        Reading::Failed,
        Reading::Exhausted {
            session: Some(100.0),
            week: Some(20.0),
        },
        Reading::Exhausted {
            session: None,
            week: None,
        },
    ] {
        assert_eq!(figures_for(&reading), (100, 100), "{reading:?}");
    }
    let known_session = Reading::Exhausted {
        session: Some(12.5),
        week: Some(100.0),
    };
    assert_eq!(figures_for(&known_session), (13, 100));
}

#[test]
fn a_non_finite_figure_is_recorded_as_100() {
    // S8: NaN would otherwise be written as 0% used. The finite session is
    // kept; a week is known only from the probe's all-models window.
    for ((s, w), want) in [
        ((f64::NAN, 10.0), (100, 100)),
        ((10.0, f64::NAN), (10, 100)),
        ((f64::INFINITY, 10.0), (100, 100)),
        ((10.0, f64::NEG_INFINITY), (10, 100)),
    ] {
        assert_eq!(figures_for(&measured(s, w)), want, "{s}/{w}");
    }
}

#[test]
fn a_failed_reading_after_a_full_record_writes_the_next_seq_with_100s() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        &measured(5.0, 5.0),
        T - 1,
        T,
    )
    .unwrap();
    record_swap(
        &rs,
        &mut quiet(),
        &n("spare"),
        &n("work"),
        &Reading::Failed,
        T,
        T + 1,
    )
    .unwrap();
    let r = on_disk(&rs);
    assert_eq!(r.seq, 2);
    assert_eq!(r.live_login, "work");
    assert_eq!((r.reading.session, r.reading.week), (100, 100));
    assert!(!r.has_room(), "an unknown reading is never room");
}

#[test]
fn a_symlink_in_place_of_the_record_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let rs = rs_in(&tmp);
    rs.ensure().unwrap();
    let target = tmp.path().join("elsewhere");
    fs::write(&target, b"keep").unwrap();
    std::os::unix::fs::symlink(&target, swap_file(&rs)).unwrap();
    let got = record_swap(
        &rs,
        &mut quiet(),
        &n("work"),
        &n("spare"),
        &measured(1.0, 1.0),
        T - 1,
        T,
    );
    assert!(got.is_err(), "{got:?}");
    assert_eq!(fs::read(&target).unwrap(), b"keep");
}

// ── In a real cycle ─────────────────────────────────────────────────────────

fn run(e: &Env, measure: MeasureFn) -> Result<CycleOutcome, ProfileError> {
    let mut c: Ctx = ctx_with(e, measure);
    run_cycle(&mut c, Mode::Watch)
}

/// `work` is spent and `spare` has room: a swap to `spare`.
fn measure_swap(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let at = now();
    let probes = probes_for(snap, &[("spare", rd(10.0, 20.0, None))]);
    decide_measured(ctx, snap, spent(), probes, at)
}

/// After [`measure_swap`]: `spare` is spent and `third` has room.
fn measure_swap_to_third(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let at = now();
    let probes = probes_for(
        snap,
        &[("third", rd(5.0, 7.0, None)), ("work", exh(100.0, 100.0))],
    );
    decide_measured(ctx, snap, spent(), probes, at)
}

fn measure_stay(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let at = now();
    let probes = probes_for(snap, &[("spare", rd(40.0, 30.0, None))]);
    decide_measured(ctx, snap, rd(40.0, 30.0, None), probes, at)
}

fn measure_alert(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let at = now();
    let probes = probes_for(snap, &[("spare", exh(100.0, 100.0))]);
    decide_measured(ctx, snap, exh(100.0, 100.0), probes, at)
}

fn measure_error(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    Err(ProfileError::Io(std::io::Error::other("injected")))
}

#[test]
fn a_swap_writes_a_record_the_hook_resumes_on() {
    let e = env();
    let limit_hit = now() - 1;
    let got = run(&e, measure_swap).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{}", log_of(&e));
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
    let meta = fs::symlink_metadata(swap_file(&e.rs)).unwrap();
    assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    let r = on_disk(&e.rs);
    assert_eq!(r.seq, 1);
    assert_eq!(r.live_login, "spare");
    assert_eq!(r.from_login, "work");
    assert_eq!((r.reading.session, r.reading.week), (10, 20));
    assert!(r.reading.measured_at <= r.swapped_at, "{r:?}");
    assert!(r.swapped_at <= now(), "{r:?}");
    // The hook's view: the record is newer than the stop, with room.
    let seen = read_swap(&e.root, now() + 1).expect("the hook reads it");
    assert_eq!(seen, r);
    assert_eq!(judge(None, &seen, limit_hit, None), Judgement::Resume);
}

#[test]
fn the_record_time_is_not_before_the_swap_moved_the_login() {
    // Crusty round 1 on #2141: `swapped_at` is taken when the swap has
    // finished, not at the cycle's start. Renaming the incoming login into
    // `~/.claude` sets its ctime, so the record may not be older than that.
    use std::os::unix::fs::MetadataExt;
    let e = env();
    assert_eq!(run(&e, measure_swap).unwrap(), CycleOutcome::Swapped);
    let moved_at = fs::symlink_metadata(e.live()).unwrap().ctime();
    let r = on_disk(&e.rs);
    assert!(r.swapped_at >= moved_at, "{r:?} moved_at={moved_at}");
}

#[test]
fn the_record_names_the_login_the_ledger_shows_live() {
    let e = env();
    run(&e, measure_swap).unwrap();
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        l.live.as_ref().map(|p| p.to_string()),
        Some(on_disk(&e.rs).live_login)
    );
}

#[test]
fn each_swap_writes_the_next_seq() {
    let e = env();
    add_stored(&e, "third");
    assert_eq!(run(&e, measure_swap).unwrap(), CycleOutcome::Swapped);
    let first = on_disk(&e.rs);
    assert_eq!(first.seq, 1);
    let got = run(&e, measure_swap_to_third).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{}", log_of(&e));
    let second = on_disk(&e.rs);
    assert_eq!(second.seq, 2);
    assert_eq!(second.from_login, "spare");
    assert_eq!(second.live_login, "third");
    assert_eq!((second.reading.session, second.reading.week), (5, 7));
    assert_ne!(first, second);
    assert_eq!(
        judge(Some(&first), &second, first.swapped_at - 1, None),
        Judgement::Resume
    );
    let tmp: Vec<_> = fs::read_dir(&e.rs.dir)
        .unwrap()
        .map(|d| d.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|f| f.contains("swap") && f != "swap.json")
        .collect();
    assert!(tmp.is_empty(), "no temp file is left behind: {tmp:?}");
}

#[test]
fn a_corrupt_previous_record_restarts_seq_with_one_log_line() {
    let e = env();
    e.rs.ensure().unwrap();
    e.rs.write("swap.json", b"not json").unwrap();
    assert_eq!(run(&e, measure_swap).unwrap(), CycleOutcome::Swapped);
    assert_eq!(on_disk(&e.rs).seq, 1);
    let log = log_of(&e);
    let lines: Vec<_> = log
        .lines()
        .filter(|l| l.contains("swap record seq restarts at 1: previous unparsable"))
        .collect();
    assert_eq!(lines.len(), 1, "{log}");
}

#[test]
fn a_first_record_logs_no_seq_restart() {
    let e = env();
    assert_eq!(run(&e, measure_swap).unwrap(), CycleOutcome::Swapped);
    assert_eq!(on_disk(&e.rs).seq, 1);
    assert!(!log_of(&e).contains("seq restarts"), "{}", log_of(&e));
}

#[test]
fn a_stay_writes_no_record() {
    let e = env();
    assert_eq!(run(&e, measure_stay).unwrap(), CycleOutcome::Stayed);
    assert!(!swap_file(&e.rs).exists());
}

#[test]
fn an_alert_writes_no_record() {
    let e = env();
    assert_eq!(run(&e, measure_alert).unwrap(), CycleOutcome::Alerted);
    assert!(!swap_file(&e.rs).exists());
}

#[test]
fn a_refused_swap_writes_no_record() {
    let e = env();
    // A target login others can read is refused before anything moves.
    fs::set_permissions(e.slot("spare"), fs::Permissions::from_mode(0o644)).unwrap();
    let got = run(&e, measure_swap);
    assert!(
        !matches!(got, Ok(CycleOutcome::Swapped)),
        "the swap must be refused: {got:?}\n{}",
        log_of(&e)
    );
    assert_eq!(ino_at(&e.live()), Some(e.l), "work stays live");
    assert!(!swap_file(&e.rs).exists());
}

#[test]
fn a_failed_cycle_writes_no_record() {
    let e = env();
    assert!(run(&e, measure_error).is_err());
    assert!(!swap_file(&e.rs).exists());
}

#[test]
fn a_manual_switch_that_moves_a_login_writes_a_record() {
    // #3771: waiting sessions watch only the swap record, so a hand switch
    // that moves a login writes one. Its judgement is covered in
    // tests_issue_3771_switch.rs.
    let e = env();
    switch(&e, "spare").expect("the switch succeeds");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
    assert!(swap_file(&e.rs).exists());
}

#[test]
fn non_swap_cycles_leave_an_earlier_record_unchanged() {
    let e = env();
    run(&e, measure_swap).unwrap();
    let before = fs::read(swap_file(&e.rs)).unwrap();
    // Now `spare` is live: a stay on it, then an ALERT.
    fn stay_on_spare(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
        let at = now();
        let probes = probes_for(snap, &[("work", rd(40.0, 30.0, None))]);
        decide_measured(ctx, snap, rd(40.0, 30.0, None), probes, at)
    }
    fn alert_on_spare(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
        let at = now();
        let probes = probes_for(snap, &[("work", exh(100.0, 100.0))]);
        decide_measured(ctx, snap, exh(100.0, 100.0), probes, at)
    }
    assert_eq!(run(&e, stay_on_spare).unwrap(), CycleOutcome::Stayed);
    assert_eq!(run(&e, alert_on_spare).unwrap(), CycleOutcome::Alerted);
    assert_eq!(fs::read(swap_file(&e.rs)).unwrap(), before);
}

#[test]
fn a_failed_record_write_is_logged_and_the_swap_stands() {
    let e = env();
    e.rs.ensure().unwrap();
    // A directory where the record goes: the atomic write is refused.
    fs::create_dir(swap_file(&e.rs)).unwrap();
    let got = run(&e, measure_swap).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "the outcome is unchanged");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live");
    let log = log_of(&e);
    assert_eq!(
        log.lines()
            .filter(|l| l.contains("swap record not written"))
            .count(),
        1,
        "{log}"
    );
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        l.live.as_ref().map(|p| p.to_string()).as_deref(),
        Some("spare")
    );
}
