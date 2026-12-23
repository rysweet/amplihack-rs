//! Issue #3431: a `/usage` text answer older than the live login's last
//! reading never makes a busy login look less used.
//!
//! The logins are invented. The live readings and the live re-read are built
//! by the production mapping of a `claude` fallback answer; the real cycle
//! runs on the #2910 fixture.

use super::super::cycle::event_read::measure_and_decide_by;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::Probed;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter_deployed, set_clock,
};
use super::super::measure::{self, Gathered, Live, ProbeLabel};
use super::super::observe::{Measurement, Snap};
use super::super::settings::Settings;
use super::super::tests_issue_1870::rd;
use super::super::tests_revalidate_cause::ctx_with;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::Probe;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_source::Source;
use std::cell::Cell;
use std::time::{Duration, Instant};

const HOUR: i64 = 3600;

/// The live login's session and all-models week, when the session resets, and
/// what answered.
type Shown = (f64, f64, i64, Source);

thread_local! {
    static LIVE: Cell<Shown> = const { Cell::new((0.0, 0.0, 0, Source::Direct)) };
    /// When the live login's week resets, whatever its session does.
    static WEEK_ENDS: Cell<i64> = const { Cell::new(0) };
}

/// The live login's reading, as the production mapping gives it.
fn live() -> Probed {
    let (session, week, resets, source) = LIVE.with(Cell::get);
    let window = |label: &str, used, resets| UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_at: Some(resets),
        resets_text: None,
        observed_at: None,
    };
    let report = UsageReport {
        session: Some(window("session", session, resets)),
        week_all: Some(window("week", week, WEEK_ENDS.get())),
        ..UsageReport::empty(UsageState::Ok)
    };
    measure::reading("work", &Probe::read(report, source))
}

fn read(
    _: &Ctx,
    _: &Snap,
    _: Live<'_>,
    (candidates, _): (&[ProfileName], &[ProfileName]),
    _: i64,
    _: Instant,
) -> Gathered {
    let others = candidates
        .iter()
        .map(|c| (c.clone(), rd(10.0, 10.0, None)))
        .collect();
    (live(), None, others, Vec::new())
}

fn measured(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, read)
}

fn reread_live(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (live(), None)
}

/// Runs a watch cycle for each of `shown`, at its seconds after the first and
/// with its session reset given in seconds after the first one's, until the
/// rotator moves. `stayed` gets each cycle that does not move. Returns when
/// the move was.
fn watch(
    shown: impl IntoIterator<Item = (i64, Shown)>,
    mut stayed: impl FnMut(&Ctx, &Fleet),
) -> (Option<i64>, Fleet) {
    let f = fleet(&[], &[]);
    let (t0, resets) = (clock(), clock() + 3 * HOUR);
    WEEK_ENDS.set(resets + 3 * 86_400);
    let mut ctx = ctx_with(&f.e, measured);
    ctx.settings = Settings {
        upgrade_margin: 99,
        ..reporter_deployed()
    };
    ctx.now = clock;
    ctx.reread = Some(|_, _, _| (rd(10.0, 10.0, None), None));
    ctx.reread_live = Some(reread_live);
    for (at, (session, week, later, source)) in shown {
        set_clock(t0 + at);
        LIVE.with(|l| l.set((session, week, resets + later, source)));
        if run_cycle(&mut ctx, Mode::Watch).unwrap() == CycleOutcome::Swapped {
            return (Some(at), f);
        }
        stayed(&ctx, &f);
    }
    (None, f)
}

/// The live login reads 40, then 46 a minute later, and its use goes on at
/// that rate. From then on each read is the text form and shows 34, with the
/// session reset moved by `later`. Returns the seconds after the first
/// reading at which the rotator moved, by 100% of the session.
fn moved_at(later: i64) -> (Option<i64>, Fleet) {
    let direct = [(0, 40.0), (60, 46.0)].map(|(at, s)| (at, (s, 20.0, 0, Source::Direct)));
    // At six points a minute the session is at 96% after 560 seconds.
    let texts = (1..=10).map(|i| (60 + 50 * i, (34.0, 20.0, later, Source::Fallback)));
    watch(direct.into_iter().chain(texts), |_, _| {})
}

#[test]
fn text_answers_below_the_last_reading_do_not_hide_a_session_near_its_limit() {
    let (at, f) = moved_at(0);
    let at = at.unwrap_or_else(|| panic!("no move before the limit: {}", f.log()));
    let used = 40.0 + 0.1 * at as f64;
    assert!((90.0..100.0).contains(&used), "{used}: {}", f.log());
    assert!(f.live_is("spare"), "{}", f.log());
}

#[test]
fn a_lower_text_answer_with_a_later_reset_is_a_new_window() {
    let (at, f) = moved_at(5 * HOUR);
    assert_eq!(at, None, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}

// --- Issue #4031, point 6: a reset seen by the text alone -------------------------

/// A text answer a minute, each a session and an all-models week. The windows
/// keep their ends.
fn texts(shown: &[(f64, f64)]) -> impl Iterator<Item = (i64, Shown)> {
    let one = |(i, &(session, week)): (usize, &(f64, f64))| {
        (60 * i as i64, (session, week, 0, Source::Fallback))
    };
    shown
        .iter()
        .enumerate()
        .map(one)
        .collect::<Vec<_>>()
        .into_iter()
}

/// The last accepted reading of the live login, after each cycle.
fn accepted(shown: &[(f64, f64)]) -> (Vec<(f64, f64)>, Fleet) {
    let mut taken = Vec::new();
    let (moved, f) = watch(texts(shown), |ctx, f| {
        let held = ctx.live_series.accepted(&name("work"));
        let held = held.unwrap_or_else(|| panic!("no reading: {}", f.log()));
        taken.push((held.session, held.week));
    });
    assert_eq!(moved, None, "{}", f.log());
    (taken, f)
}

/// The peak of `work`'s all-models week in the ledger.
fn week_peak(f: &Fleet) -> f64 {
    let ledger = f.e.rs.load_ledger().unwrap().expect("a ledger");
    let peaks = ledger.high_water.applicable("work", None, None, clock());
    peaks.week.expect("a week peak").used
}

/// An old answer cannot show a higher session than the last reading of the
/// same window, so a rising session is followed whatever the week shows.
#[test]
fn a_rising_session_is_followed_after_the_week_was_reset() {
    let rising = (5..=10).map(|i| (f64::from(i) * 10.0, 1.0));
    let shown: Vec<_> = [(40.0, 80.0)].into_iter().chain(rising).collect();
    let (at, f) = watch(texts(&shown), |_, _| {});
    let at = at.unwrap_or_else(|| panic!("no move before the limit: {}", f.log()));
    assert!(shown[at as usize / 60].0 < 100.0, "{at}: {}", f.log());
    assert!(f.live_is("spare"), "{}", f.log());
}

/// Nor can it come from a session window that ends later. The last reading's
/// window ends and a new one starts, or the reset itself starts a new one.
#[test]
fn a_later_session_window_is_followed_after_the_week_was_reset() {
    for (last, later) in [(3 * HOUR - 60, 5 * HOUR), (0, 2 * HOUR)] {
        let session = |i: i64| i as f64 * 10.0;
        let text = |i| {
            (
                last + 60 * (i + 1),
                (session(i), 1.0, later, Source::Fallback),
            )
        };
        let first = (last, (40.0, 80.0, 0, Source::Fallback));
        let mut peaks = Vec::new();
        let (at, f) = watch([first].into_iter().chain((1..=10).map(text)), |_, f| {
            peaks.push((week_peak(f), f.log().matches(" reset: work ").count()))
        });
        // The first answer that is followed ends the week's peak too.
        assert_eq!(peaks[..2], [(80.0, 0), (1.0, 1)], "{later}: {}", f.log());
        let at = at.unwrap_or_else(|| panic!("{later}: no move: {}", f.log()));
        let used = session((at - last) / 60 - 1);
        assert!(
            (90.0..100.0).contains(&used),
            "{later}: {used}: {}",
            f.log()
        );
        assert!(f.live_is("spare"), "{later}: {}", f.log());
    }
}

/// Issue #3431: an old answer can be renewed in part, so one with a higher
/// session than the answer before it is still old below the last reading.
#[test]
fn a_text_answer_that_rises_below_the_last_reading_is_set_aside() {
    let (taken, f) = accepted(&[(60.0, 80.0), (34.0, 78.0), (40.0, 79.0)]);
    assert_eq!(taken, [(60.0, 80.0); 3], "{}", f.log());
    assert_eq!(week_peak(&f), 80.0, "{}", f.log());
}

#[test]
fn text_answers_are_taken_once_the_session_passes_the_last_reading() {
    let (first, reset) = ((40.0, 80.0), [(0.0, 0.0), (20.0, 0.0), (40.0, 0.0)]);
    let after = [(41.0, 0.0), (50.0, 0.0)];
    let shown = [&[first], &reset[..], &after].concat();
    let (taken, f) = accepted(&shown);
    assert_eq!(taken[..4], [first; 4], "{}", f.log());
    assert_eq!(taken[4..], after, "{}", f.log());
    assert_eq!(f.log().matches(" reset: work ").count(), 1, "{}", f.log());
    assert_eq!(week_peak(&f), 0.0, "{}", f.log());
}
