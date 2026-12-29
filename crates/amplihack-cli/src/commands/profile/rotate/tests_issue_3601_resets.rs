//! Passed-reset recovery with unavailable credit, using private logins,
//! stand-in readings and session observations. The cycle performs real
//! swaps and ledger writes. No host session or login is read. Issue #3997:
//! the live login's spend limit is a one-time event the cycle reads from a
//! hand-off (`Fleet::limit`).

use super::*;
use crate::commands::profile::auto_switch::kit::Liveness;
use crate::commands::profile::rotate::alert::alert_key;
use crate::commands::profile::rotate::credit_pointer::KEY_CREDIT_POINTED;
use crate::commands::profile::rotate::fresh::live::{Basis, Outlook};
use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
use std::path::Path;

fn occupied_credit(_: &Path) -> Liveness {
    Liveness::Known(["credit".to_string()].into())
}

fn exhausted_table(p6: Probed) -> Vec<(&'static str, Probed)> {
    vec![
        ("p2", still_full()),
        ("p3", still_full()),
        ("p4", still_full()),
        ("p6", p6),
        ("credit", credit()),
    ]
}

fn occupied_cycle(f: &Fleet, table: &[(&str, Probed)], fresh: Probed) -> CycleOutcome {
    occupied_cycle_on(f, table, fresh, true)
}

/// [`occupied_cycle`] on a host that can make a link (`linkable`), or on one
/// that cannot (issue #3988): only there does the session keep credit out.
fn occupied_cycle_on(
    f: &Fleet,
    table: &[(&str, Probed)],
    fresh: Probed,
    linkable: bool,
) -> CycleOutcome {
    use crate::commands::profile::auto_switch::kit::FakeExchange;
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), fresh)]);
    run_tuned(f, settings(), live(), table, &[], Mode::Watch, &|ctx| {
        ctx.scan = occupied_credit;
        ctx.reread = Some(reader);
        ctx.call_check = Some(accepted);
        if !linkable {
            ctx.exchange = FakeExchange::absent();
        }
    })
}

/// The accepted-call check a real cycle makes, answering that the call was
/// accepted (issue #3997: the pointer needs it in the cycle).
fn accepted(
    _: &crate::commands::profile::rotate::cycle::Ctx,
    _: &ProfileName,
    _: bool,
    _: std::time::Duration,
) -> crate::commands::profile::usage_cmd::CallAnswer {
    crate::commands::profile::usage_cmd::CallAnswer::Accepted
}

/// The cycle read the live login's limit event and removed its hand-off.
fn assert_event_read(f: &Fleet) {
    let left = crate::commands::profile::rotate::step_block::handoff::pending(&f.e.rs);
    assert!(left.is_empty(), "{left:?}");
}

#[test]
fn a_passed_reset_recovers_capacity_with_credit_occupied_and_live_spend_limited() {
    let f = issue_fleet(&[]);
    f.limit("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &exhausted_table(passed()), roomy());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_event_read(&f);
}

#[test]
fn occupied_credit_without_a_passed_reset_preserves_the_live_login() {
    let f = issue_fleet(&[]);
    f.limit("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle_on(&f, &exhausted_table(still_full()), roomy(), false);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert!(reads().is_empty(), "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_event_read(&f);
    // Issue #3733: the only usable credit login is held by a session, so new
    // launches use it through the default pointer once its call is accepted
    // this cycle (issue #3997); the stored alert is that kind, for the live
    // login.
    let ledger = f.e.rs.load_ledger().unwrap().unwrap();
    let key = alert_key(KEY_CREDIT_POINTED, Some(&name("work")));
    assert_eq!(ledger.alert.as_deref(), Some(key.as_str()), "{log}");
}

#[test]
fn a_failed_reread_with_occupied_credit_does_not_create_capacity() {
    let f = issue_fleet(&[]);
    f.limit("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle(&f, &exhausted_table(passed()), Probed::failed());
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_event_read(&f);
}

/// Issue #1906 changed this expectation (11 December 00:29Z case): the
/// fallback onto p2, at 97% of its session, is no longer taken off the
/// limited live login, because p2 has no session room. After the re-read of
/// p6 with the credit login occupied, the cycle stays with the ALERT.
#[test]
fn no_above_threshold_fallback_is_taken_after_rereading_with_occupied_credit() {
    let f = issue_fleet(&[]);
    f.limit("work", "spend_limit", clock() + DAY);
    let out = occupied_cycle_on(&f, &issue_table(), still_full(), false);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Alerted, "{log}");
    assert!(f.live_is("work"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    assert_event_read(&f);
}

#[test]
fn off_limited_credit_without_another_credit_a_passed_reset_recovers_plan_capacity() {
    let f = fleet(&["p2", "p3", "p4", "p6"], &[]);
    f.mark_overflow("work");
    f.limit("work", "spend_limit", clock() + DAY);
    let out = cycle(&f, &exhausted_table(passed()), &[("p6", roomy())]);
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("p6"), "{log}");
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_eq!(tag(&f).as_deref(), Some("out"), "{log}");
    assert_event_read(&f);
}

#[test]
fn a_failed_live_probe_rereads_a_passed_reset_before_alerting_without_credit() {
    for (fresh, recovered) in [
        (roomy(), true),
        (Probed::failed(), false),
        (still_full(), false),
    ] {
        let f = issue_fleet(&[]);
        READS.with(|r| r.borrow_mut().clear());
        FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), fresh)]);
        let out = run_tuned(
            &f,
            settings(),
            Probed::failed(),
            &exhausted_table(passed()),
            &[],
            Mode::Watch,
            &|ctx| {
                ctx.scan = occupied_credit;
                ctx.reread = Some(reader);
                ctx.failed_live = 2;
            },
        );
        let log = f.log();
        assert_eq!(reads(), vec!["p6".to_string()], "{log}");
        assert_eq!(
            out,
            if recovered {
                CycleOutcome::Swapped
            } else {
                CycleOutcome::Alerted
            },
            "{log}"
        );
        assert!(f.live_is(if recovered { "p6" } else { "work" }), "{log}");
        assert_ne!(tag(&f).as_deref(), Some("in"), "{log}");
    }
}

#[test]
fn recovering_a_passed_reset_does_not_bypass_failed_live_probe_damping() {
    let f = issue_fleet(&[]);
    READS.with(|r| r.borrow_mut().clear());
    FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), roomy())]);
    let out = run_tuned(
        &f,
        settings(),
        Probed::failed(),
        &exhausted_table(passed()),
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.scan = occupied_credit;
            ctx.reread = Some(reader);
        },
    );
    let log = f.log();
    assert_eq!(reads(), vec!["p6".to_string()], "{log}");
    assert_eq!(out, CycleOutcome::StayedUnread, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// Issue #1906 changed this expectation: the near plan logins have no
/// session room, so the decision is the ALERT, not the fallback onto p2. It
/// still keeps the decision's credit availability.
#[test]
fn the_alert_keeps_the_decisions_credit_availability_when_a_reset_defers_credit() {
    for limited in [false, true] {
        let f = issue_fleet(&[]);
        // This cycle's limit events, as the prelude reads them.
        let mut extra = Extra::default();
        extra.limited.insert(name("work"), SPEND_LIMIT);
        if limited {
            extra.limited.insert(name("credit"), SPEND_LIMIT);
        }
        let mut ctx = ctx_with(&f.e, stub);
        ctx.now = clock;
        ctx.settings = Settings {
            overflow_wait: 1800,
            ..settings()
        };
        let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
        let mut table = issue_table();
        table.retain(|(n, _)| *n != "p6");
        table.push((
            "p6",
            probe((100.0, clock() + 10 * MINUTE), (2.0, clock() + DAY)),
        ));
        let probes = table.into_iter().map(|(n, p)| (name(n), p)).collect();
        let m = decide_with(&ctx, &snap, live(), probes, clock(), &extra).unwrap();
        // Issue #1906: no fallback onto p2 at 97%, which has no session room.
        assert_eq!(m.decision, Decision::Alert);
        assert_eq!(m.seen.credit_available, !limited);
        assert!(m.seen.passed.is_empty());
    }
}

/// The live login reads below both thresholds, so the decision on its
/// reading is a stay; its outlook is at `--session-at`. The other plan logins
/// are full, `p6`'s stored reset has passed and a session runs on the credit
/// login. The ALERT the outlook gives waits for the re-read of `p6`, and the
/// cycle moves to `p6` only when that reading has room. An outlook that gives
/// no ALERT (issue #4043) stays, and the cycle reads `p6` all the same.
#[test]
fn an_alert_from_the_live_outlook_rereads_a_passed_reset_first() {
    let rows = [
        (roomy(), true),
        (still_full(), false),
        (Probed::failed(), false),
    ];
    let both = [false, true].map(|quiet| rows.clone().map(|(p, r)| (quiet, p, r)));
    for (quiet, fresh, recovered) in both.into_iter().flatten() {
        let no_move = if quiet {
            Decision::Stay
        } else {
            Decision::Alert
        };
        let f = issue_fleet(&[]);
        READS.with(|r| r.borrow_mut().clear());
        FRESH.with(|g| *g.borrow_mut() = vec![("p6".to_string(), fresh)]);
        let mut ctx = ctx_with(&f.e, stub);
        ctx.now = clock;
        ctx.settings = settings();
        ctx.scan = occupied_credit;
        ctx.reread = Some(reader);
        let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
        let probes: Vec<(ProfileName, Probed)> = exhausted_table(passed())
            .into_iter()
            .filter(|(n, _)| *n != "credit")
            .map(|(n, p)| (name(n), p))
            .collect();
        let below = probe((80.0, clock() + 3 * HOUR), (63.0, clock() + 3 * DAY));
        let decide = |ctx: &Ctx, live: Probed, probes, at, extra: &Extra| {
            decide_with(ctx, &snap, live, probes, at, extra)
        };
        let measured = decide(
            &ctx,
            below.clone(),
            probes.clone(),
            clock(),
            &Extra::default(),
        );
        assert_eq!(measured.unwrap().decision, Decision::Stay);
        ctx.live_outlook = Some(Outlook {
            name: name("work"),
            session: 96.0,
            week: 63.0,
            basis: Basis::Projected,
            floor: 0,
            quiet,
            evidence: None,
            held: None,
        });
        let m = decide(&ctx, below, probes, clock(), &Extra::default()).unwrap();
        assert_eq!(m.decision, no_move);
        let m = fresh::settle_timed(
            &ctx,
            &snap,
            m,
            Reread::Allowed,
            Duration::from_secs(120),
            || Duration::ZERO,
            |live, probes, extra, at| decide(&ctx, live, probes, at, extra),
        )
        .unwrap();
        assert_eq!(reads(), vec!["p6".to_string()], "quiet: {quiet}");
        if recovered {
            assert!(
                matches!(&m.decision, Decision::Swap { to, .. } if *to == name("p6")),
                "{:?}",
                m.decision
            );
        } else {
            assert_eq!(m.decision, no_move);
        }
    }
}
