//! Identity allowance contracts with synthetic logins, readers and elapsed time.
use super::{Budget, Reader};
use crate::commands::profile::rotate::cred_identity::{identity_budget, identity_read_timeout};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_swap::env;
use crate::commands::profile::usage_direct::reason;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

thread_local! {
    static ORIGIN: Instant = Instant::now();
    static ELAPSED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

fn now() -> Instant {
    ORIGIN.with(|origin| *origin + ELAPSED.with(Cell::get))
}

fn advance(duration: Duration) {
    ELAPSED.with(|elapsed| elapsed.set(elapsed.get() + duration));
}

fn budget() -> Budget {
    let budget = Budget {
        now,
        ..Budget::new()
    };
    budget.reset();
    budget
}

fn charged(budget: &Budget) -> Duration {
    now().saturating_duration_since(budget.started.get())
}

#[test]
fn a_slow_transport_failure_leaves_allowance_for_the_next_login() {
    let e = env();
    let budget = budget();
    let calls = RefCell::new(Vec::new());
    let read = |dir: &std::path::Path| {
        calls.borrow_mut().push(dir.to_path_buf());
        if dir == e.root.join("spare") {
            advance(identity_budget() * 2);
            Err(reason::TRANSPORT)
        } else {
            advance(Duration::from_secs(1));
            tests_fixture_identity::read(dir)
        }
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    advance(Duration::from_secs(2));
    assert_eq!(
        reader.oauth(&e.root.join("spare")).err(),
        Some(reason::TRANSPORT)
    );
    assert_eq!(
        charged(&budget),
        Duration::from_secs(2) + identity_read_timeout()
    );
    assert!(reader.oauth(&e.home.join(".claude")).is_ok());
    assert_eq!(
        *calls.borrow(),
        [e.root.join("spare"), e.home.join(".claude")]
    );
    assert_eq!(
        charged(&budget),
        Duration::from_secs(3) + identity_read_timeout()
    );
    e.assert_unchanged();
}

#[test]
fn hand_change_assessment_reads_later_profiles_after_a_slow_transport_failure() {
    use crate::commands::profile::rotate::cred_identity::{Finding, assess_with_budget};
    use crate::commands::profile::rotate::tests_revalidate_cause::add_stored;
    use crate::commands::profile::rotate::tests_swap::n;

    let e = env();
    add_stored(&e, "alpha");
    let shared = budget();
    advance(Duration::from_secs(2));
    let allowance = budget();
    let calls = RefCell::new(Vec::new());
    let read = |dir: &std::path::Path| {
        calls.borrow_mut().push(dir.to_path_buf());
        if dir == e.root.join("alpha") {
            advance(identity_budget() * 2);
            Err(reason::TRANSPORT)
        } else {
            advance(Duration::from_secs(1));
            // Simulate a hand change: home now holds spare's account.
            tests_fixture_identity::read(&e.root.join("spare"))
        }
    };
    let reader = Reader {
        read: &read,
        budget: &shared,
    };
    assert_eq!(
        assess_with_budget(
            &e.store,
            &e.home,
            &n("work"),
            &|dir| reader.oauth(dir),
            identity_budget(),
            &allowance,
        ),
        Finding::Suspect(n("spare"))
    );
    assert_eq!(
        *calls.borrow(),
        [
            e.home.join(".claude"),
            e.root.join("alpha"),
            e.root.join("spare")
        ]
    );
    assert_eq!(
        charged(&allowance),
        Duration::from_secs(2) + identity_read_timeout()
    );
    assert_eq!(
        charged(&shared),
        Duration::from_secs(4) + identity_read_timeout()
    );
    assert!(shared.available());
    e.assert_unchanged();
}

#[test]
fn hand_change_assessment_still_stops_after_its_charged_allowance() {
    use crate::commands::profile::rotate::cred_identity::{Finding, Why, assess_with_budget};
    use crate::commands::profile::rotate::tests_revalidate_cause::add_stored;
    use crate::commands::profile::rotate::tests_swap::n;

    for cause in [reason::TRANSPORT, reason::TIMEOUT, reason::UNPARSEABLE] {
        let e = env();
        add_stored(&e, "alpha");
        let shared = budget();
        let allowance = budget();
        let calls = RefCell::new(Vec::new());
        let read = |dir: &std::path::Path| {
            calls.borrow_mut().push(dir.to_path_buf());
            if dir == e.root.join("alpha") {
                advance(identity_budget() * 2);
                Err(cause)
            } else {
                advance(identity_budget() - identity_read_timeout());
                tests_fixture_identity::read(dir)
            }
        };
        let reader = Reader {
            read: &read,
            budget: &shared,
        };
        assert_eq!(
            assess_with_budget(
                &e.store,
                &e.home,
                &n("work"),
                &|dir| reader.oauth(dir),
                identity_budget(),
                &allowance,
            ),
            Finding::Unsure(Why::OutOfTime),
            "{cause}"
        );
        assert_eq!(
            *calls.borrow(),
            [e.home.join(".claude"), e.root.join("alpha")]
        );
        assert!(!shared.available());
        e.assert_unchanged();
    }
}

#[test]
fn a_fast_transport_failure_costs_only_its_measured_time() {
    let e = env();
    let budget = budget();
    let elapsed = identity_read_timeout() / 2;
    let read = |_: &std::path::Path| {
        advance(elapsed);
        Err(reason::TRANSPORT)
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    assert_eq!(
        reader.oauth(&e.root.join("spare")).err(),
        Some(reason::TRANSPORT)
    );
    assert_eq!(charged(&budget), elapsed);
    e.assert_unchanged();
}

#[test]
fn successful_reads_and_other_failures_keep_their_full_charge() {
    let e = env();
    for cause in [None, Some(reason::UNPARSEABLE), Some(reason::TIMEOUT)] {
        let budget = budget();
        let elapsed = identity_budget() * 2;
        let read = |dir: &std::path::Path| {
            advance(elapsed);
            match cause {
                Some(cause) => Err(cause),
                None => tests_fixture_identity::read(dir),
            }
        };
        let reader = Reader {
            read: &read,
            budget: &budget,
        };
        assert_eq!(reader.oauth(&e.root.join("spare")).err(), cause);
        assert_eq!(charged(&budget), elapsed);
        assert!(!budget.available());
    }
    e.assert_unchanged();
}

#[test]
fn transport_accounting_preserves_prior_work_measurement_and_the_waiver() {
    let e = env();
    let budget = budget();
    advance(identity_budget() - identity_read_timeout());
    advance(Duration::from_secs(100));
    budget.exclude_measurement(Duration::from_secs(100));
    let calls = Cell::new(0);
    let read = |_: &std::path::Path| {
        calls.set(calls.get() + 1);
        advance(identity_budget() * 2);
        Err(reason::TRANSPORT)
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let dir = e.root.join("spare");
    assert_eq!(reader.oauth(&dir).err(), Some(reason::TRANSPORT));
    assert_eq!(charged(&budget), identity_budget());
    assert_eq!(reader.oauth(&dir).err(), Some(super::BUDGET_SPENT));
    assert_eq!(calls.get(), 1);
    budget.waive();
    assert_eq!(reader.oauth(&dir).err(), Some(reason::TRANSPORT));
    assert_eq!(calls.get(), 2);
    assert!(budget.available());
    budget.reset();
    advance(identity_budget());
    assert!(!budget.available());
    e.assert_unchanged();
}

#[test]
fn missing_tokens_need_no_allowance_or_identity_reader() {
    use crate::commands::profile::rotate::tests_swap::{CREDS, private};
    let e = env();
    let budget = budget();
    let read = |_: &std::path::Path| panic!("missing token started an identity read");
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let dir = e.root.join("spare");
    for body in [
        "{}",
        r#"{"claudeAiOauth":{}}"#,
        r#"{"claudeAiOauth":{"accessToken":null}}"#,
        r#"{"claudeAiOauth":{"accessToken":""}}"#,
    ] {
        private(&dir.join(CREDS), body);
        budget.reset();
        assert_eq!(reader.oauth(&dir).err(), Some(reason::NO_TOKEN));
        assert_eq!(charged(&budget), Duration::ZERO);
        budget.spend();
        let prior = charged(&budget);
        assert_eq!(reader.oauth(&dir).err(), Some(reason::NO_TOKEN));
        assert_eq!(charged(&budget), prior);
    }
    private(&dir.join(CREDS), "{}");
    budget.reset();
    assert!(reader.bound(&dir, true).unwrap().account().is_none());
    assert_eq!(charged(&budget), Duration::ZERO);
}

#[test]
fn an_optional_upgrade_reports_the_budget_decline_without_an_alert() {
    use crate::commands::profile::rotate::alert::{BudgetDecline, Severity};
    use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
    use crate::commands::profile::rotate::decide::Reason;
    use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured};
    use crate::commands::profile::rotate::tests_issue_1870::rd;
    use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, probes_for};
    use crate::commands::profile::rotate::tests_swap::n;

    thread_local! {
        static MEASURED: Cell<bool> = const { Cell::new(false) };
        static READS: RefCell<Vec<std::path::PathBuf>> = const { RefCell::new(Vec::new()) };
    }

    fn measure(
        ctx: &Ctx,
        snap: &Snap,
    ) -> Result<Measurement, crate::commands::profile::ProfileError> {
        MEASURED.set(true);
        let probes = probes_for(snap, &[("spare", rd(0.0, 0.0, None))]);
        let m = decide_measured(ctx, snap, rd(60.0, 14.0, None), probes, (ctx.now)())?;
        assert_eq!(
            m.decision,
            crate::commands::profile::rotate::decide::Decision::Swap {
                to: n("spare"),
                reason: Reason::Upgrade,
            }
        );
        Ok(m)
    }

    fn read(dir: &std::path::Path) -> Result<super::Account, &'static str> {
        let account = tests_fixture_identity::read(dir);
        if MEASURED.get() {
            READS.with(|reads| reads.borrow_mut().push(dir.to_path_buf()));
            // Finish the last revalidation read, then expire the allowance
            // before swap authorisation. No identity or eligibility changes.
            if dir.ends_with("spare") {
                advance(identity_budget() * 2);
            }
        }
        account
    }

    MEASURED.set(false);
    READS.with(|reads| reads.borrow_mut().clear());
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.identity_budget = budget();
    ctx.identity = read;
    ctx.settings.session_at = 70;
    ctx.settings.margin = 5;
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    assert_eq!(
        ctx.budget_declines,
        [BudgetDecline {
            severity: Severity::Note,
            reason: Reason::Upgrade,
            target: n("spare"),
        }]
    );
    READS.with(|reads| {
        assert_eq!(
            *reads.borrow(),
            [e.home.join(".claude"), e.root.join("spare")]
        )
    });
    e.assert_unchanged();
    let saved = e.rs.load_ledger().unwrap().unwrap();
    assert!(saved.alert.is_some());
    assert!(saved.advisory_alert.is_none());
    assert_eq!(saved.last_cycle.unwrap().outcome, "alerted");
}

/// Issue #3945: an allowance spent after the swap's incoming read stops the
/// claim scan, whose refusal names the profile. It is still reported as the
/// budget decline note, not as an alert.
#[test]
fn a_budget_decline_in_the_claim_scan_stays_a_note() {
    use crate::commands::profile::rotate::alert::{BudgetDecline, Severity};
    use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
    use crate::commands::profile::rotate::decide::Reason;
    use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured};
    use crate::commands::profile::rotate::tests_issue_1870::rd;
    use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, probes_for};
    use crate::commands::profile::rotate::tests_swap::{CREDS, login, n};

    thread_local! {
        static MEASURED: Cell<bool> = const { Cell::new(false) };
        static SPARE_READS: Cell<usize> = const { Cell::new(0) };
    }

    fn measure(
        ctx: &Ctx,
        snap: &Snap,
    ) -> Result<Measurement, crate::commands::profile::ProfileError> {
        MEASURED.set(true);
        let probes = probes_for(
            snap,
            &[
                ("spare", rd(0.0, 0.0, None)),
                ("third", rd(40.0, 40.0, None)),
            ],
        );
        let m = decide_measured(ctx, snap, rd(60.0, 14.0, None), probes, (ctx.now)())?;
        assert_eq!(
            m.decision,
            crate::commands::profile::rotate::decide::Decision::Swap {
                to: n("spare"),
                reason: Reason::Upgrade,
            }
        );
        Ok(m)
    }

    fn read(dir: &std::path::Path) -> Result<super::Account, &'static str> {
        let account = tests_fixture_identity::read(dir);
        if MEASURED.get() && dir.ends_with("spare") {
            SPARE_READS.set(SPARE_READS.get() + 1);
            // The second read of `spare` after measurement is the swap's
            // incoming read; spend the allowance after it, so the next read
            // is the claim scan's read of `third`.
            if SPARE_READS.get() == 2 {
                advance(identity_budget() * 2);
            }
        }
        account
    }

    MEASURED.set(false);
    SPARE_READS.set(0);
    let e = env();
    e.store.add(&n("third")).unwrap();
    login(&e.root.join("third").join(CREDS));
    let mut ctx = ctx_with(&e, measure);
    ctx.identity_budget = budget();
    ctx.identity = read;
    ctx.settings.session_at = 70;
    ctx.settings.margin = 5;
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    assert_eq!(SPARE_READS.get(), 2, "the swap made its incoming read");
    assert_eq!(
        ctx.budget_declines,
        [BudgetDecline {
            severity: Severity::Note,
            reason: Reason::Upgrade,
            target: n("spare"),
        }]
    );
    let log = std::fs::read_to_string(&e.rs.log).unwrap_or_default();
    let notes: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("note: swap declined"))
        .collect();
    assert!(!notes.is_empty(), "{log}");
    assert!(notes.iter().all(|l| l.contains("third")), "{log}");
    e.assert_unchanged();
}
