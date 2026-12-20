//! Issue #3724: a live login with a spend limit event moves while every usage reading
//! of the cycle answers HTTP 429, onto a candidate whose recent reading
//! showed room and no per-model week. Wired from `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real cycle, swap, ledger
//! and log under a temporary HOME and profile root, a stubbed probe and a
//! synthetic decision clock. The logins are invented. In every case the
//! candidate `aa` has no stored per-model week, its probe and every re-read
//! answer 429, and the watch keeps the reading its own probe took of `aa`
//! at the time of `aa`'s usage-history point, as a watch does when it reads
//! a login.

use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::last_good::LAST_GOOD_MAX_AGE_SECS;
use crate::commands::profile::rotate::decide::target_confirm::Unconfirmed;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_tuned, stub, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Probed};
use crate::commands::profile::rotate::fresh::{self, Reread};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::observe::{Measurement, decide_with, snapshot};
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::ctx_with;
use std::time::Duration;

/// Two minutes: the age of the candidate's last good reading in the case.
const RECENT: i64 = 120;

/// Every re-read of the cycle answers 429.
fn reread_429(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (unread(), Some(ProbeLabel::Http429))
}

/// A step met a spend limit on the live login `work`, stating a reset four
/// hours away, and handed it to the next cycle (issue #3997).
fn limit_live(f: &Fleet) {
    f.limit("work", SPEND_LIMIT, clock() + 4 * 3600);
}

/// `aa` was read `age` seconds ago at session 0% and week 0%, with no
/// per-model week: its usage-history point.
fn last_good(f: &Fleet, age: i64) {
    f.history("aa", age, 0, 0);
}

/// The watch keeps the reading its own probe took of `aa` in the cycle
/// `age` seconds ago, as a watch cycle keeps it (`Stored::keep_cycle`):
/// session 0% and week 0%, with no per-model week.
fn keep_aa(ctx: &mut Ctx, age: i64) {
    keep_aa_as(ctx, age, rd(0.0, 0.0, None));
}

/// The watch keeps `kept` as its reading of `aa`, taken `age` seconds ago.
fn keep_aa_as(ctx: &mut Ctx, age: i64, kept: Probed) {
    let snap = snapshot(ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let probes = (unread(), vec![(name("aa"), kept)]);
    ctx.stored.keep_cycle(&snap, Some(&probes), clock() - age);
}

/// One watch cycle with `live` as the live probe, `aa`'s probe and every
/// re-read answering 429, and the watch's kept reading of `aa` `age`
/// seconds old.
fn cycle(f: &Fleet, s: Settings, live: Probed, age: i64) -> CycleOutcome {
    run_tuned(
        f,
        s,
        live,
        &[("aa", unread())],
        &[("aa", ProbeLabel::Http429)],
        Mode::Watch,
        &|ctx| {
            ctx.reread = Some(reread_429);
            keep_aa(ctx, age);
        },
    )
}

/// One watch cycle like [`cycle`], with `kept` as the watch's kept reading
/// of `aa`, `kept_age` seconds old.
fn cycle_kept(f: &Fleet, s: Settings, kept: Probed, kept_age: i64) -> CycleOutcome {
    run_tuned(
        f,
        s,
        rd(94.0, 75.0, None),
        &[("aa", unread())],
        &[("aa", ProbeLabel::Http429)],
        Mode::Watch,
        &|ctx| {
            ctx.reread = Some(reread_429);
            keep_aa_as(ctx, kept_age, kept.clone());
        },
    )
}

/// The ages of the candidate's last good reading in the cycles of the case
/// that stayed, then two minutes.
const CASE_AGES: [i64; 4] = [33, 86, 165, RECENT];

/// T1: a spend limit event names the live login, every reading answers 429,
/// and the candidate's last good reading has room and is as old as in each
/// cycle of the case. The cycle that reads the event swaps to the candidate.
#[test]
fn a_spend_limited_live_login_swaps_on_a_recent_reading_when_every_reading_answers_429() {
    for (label, s) in BOTH {
        for age in CASE_AGES {
            let f = fleet(&["aa"], &[]);
            limit_live(&f);
            last_good(&f, age);
            let out = cycle(&f, s(), rd(94.0, 75.0, None), age);
            let log = f.log();
            assert_eq!(out, CycleOutcome::Swapped, "{label} {age}s: {log}");
            assert!(f.live_is("aa"), "{label} {age}s: {log}");
        }
    }
}

/// T2: the same, with the candidate's last good reading older than
/// `LAST_GOOD_MAX_AGE_SECS`. The cycle stays on the live login.
#[test]
fn a_spend_limited_live_login_stays_when_the_candidates_reading_is_too_old() {
    let old = LAST_GOOD_MAX_AGE_SECS + 60;
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        limit_live(&f);
        last_good(&f, old);
        let out = cycle(&f, s(), rd(94.0, 75.0, None), old);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// T3: the live login has room and no limit event, and every reading answers
/// 429. A move would be an upgrade, which is not due, so it still needs a
/// fresh reading: the cycle stays on the live login.
#[test]
fn a_live_login_with_room_stays_when_every_reading_answers_429() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        last_good(&f, RECENT);
        let out = cycle(&f, s(), rd(60.0, 40.0, None), RECENT);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// The gate of T1's cycle, settled directly: the swap is accepted without a
/// fresh reading, on the 429 label, with the reading's age of 120 seconds.
#[test]
fn the_accepted_swap_is_unconfirmed_on_the_429_with_the_readings_age() {
    let f = fleet(&["aa"], &[]);
    last_good(&f, RECENT);
    let m = gate(&f, RECENT);
    assert!(
        matches!(&m.decision, Decision::Swap { to, .. } if to == &name("aa")),
        "{:?}",
        m.decision
    );
    assert_eq!(
        m.seen.unconfirmed,
        Some((
            name("aa"),
            Unconfirmed::Unknown {
                label: ProbeLabel::Http429,
                age: RECENT as u64,
            }
        ))
    );
}

/// The decision and the freshness gate of one cycle, with `aa`'s probe and
/// re-read answering 429 and the watch's kept reading of `aa` `age` seconds
/// old.
fn gate(f: &Fleet, age: i64) -> Measurement {
    let mut ctx = ctx_with(&f.e, stub);
    ctx.now = clock;
    ctx.reread = Some(reread_429);
    keep_aa(&mut ctx, age);
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let at = clock();
    let mut extra = Extra::for_cycle(
        ctx.store.root(),
        [(name("aa"), ProbeLabel::Http429)].into_iter().collect(),
        ctx.stored.times(at),
        &snap.decision_overflow(),
        snap.measured_live(),
        at,
    );
    // The spend limit event on the live login that T1's prelude reads.
    extra.limited.insert(name("work"), SPEND_LIMIT);
    let probes = vec![(name("aa"), unread())];
    let m = decide_with(&ctx, &snap, rd(94.0, 75.0, None), probes, at, &extra).unwrap();
    fresh::settle_timed(
        &ctx,
        &snap,
        m,
        Reread::Allowed,
        Duration::from_secs(60),
        || Duration::ZERO,
        |live, probes, extra, at| decide_with(&ctx, &snap, live, probes, at, extra),
    )
    .unwrap()
}

/// A kept reading from the status line, not one the rotator made, shows
/// nothing about per-model weeks: the live login with the event stays.
#[test]
fn a_passive_kept_reading_does_not_stand_for_the_candidate() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        limit_live(&f);
        last_good(&f, RECENT);
        let kept = rd(0.0, 0.0, Some(clock() - RECENT));
        let out = cycle_kept(&f, s(), kept, RECENT);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// A kept reading older than the reading the decision used does not stand
/// for the candidate: the live login with the event stays.
#[test]
fn a_kept_reading_older_than_the_used_one_does_not_stand_for_the_candidate() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        limit_live(&f);
        last_good(&f, RECENT);
        let out = cycle_kept(&f, s(), rd(0.0, 0.0, None), RECENT + 180);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// One watch cycle with `live` as the live probe, no event on it, and the
/// candidate `aa` last read `age` seconds ago at session `s`% and week `w`%
/// (its history point and the watch's kept reading), with every reading and
/// re-read answering 429.
fn cycle_no_event(
    f: &Fleet,
    settings: Settings,
    live: Probed,
    age: i64,
    s: u8,
    w: u8,
) -> CycleOutcome {
    f.history("aa", age, s, w);
    run_tuned(
        f,
        settings,
        live,
        &[("aa", unread())],
        &[("aa", ProbeLabel::Http429)],
        Mode::Watch,
        &|ctx| {
            ctx.reread = Some(reread_429);
            keep_aa_as(ctx, age, rd(f64::from(s), f64::from(w), None));
        },
    )
}

/// The live login is at its session threshold with week 3% and no event.
/// The only candidate last showed session 73% and week 8%, 32 seconds ago,
/// and every reading answers 429. Its week use is above the live login's,
/// so the swap cannot go ahead unconfirmed: the cycle stays.
#[test]
fn an_unconfirmed_swap_does_not_take_a_candidate_with_more_use_than_the_live_login() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let out = cycle_no_event(&f, s(), rd(96.0, 3.0, None), 32, 73, 8);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// The same, with the live login's week at 10%: the candidate shows less
/// use on both windows. Issue #3848: with no read of it in the cycle, the
/// cycle still stays.
#[test]
fn a_swap_with_no_read_of_a_candidate_with_less_use_than_the_live_login_stays() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let out = cycle_no_event(&f, s(), rd(96.0, 10.0, None), 32, 73, 8);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// How long before the cycle the live login `work` was last read.
const LIVE_AGE: i64 = 40;

/// One watch cycle with no event on the live login and every reading and
/// re-read answering 429, the live login's included, as in the 16:36Z case.
/// The live login was last read `LIVE_AGE` seconds ago, one point below
/// `--session-at` and at week `lw`%: the reading the watch keeps of it and
/// its usage-history point. That near-threshold figure stands in for the
/// failed live reading (a substituted outlook), so the decision is a due
/// `projected` swap. The only candidate `aa` was last read 32 seconds ago
/// at session 73% and week `w`%.
fn cycle_all_429(f: &Fleet, settings: Settings, lw: u8, w: u8) -> CycleOutcome {
    let ls = settings.session_at - 1;
    f.history("work", LIVE_AGE, ls, lw);
    f.history("aa", 32, 73, w);
    run_tuned(
        f,
        settings,
        unread(),
        &[("aa", unread())],
        &[("aa", ProbeLabel::Http429)],
        Mode::Watch,
        &|ctx| {
            ctx.reread = Some(reread_429);
            ctx.reread_live = Some(reread_429);
            let at = clock() - LIVE_AGE;
            let (live_s, live_w) = (f64::from(ls), f64::from(lw));
            ctx.live_series
                .seed_direct(&name("work"), at, live_s, live_w, at);
            keep_aa_as(ctx, 32, rd(73.0, f64::from(w), None));
        },
    )
}

/// Every reading answers 429, the live login's included. The live login's
/// last good reading shows week 3%; the only candidate's shows week 8%.
/// An unconfirmed swap may not take a candidate with more use than the
/// live login's last good reading: the cycle stays.
#[test]
fn every_read_429_does_not_take_a_candidate_with_more_use_than_the_live_logins_last_reading() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let out = cycle_all_429(&f, s(), 3, 8);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}

/// The same, with the live login's last good reading at week 10%: the
/// candidate shows less use on both windows. Issue #3848: with every read
/// at 429 the cycle still stays.
#[test]
fn every_read_429_stays_even_for_a_candidate_with_less_use_than_the_live_logins_last_reading() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let out = cycle_all_429(&f, s(), 10, 8);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("work"), "{label}: {log}");
    }
}
