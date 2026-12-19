//! Issue #3987: the credit fallback after a failed live read, in a real
//! cycle.
//!
//! The issue's sequence: a step records the live login's Fable limit (the
//! limit note), the live login's last reading shows the Fable week at 100%
//! (all-models week 99%), its next read answers HTTP 429, and no plan login
//! has room. On main the hook logged "the live login's room is unknown" and
//! the host stayed. The real `run_cycle` runs on the #3867 fixture (`work`
//! live, `spare` a plan login, `reserve` the credit fallback). The stand-in
//! usage source hands the test's readings to the real decision with the
//! live read labelled `HTTP 429`, as the gate labels a refused read.
//!
//! The tests assert decisions, reasons, the swap record and which login is
//! live; a line is checked only for which branch it came from.

use super::super::cycle::{Ctx, Mode, run_cycle};
use super::super::decide::target_seen::Extra;
use super::super::decide::{Decision, Probed, Reason};
use super::super::fresh::live::{Fig, Weeks};
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_with, live_name};
use super::super::step_block::note_model_limit;
use super::super::tests_issue_1804_cycle::{Fx, WORK, n};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, decided, keep, live_after, logged, private_env, reading_of, readings, room,
    spent, start, swapped_to,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::recipe::run::limit_patterns::LimitModel;
use crate::test_support::env_lock;

const DAY: i64 = 86_400;
/// The unknown-room line's reason, as main writes it.
const UNKNOWN: &str = "the live login's room is unknown";

/// The #3867 stand-in, with the live read refused (`HTTP 429`).
fn measure_429(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let others = (snap.candidates.iter())
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect();
    let extra = Extra {
        live_label: Some(ProbeLabel::Http429),
        ..Extra::default()
    };
    let m = decide_with(ctx, snap, reading_of(live.as_str()), others, now(), &extra)?;
    keep(&m);
    Ok(m)
}

/// The fixture with the fallback set and the live read refused.
fn start_429() -> (Fx, Ctx) {
    let (f, mut c) = start(Some(RESERVE));
    c.measure = Some(measure_429);
    (f, c)
}

/// The step's limit note for the live login's Fable limit, three days out.
fn fable_note(f: &Fx) {
    let t = now();
    note_model_limit(
        &f.root,
        &n(WORK),
        t - 40,
        Some(t + 3 * DAY),
        LimitModel::Fable,
    );
}

/// The live login's last good reading, 22 seconds old: session 0%,
/// all-models week 99%, the Fable week at `fable` per cent.
fn last_reading(c: &mut Ctx, fable: f64) {
    let t = now();
    let fig = |used, days| {
        Some(Fig {
            used,
            resets: Some(t + days * DAY),
        })
    };
    let weeks = Weeks {
        all: fig(99.0, 4),
        models: [fig(fable, 3), None, None],
    };
    let at = t - 22;
    assert!(
        c.live_series
            .note_weeks(&n(WORK), at, 0.0, Some(t + 3600), weeks, t)
    );
}

fn took_fallback(d: &Decision) -> bool {
    *d == Decision::Swap {
        to: n(RESERVE),
        reason: Reason::CreditFallback,
    }
}

/// (a) The issue's cycle: the note, the reading at the Fable week limit,
/// the 429 read, no plan login with room. The fallback is taken in that
/// cycle and the line gives the reason. On main: "room is unknown", stay.
#[test]
fn a_429_after_a_model_week_limit_takes_the_fallback() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_429();
    let _env = private_env(&f, &c);
    fable_note(&f);
    last_reading(&mut c, 100.0);
    readings(&[
        (WORK, Probed::failed()),
        (SPARE, spent()),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert!(took_fallback(&decision), "{decision:?} {:?}", f.logged());
    assert!(on_credit, "{line:?}");
    let l = line.as_deref().unwrap_or_default();
    assert!(!l.contains(UNKNOWN) && l.contains("read failed"), "{l}");
    assert!(logged(&f, &line), "{line:?} {:?}", f.logged());
    assert_eq!(swapped_to(&f).as_deref(), Some(RESERVE));
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}

/// (a2) After a restart: no reading in memory, the limit record alone.
#[test]
fn a_429_with_a_standing_limit_record_alone_takes_the_fallback() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_429();
    let _env = private_env(&f, &c);
    fable_note(&f);
    readings(&[
        (WORK, Probed::failed()),
        (SPARE, spent()),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert!(took_fallback(&decision), "{decision:?} {:?}", f.logged());
    let l = line.as_deref().unwrap_or_default();
    assert!(l.contains("Fable limit until"), "{l}");
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}

/// (a3) No record: the last reading's Fable week at 100% alone.
#[test]
fn a_429_after_a_full_model_week_reading_takes_the_fallback() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_429();
    let _env = private_env(&f, &c);
    last_reading(&mut c, 100.0);
    readings(&[
        (WORK, Probed::failed()),
        (SPARE, spent()),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, _) = decided();
    assert!(took_fallback(&decision), "{decision:?} {:?}", f.logged());
    let l = line.as_deref().unwrap_or_default();
    assert!(l.contains("Fable week full"), "{l}");
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}

/// (b) As (a), with a plan login with room: the fallback is not taken.
#[test]
fn a_plan_login_with_room_keeps_the_fallback_out_after_a_429() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start_429();
    let _env = private_env(&f, &c);
    fable_note(&f);
    last_reading(&mut c, 100.0);
    readings(&[
        (WORK, Probed::failed()),
        (SPARE, room(5.0, 40.0)),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, line, on_credit) = decided();
    assert!(!took_fallback(&decision), "{decision:?} {:?}", f.logged());
    assert!(!on_credit, "{line:?}");
    assert_ne!(swapped_to(&f).as_deref(), Some(RESERVE));
    assert_ne!(live_after(&f).as_deref(), Some(RESERVE));
}

/// (c) A 429 with no record and a last reading below 100%: the room stays
/// unknown and the decision and line are as on main.
#[test]
fn a_429_with_no_record_and_no_full_reading_keeps_the_unknown_line() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for with_reading in [false, true] {
        let (f, mut c) = start_429();
        let _env = private_env(&f, &c);
        if with_reading {
            last_reading(&mut c, 80.0);
        }
        readings(&[
            (WORK, Probed::failed()),
            (SPARE, spent()),
            (RESERVE, spent()),
        ]);
        run_cycle(&mut c, Mode::Watch).unwrap();
        let (decision, line, on_credit) = decided();
        assert_eq!(
            decision,
            Decision::Alert,
            "{with_reading}: {:?}",
            f.logged()
        );
        let want = format!("credit fallback {RESERVE} not taken: {UNKNOWN}");
        assert_eq!(line.as_deref(), Some(want.as_str()), "{with_reading}");
        assert!(!on_credit);
        assert_ne!(live_after(&f).as_deref(), Some(RESERVE));
    }
}
