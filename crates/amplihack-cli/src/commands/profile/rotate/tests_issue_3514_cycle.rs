//! Issue #3514: an overflow swap is a swap the live login needs, so it is
//! never rejected because the cycle's identity read allowance is spent, as
//! #3181 already allows for threshold, failed-probe and projected swaps. An
//! upgrade swap in the same state still waits for a cycle with allowance.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, a stubbed process scan
//! and the stand-in identity reader. The usage source is a stand-in
//! (`Ctx.measure`) that first spends the whole identity read allowance, as
//! candidate reads that each run to their timeout would, and then hands its
//! readings to the real decision. The target's confirming usage re-read is
//! a stand-in too (`Ctx.reread`). The swap's own identity checks run after
//! the decision, with the allowance spent.
//!
//! Each test keeps the decision its cycle reached, so it cannot pass without
//! taking the path it is about. The tests assert on that decision, on the
//! outcome and on which login is live afterwards, by inode. They pin no
//! wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Reason, Win, Windows};
use super::super::ledger::OverflowBlock;
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::swap::{Source, swap};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{ino_at, login, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::Mutex;
use std::time::Duration;

/// Tier 1 of the overflow order, a credit login.
const TIER1: &str = "first-credits";
/// A second plan login, for the upgrade.
const SPARE: &str = "spare";
/// The API-key profile of the #1804 fixture.
const KEY: &str = "api-key";
/// When every window resets, from the cycle's start: beyond
/// `--overflow-wait 300`.
const RESET_IN: i64 = 4 * 3600;
/// How long before the cycle tier 1 was made live, so that the readings of
/// the plan login it left are taken after it left.
const LIVE_FOR: i64 = 2 * 3600;

/// The decision each test's cycle reached. `MeasureFn` is a plain function
/// pointer and tests run at once, so each test has its own.
static OVERFLOW_IN: Mutex<Option<Decision>> = Mutex::new(None);
static OVERFLOW_OUT: Mutex<Option<Decision>> = Mutex::new(None);
static UPGRADE: Mutex<Option<Decision>> = Mutex::new(None);

fn probed(reading: Reading, session: f64, week: f64) -> Probed {
    let reset = Some(now() + RESET_IN);
    Probed {
        reading,
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: week,
                resets_at: reset,
            }),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// A login with room: `session`% of its session window, 40% of its week.
fn below(session: f64) -> Probed {
    let reading = Reading::Measured {
        session,
        week: 40.0,
    };
    probed(reading, session, 40.0)
}

/// A plan login at 100% of its session window.
fn plan_out() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 100.0)
}

/// A plan login with nothing used in either window.
fn idle() -> Probed {
    let reading = Reading::Measured {
        session: 0.0,
        week: 0.0,
    };
    probed(reading, 0.0, 0.0)
}

/// The target's confirming re-read (`Ctx.reread`), with the figures it was
/// measured at. A usage read: it spends no identity read allowance.
fn confirm(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    let p = if who == &n(SPARE) {
        idle()
    } else {
        below(10.0)
    };
    (p, None)
}

/// Spends the whole identity read allowance, then runs the real decision on
/// `live` and `others` and keeps it in `kept`.
fn spent_then_decide(
    ctx: &Ctx,
    snap: &Snap,
    live: Probed,
    others: Vec<(ProfileName, Probed)>,
    kept: &Mutex<Option<Decision>>,
) -> Result<Measurement, ProfileError> {
    ctx.identity_budget.spend();
    let m = decide_measured(ctx, snap, live, others, now())?;
    *kept.lock().unwrap() = Some(m.decision.clone());
    Ok(m)
}

/// Tier 1 live below 100% (its block is in the ledger), `work` out of room
/// and `team-credits` with room.
fn tier1_blocked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![(n(WORK), plan_out()), (n(CREDITS), below(10.0))];
    spent_then_decide(ctx, snap, below(40.0), others, &OVERFLOW_IN)
}

/// Tier 1 live at 40% and not blocked; `work` and `team-credits` with room.
fn plan_has_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![(n(WORK), below(10.0)), (n(CREDITS), below(10.0))];
    spent_then_decide(ctx, snap, below(40.0), others, &OVERFLOW_OUT)
}

/// `work` live at 40%; `spare` unused; the credit login and the API key
/// with room.
fn spare_has_more_room(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(WORK)), "work is live");
    let others = vec![
        (n(SPARE), idle()),
        (n(CREDITS), below(10.0)),
        (n(KEY), Probed::platform()),
    ];
    spent_then_decide(ctx, snap, below(40.0), others, &UPGRADE)
}

/// The #1804 fixture with tier 1 added, `overflow=<tier 1>:1,<credits>:2`,
/// and made live [`LIVE_FOR`] ago by the real swap off the plan login `work`.
fn tier1_live() -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(TIER1)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-first", "emailAddress": "first@example.com"}});
    private(
        &f.root.join(TIER1).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(TIER1).join(CREDS));
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={TIER1}:1,{CREDITS}:2\n"),
    );
    let c = f.ctx(|_| panic!("no login check for a credit profile"));
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(WORK)),
        &n(TIER1),
        now() - LIVE_FOR,
    )
    .unwrap();
    (f, c)
}

/// The #1804 fixture, `work` live, with the plan login `spare` added.
fn spare_added() -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(SPARE)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-spare", "emailAddress": "spare@example.com"}});
    private(
        &f.root.join(SPARE).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(SPARE).join(CREDS));
    let c = f.ctx(|_| panic!("no login check: the API key is not a target"));
    (f, c)
}

/// One cycle. The result is returned as it is, so a test that fails shows
/// whether the cycle stayed, alerted, skipped or ended in an error.
fn run(
    f: &Fx,
    c: &mut Ctx,
    measure: MeasureFn,
) -> (Result<CycleOutcome, ProfileError>, Vec<String>) {
    c.measure = Some(measure);
    c.reread = Some(confirm);
    c.settings.overflow_wait = 300;
    let got = run_cycle(c, Mode::Watch);
    (got, f.logged())
}

fn login_of(f: &Fx, name: &str) -> Option<u64> {
    ino_at(&f.root.join(name).join(CREDS))
}

fn kept(m: &Mutex<Option<Decision>>) -> Option<Decision> {
    m.lock().unwrap().clone()
}

#[test]
fn a_blocked_live_credit_login_moves_to_the_next_tier_with_the_allowance_spent() {
    let (f, mut c) = tier1_live();
    // The record a session declined for spend left before issue #3537,
    // which stops a step writing one on a credit login: seeded as the step's
    // writer stored it, a spend block until the month's end.
    seed_step_block(&f, TIER1);
    let tier2 = login_of(&f, CREDITS);
    let (got, log) = run(&f, &mut c, tier1_blocked);
    assert_eq!(
        kept(&OVERFLOW_IN),
        Some(Decision::Swap {
            to: n(CREDITS),
            reason: Reason::OverflowIn,
        }),
        "{log:?}"
    );
    assert!(matches!(got, Ok(CycleOutcome::Swapped)), "{got:?}: {log:?}");
    assert_eq!(f.home_login(), tier2, "tier 2 is live: {log:?}");
}

#[test]
fn a_live_credit_login_moves_back_to_a_plan_login_with_room_with_the_allowance_spent() {
    let (f, mut c) = tier1_live();
    let plan = login_of(&f, WORK);
    let (got, log) = run(&f, &mut c, plan_has_room);
    assert_eq!(
        kept(&OVERFLOW_OUT),
        Some(Decision::Swap {
            to: n(WORK),
            reason: Reason::OverflowOut,
        }),
        "{log:?}"
    );
    assert!(matches!(got, Ok(CycleOutcome::Swapped)), "{got:?}: {log:?}");
    assert_eq!(f.home_login(), plan, "work is live: {log:?}");
}

#[test]
fn an_upgrade_in_the_same_state_still_waits_for_the_allowance() {
    let (f, mut c) = spare_added();
    let (got, log) = run(&f, &mut c, spare_has_more_room);
    assert_eq!(
        kept(&UPGRADE),
        Some(Decision::Swap {
            to: n(SPARE),
            reason: Reason::Upgrade,
        }),
        "{log:?}"
    );
    assert!(
        !matches!(got, Ok(CycleOutcome::Swapped)),
        "{got:?}: {log:?}"
    );
    assert_eq!(f.home_login(), Some(f.live), "work stays live: {log:?}");
}

/// A spend block on `who` as a step's writer stored one before issue #3537:
/// stating its kind, from now until the month's end.
fn seed_step_block(f: &Fx, who: &str) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    let block = OverflowBlock {
        kind: Some("spend_limit".into()),
        ..OverflowBlock::spend_limit(now())
    };
    l.overflow_blocked.insert(who.into(), block);
    f.rs.save_ledger(&l).unwrap();
}
