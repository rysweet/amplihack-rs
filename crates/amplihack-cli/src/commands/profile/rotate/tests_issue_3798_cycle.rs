//! Issue #3798: every swap the rotator's cycle makes writes the swap record.
//! A swap onto a plan login that lacks room only for one model's week (a
//! Fable week at 100%) has no finite measured reading, and its record was
//! skipped, so `swap.json` kept the previous move and the limit-resume and
//! move-resume hooks never saw the new one. Now it is written with the
//! target's session and all-models week, and the model in `no_room_models`.
//!
//! The cycles are the real ones on the #3670 fixture (`work` live, `spare`,
//! `other` and `credit` stored, `credit` marked for overflow), with scripted
//! readings. The tests assert on the record's fields, never on a line's
//! wording. Wired from `observe.rs`.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::{Reading, Win, Windows};
use super::super::ledger::{RotateLedger, RotateState};
use super::super::log::Sink;
use super::super::settings::ModelSet;
use super::super::swap_record::{RotatorMove, after_swap};
use super::tests_issue_3670::{SCENARIO, cycle, exercise, reading};
use crate::commands::profile::name::ProfileName;
use amplihack_utils::rotator_status::swap_record::{
    SWAP_FILE, SwapReading, SwapRecord, parse_swap,
};
use std::fs;
use std::os::unix::fs::PermissionsExt;

/// The `seq` of the record left by an earlier move.
const PREVIOUS: u64 = 41;

fn name_fable(ctx: &mut Ctx) {
    ctx.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
}

/// Writes the record of an earlier move, `spare -> work`, with `seq`
/// [`PREVIOUS`].
fn previous_record(rs: &RotateState, at: i64) {
    rs.ensure().unwrap();
    let earlier = SwapRecord {
        seq: PREVIOUS,
        live_login: "work".into(),
        from_login: "spare".into(),
        swapped_at: at - 3_600,
        reading: SwapReading {
            session: 5,
            week: 5,
            measured_at: at - 3_630,
        },
        from_org: None,
        to_org: None,
        affinity: None,
        overflow: None,
        no_room_models: Vec::new(),
        rotator_plan_move: false,
        rotator_credit_move: false,
    };
    rs.write(SWAP_FILE, &serde_json::to_vec(&earlier).unwrap())
        .unwrap();
}

fn on_disk(rs: &RotateState, at: i64) -> SwapRecord {
    let raw = fs::read(rs.dir.join(SWAP_FILE)).expect("a swap record");
    parse_swap(&raw, at + 1).expect("the hook parses the swap record")
}

#[test]
fn a_swap_onto_a_plan_login_lacking_only_a_model_week_is_recorded() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        previous_record(&f.e.rs, start);
        let live = reading(start, 99.0, 68.0, &[]);
        let other = reading(start, 10.0, 30.0, &[(100.0, start + 120)]);
        assert!(
            matches!(other.reading, Reading::Exhausted { .. }),
            "the target has no finite measured reading"
        );
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(other.clone()));
        let table = [
            ("spare", reading(start, 45.0, 60.0, &[(100.0, start + 120)])),
            ("other", other),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("other"), "{}", f.log());
        let r = on_disk(&f.e.rs, start);
        assert_eq!(r.seq, PREVIOUS + 1, "{}", f.log());
        assert_eq!(r.live_login, "other");
        assert_eq!(r.from_login, "work");
        assert!(r.rotator_plan_move);
        assert_eq!(r.no_room_models, ["Fable"]);
        assert_eq!((r.reading.session, r.reading.week), (10, 30));
        assert!(r.overflow.is_none());
    });
}

#[test]
fn a_swap_onto_a_plan_login_with_full_figures_is_recorded_as_before() {
    exercise(&["credit", "other"], |f, ctx, start| {
        name_fable(ctx);
        f.mark_overflow("credit");
        previous_record(&f.e.rs, start);
        let other = reading(start, 10.0, 50.0, &[(40.0, start + 120)]);
        assert!(matches!(other.reading, Reading::Measured { .. }));
        SCENARIO.with(|s| s.borrow_mut().confirmation = Some(other.clone()));
        let live = reading(start, 18.0, 93.0, &[(100.0, start + 60)]);
        let table = [
            ("spare", reading(start, 0.0, 89.0, &[(100.0, start + 120)])),
            ("other", other),
            ("credit", reading(start, 0.0, 0.0, &[])),
        ];
        assert_eq!(cycle(ctx, start, live, &table), CycleOutcome::Swapped);
        assert!(f.live_is("other"), "{}", f.log());
        let r = on_disk(&f.e.rs, start);
        assert_eq!(r.seq, PREVIOUS + 1);
        assert_eq!(r.live_login, "other");
        assert!(r.rotator_plan_move);
        assert!(r.no_room_models.is_empty(), "{r:?}");
        assert_eq!((r.reading.session, r.reading.week), (10, 50));
    });
}

// ── Figures from the probe windows ──────────────────────────────────────────

const T: i64 = 1_797_000_000;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// The figures `after_swap` writes for a plan target `spare` whose reading
/// is `reading`, with probe windows `windows`.
fn figures(reading: Option<Reading>, windows: &Windows) -> (u8, u8) {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    let ledger = RotateLedger {
        live: Some("spare".into()),
        ..RotateLedger::default()
    };
    rs.save_ledger(&ledger).unwrap();
    let others: Vec<_> = reading.map(|r| (n("spare"), r)).into_iter().collect();
    let mut quiet = Sink::new(None, false, false);
    after_swap(
        &rs,
        &mut quiet,
        &n("work"),
        &n("spare"),
        &others,
        T - 30,
        T,
        (None, None),
        None,
        (Some(windows), 98),
        RotatorMove::Plan,
    );
    let r = on_disk(&rs, T);
    assert!(r.rotator_plan_move);
    (r.reading.session, r.reading.week)
}

fn win(used: f64) -> Option<Win> {
    Some(Win {
        used,
        resets_at: Some(T + 3_600),
    })
}

#[test]
fn unknown_figures_come_from_the_probe_windows_and_are_otherwise_100() {
    let both = Windows {
        session: win(12.2),
        week: win(30.0),
        ..Windows::default()
    };
    let exhausted = Reading::Exhausted {
        session: None,
        week: Some(100.0),
    };
    // The reading's session first, then the window; the week from the
    // all-models window, never the reading's deciding week.
    let session_read = Reading::Exhausted {
        session: Some(40.0),
        week: Some(100.0),
    };
    assert_eq!(figures(Some(session_read), &both), (40, 30));
    assert_eq!(figures(Some(exhausted), &both), (13, 30));
    assert_eq!(figures(Some(Reading::Failed), &both), (13, 30));
    assert_eq!(figures(None, &both), (13, 30), "a missing reading");
    // No session window: 0 only when the probe showed no session limit.
    let no_limit = Windows {
        week: win(30.0),
        no_session_limit: true,
        ..Windows::default()
    };
    assert_eq!(figures(Some(exhausted), &no_limit), (0, 30));
    assert_eq!(figures(None, &Windows::default()), (100, 100));
    let nan = Windows {
        session: win(f64::NAN),
        week: win(f64::NAN),
        ..Windows::default()
    };
    assert_eq!(figures(Some(Reading::Failed), &nan), (100, 100));
}
