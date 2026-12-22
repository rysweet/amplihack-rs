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
    Fleet, clock, fleet, reporter_deployed, set_clock,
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

thread_local! {
    /// The live login's session, when it resets, and what answered.
    static LIVE: Cell<(f64, i64, Source)> = const { Cell::new((0.0, 0, Source::Direct)) };
}

/// The live login's reading, as the production mapping gives it.
fn live() -> Probed {
    let (session, resets, source) = LIVE.with(Cell::get);
    let window = |label: &str, used, resets| UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_at: Some(resets),
        resets_text: None,
        observed_at: None,
    };
    let report = UsageReport {
        session: Some(window("session", session, resets)),
        week_all: Some(window("week", 20.0, resets + 3 * 86_400)),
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

/// The live login reads 40, then 46 a minute later, and its use goes on at
/// that rate. From then on each read is the text form and shows 34, with the
/// session reset moved by `later`. Returns the seconds after the first
/// reading at which the rotator moved, by 100% of the session.
fn moved_at(later: i64) -> (Option<i64>, Fleet) {
    let f = fleet(&[], &[]);
    let (t0, resets) = (clock(), clock() + 3 * 3600);
    let mut ctx = ctx_with(&f.e, measured);
    ctx.settings = Settings {
        upgrade_margin: 99,
        ..reporter_deployed()
    };
    ctx.now = clock;
    ctx.reread = Some(|_, _, _| (rd(10.0, 10.0, None), None));
    ctx.reread_live = Some(reread_live);
    let direct = [(0, 40.0), (60, 46.0)].map(|(at, s)| (at, (s, resets, Source::Direct)));
    // At six points a minute the session is at 96% after 560 seconds.
    let texts = (1..=10).map(|i| (60 + 50 * i, (34.0, resets + later, Source::Fallback)));
    for (at, reading) in direct.into_iter().chain(texts) {
        set_clock(t0 + at);
        LIVE.with(|l| l.set(reading));
        if run_cycle(&mut ctx, Mode::Watch).unwrap() == CycleOutcome::Swapped {
            return (Some(at), f);
        }
    }
    (None, f)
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
    let (at, f) = moved_at(5 * 3600);
    assert_eq!(at, None, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}
