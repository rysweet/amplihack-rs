//! Issue #3504: a live credit login that is declined for its spend limit is
//! blocked in the rotate ledger, and the same cycle follows the rule for a blocked live overflow login: the next
//! overflow tier when the earliest plan reset is beyond `--overflow-wait`,
//! otherwise an eligible plan login or, issue #3568, the plan login that
//! regains capacity first.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: a private HOME and
//! profile root under the test's temporary folder. The invented credit
//! profile `first-credits` is marked at tier 1 and `team-credits` at tier 2.
//! The real swap makes tier 1 live before the cycle under test. The usage
//! source is a stand-in (`Ctx.measure`) that hands its readings to the real
//! decision. The plan login `work` is at 100% and resets in four hours,
//! beyond `--overflow-wait 300`, so no plan login is usable.
//!
//! The tests assert on the outcome, on which login is live afterwards, and
//! on the blocks `profile overflow list` reads. They pin no wording.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reading, Win, Windows};
use super::super::measure::ProbeLabel;
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::overflow_blocks;
use super::super::swap::{Source, swap};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{ino_at, login, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::path::Path;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Tier 1 of the overflow order.
pub(super) const TIER1: &str = "first-credits";
/// How long after the first fixture reading of the test process the windows
/// of [`probed`] reset. The time is fixed then and serves every later
/// reading of the process ([`reset_at`]), so a test that starts later sees
/// its windows reset sooner than this after its own start.
pub(super) const RESET_IN: i64 = 4 * 3600;

/// The decision of the test that records it, so that it can assert a stay.
static STAY_DECISION: Mutex<Option<Decision>> = Mutex::new(None);

/// When the windows of [`probed`] reset: [`RESET_IN`] after the first time a
/// fixture reading is built, then fixed. Every read of a test, the
/// confirming read included, returns the same times whatever second it runs
/// in (issue #3860, PR #3864). The readings are built in plain `fn`s, which
/// the cycle calls with no state of the test, so the time is kept here.
fn reset_at() -> i64 {
    static AT: OnceLock<i64> = OnceLock::new();
    *AT.get_or_init(|| now() + RESET_IN)
}

pub(super) fn probed(reading: Reading, session: f64, week: f64) -> Probed {
    let reset = Some(reset_at());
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

fn below(session: f64) -> Probed {
    probed(
        Reading::Measured {
            session,
            week: 40.0,
        },
        session,
        40.0,
    )
}

/// Every plan login at 100% of its session window.
pub(super) fn plan_out() -> Probed {
    probed(Reading::EXHAUSTED, 100.0, 100.0)
}

/// The real decision with tier 1 live on `live`, the plan login out of room
/// and `team-credits` on `credits`.
fn decide_on(
    ctx: &Ctx,
    snap: &Snap,
    live: Probed,
    credits: Probed,
) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![(n(WORK), plan_out()), (n(CREDITS), credits)];
    decide_measured(ctx, snap, live, others, now())
}

/// Tier 1 at 100% of its session window, its probe with no spend limit.
fn full() -> Probed {
    let reading = Reading::Measured {
        session: 100.0,
        week: 95.0,
    };
    probed(reading, 100.0, 95.0)
}

/// Tier 1 below 100% of its session window, its probe with no spend limit;
/// tier 2 with room.
fn tier1_below(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, below(40.0), below(10.0))
}

/// Tier 1 full; tier 2 with room.
pub(super) fn tier1_full(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, full(), below(10.0))
}

/// Tier 1 full; `team-credits`, then a plan login, out of room.
pub(super) fn tier1_full_alone(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    decide_on(ctx, snap, full(), plan_out())
}

/// [`tier1_below`], keeping the decision for the test to read.
fn tier1_below_kept(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = tier1_below(ctx, snap)?;
    *STAY_DECISION.lock().unwrap() = Some(m.decision.clone());
    Ok(m)
}

/// The fixture with tier 1 added, marked as `overflow`, and made live by the
/// real swap off the plan login.
pub(super) fn tier1_live(overflow: &str) -> (Fx, Ctx) {
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-first", "emailAddress": "first@example.com"}});
    tier1_live_as(overflow, &account.to_string())
}

/// [`tier1_live`], with tier 1's `.claude.json` holding `account`.
fn tier1_live_as(overflow: &str, account: &str) -> (Fx, Ctx) {
    let f = fx_credits();
    f.store.add(&n(TIER1)).unwrap();
    private(&f.root.join(TIER1).join(".claude.json"), account);
    login(&f.root.join(TIER1).join(CREDS));
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={overflow}\n"),
    );
    let c = f.ctx(|_| panic!("no login check for a credit profile"));
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(WORK)),
        &n(TIER1),
        now(),
    )
    .unwrap();
    (f, c)
}

pub(super) fn run(f: &Fx, c: &mut Ctx, measure: MeasureFn) -> (CycleOutcome, Vec<String>) {
    c.measure = Some(measure);
    c.settings.overflow_wait = 300;
    let got = run_cycle(c, Mode::Watch).unwrap();
    (got, f.logged())
}

/// Dates the swap onto tier 1 ten minutes before the cycle, so a target read
/// in the cycle is later than the swap whatever second the test runs in.
pub(super) fn swapped_earlier(f: &Fx) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.swapped_at = Some(now() - 600);
    f.rs.save_ledger(&l).unwrap();
}

/// The end of the block `profile overflow list` shows on `name`, if any.
pub(super) fn listed(f: &Fx, name: &str) -> Option<i64> {
    overflow_blocks(&f.root, now()).unwrap().get(name).copied()
}

pub(super) fn live_login(f: &Fx, name: &str) -> Option<u64> {
    ino_at(&f.root.join(name).join(CREDS))
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_login_declined_for_spend_moves_to_tier_2_and_is_listed_as_blocked() {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    // The record a session declined for spend left before issue #3537,
    // which stops a step writing one on a credit login: seeded as the step's
    // writer stored it, a spend block until the month's end.
    seed_step_block(&f, TIER1);
    assert!(listed(&f, TIER1).is_some(), "the spend limit is recorded");
    let tier2 = live_login(&f, CREDITS);
    let (got, log) = run(&f, &mut c, tier1_below);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), tier2, "tier 2 is live: {log:?}");
    assert!(listed(&f, TIER1).is_some(), "tier 1 is still blocked");
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_login_with_a_full_session_window_is_not_blocked_and_moves_to_tier_2() {
    // Issue #3627: a full session window is not a block on a credit login.
    // Issue #3728: it is judged as a plan login is, so tier 1 at its session
    // limit is left for tier 2, which has room.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let tier2 = live_login(&f, CREDITS);
    let (got, log) = run(&f, &mut c, tier1_full);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), tier2, "tier 2 is live: {log:?}");
    assert_eq!(listed(&f, TIER1), None, "tier 1 is not blocked");
}

#[cfg(target_os = "linux")]
#[test]
fn a_blocked_credit_login_with_no_other_tier_moves_to_the_plan_login_that_regains_first() {
    // Only tier 1 is marked: `team-credits` is a plan login, out of room,
    // and the API key is not marked. Issue #3568: with no eligible plan
    // login, the blocked credit login is left for the plan login that
    // regains capacity first; both reset together, so the first one, `work`.
    // Issue #1906, rule 1, made this an ALERT; issue #3758 changed the
    // expectation back and kept the fixture, since tier 1 declines every call.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    seed_step_block(&f, TIER1);
    let work = live_login(&f, WORK);
    // The freshness gate reads the target again, and finds it as measured.
    c.reread = Some(|_, _, _| (plan_out(), None));
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_alone);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), work, "the plan login is live: {log:?}");
    assert!(listed(&f, TIER1).is_some(), "tier 1 is listed as blocked");
}

/// The confirming read of the plan login that regains first gives its reset
/// times a second later than the first read did, so the other plan login now
/// regains first. The move still goes ahead: the confirming read checks that
/// the target's reading is fresh and that it still gives a regain time,
/// whichever window keeps it full, and the cycle's first reads fixed the
/// order (issue #3860, PR #3864).
fn plan_out_a_second_later() -> Probed {
    a_second_later(plan_out())
}

/// `p` with each reset time a second later.
fn a_second_later(mut p: Probed) -> Probed {
    for w in [p.windows.session.as_mut(), p.windows.week.as_mut()]
        .into_iter()
        .flatten()
    {
        w.resets_at = w.resets_at.map(|r| r + 1);
    }
    p
}

#[cfg(target_os = "linux")]
#[test]
fn the_move_to_the_plan_login_that_regains_first_survives_a_confirming_read_a_second_later() {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    seed_step_block(&f, TIER1);
    let work = live_login(&f, WORK);
    c.reread = Some(|_, _, _| (plan_out_a_second_later(), None));
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_alone);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), work, "the plan login is live: {log:?}");
}

/// A plan login whose week is at 100%, with session room.
fn week_out() -> Probed {
    let reading = Reading::Measured {
        session: 10.0,
        week: 100.0,
    };
    probed(reading, 10.0, 100.0)
}

/// Tier 1 full; both plan logins with their week at 100% and session room.
fn tier1_full_weeks_out(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![(n(WORK), week_out()), (n(CREDITS), week_out())];
    decide_measured(ctx, snap, full(), others, now())
}

#[cfg(target_os = "linux")]
#[test]
fn the_move_to_a_plan_login_its_week_keeps_full_survives_a_confirming_read_a_second_later() {
    // Issue #3860 (PR #3864, review round 9): the week, not the session,
    // keeps both plan logins full. The first reads take `work`, the first of
    // the two that regain together; its confirming read gives the week's
    // reset a second later, so `team-credits` now regains first. The order
    // of the first reads holds whichever window keeps the target full.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    seed_step_block(&f, TIER1);
    let work = live_login(&f, WORK);
    c.reread = Some(|_, _, _| (a_second_later(week_out()), None));
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_weeks_out);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), work, "the plan login is live: {log:?}");
}

/// Issue #3860 (PR #3864, review of 8b763a06): the source's organisation,
/// and another one.
const SOURCE_ORG: &str = "org-source";
const OTHER_ORG: &str = "org-other";

/// A `.claude.json` for the fixture's account `uuid` and `email` in `org`.
fn account_in(uuid: &str, email: &str, org: &str) -> String {
    serde_json::json!({"oauthAccount": {
        "accountUuid": uuid, "emailAddress": email, "organizationUuid": org}})
    .to_string()
}

/// Two plan logins added for the organisation case: neither has been live,
/// so no account is recorded for either.
const NORTH: &str = "north";
const SOUTH: &str = "south";

/// `who`'s `.claude.json` holds its account in `org`, and its login is
/// written again, since the fixture's login carries the account it finds
/// there.
fn in_org(root: &Path, who: &str, org: &str) {
    let account = account_in(&format!("u-{who}"), &format!("{who}@example.com"), org);
    private(&root.join(who).join(".claude.json"), &account);
    login(&root.join(who).join(CREDS));
}

/// `p` with no reset time on either window.
fn no_reset(mut p: Probed) -> Probed {
    for w in [p.windows.session.as_mut(), p.windows.week.as_mut()]
        .into_iter()
        .flatten()
    {
        w.resets_at = None;
    }
    p
}

/// Tier 1 full; `north` and `south` out of room and regaining together;
/// `work` and `team-credits` out of room with no known reset, so the move to
/// the plan login that regains first never takes them.
fn tier1_full_north_first(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(live_name(&snap.live), Some(&n(TIER1)), "tier 1 is live");
    let others = vec![
        (n(NORTH), plan_out()),
        (n(SOUTH), plan_out()),
        (n(WORK), no_reset(plan_out())),
        (n(CREDITS), no_reset(plan_out())),
    ];
    decide_measured(ctx, snap, full(), others, now())
}

/// The confirming read finds the target as measured. Meanwhile `south`, a
/// plan login that is not the target, is read in the source's organisation.
fn south_joins_the_source(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    in_org(ctx.store.root(), SOUTH, SOURCE_ORG);
    (plan_out(), None)
}

#[cfg(target_os = "linux")]
#[test]
fn the_kept_regain_order_never_makes_a_crossing_a_same_organisation_login_now_avoids() {
    // Tier 1 is in the source's organisation; `north` and `south` are in
    // another, so the first reads make the crossing onto `north`, the first
    // of the two that regain together. Under the lock `south` is in the
    // source's organisation. The order kept from the first reads does not
    // carry the move across organisations past it: `north` does not become
    // live. The change under the lock is an affinity change, so the cycle
    // skips and tier 1 stays live.
    let tier1 = account_in("u-first", "first@example.com", SOURCE_ORG);
    let (f, mut c) = tier1_live_as(&format!("{TIER1}:1"), &tier1);
    let tier1 = f.home_login();
    for who in [NORTH, SOUTH] {
        f.store.add(&n(who)).unwrap();
        in_org(&f.root, who, OTHER_ORG);
    }
    seed_step_block(&f, TIER1);
    let north = live_login(&f, NORTH);
    c.reread = Some(south_joins_the_source);
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_north_first);
    assert_eq!(got, CycleOutcome::Skipped, "{log:?}");
    assert_eq!(f.home_login(), tier1, "tier 1 stays live: {log:?}");
    assert_ne!(f.home_login(), north, "no crossing onto north: {log:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_target_with_no_known_regain_on_its_confirming_read_is_not_taken() {
    // A plan login with no known reset is not chosen by the move to the one
    // that regains first, and its confirming read does not keep it either:
    // `work`, read with no reset time, is rejected. Issue #3962: tier 1 is
    // full and blocked, so that rejection does not end the cycle's choice:
    // the credit login, read in this cycle, is taken on that read.
    let (f, mut c) = tier1_live(&format!("{TIER1}:1"));
    seed_step_block(&f, TIER1);
    let tier1 = f.home_login();
    c.reread = Some(|_, _, _| (no_reset(plan_out()), None));
    swapped_earlier(&f);
    let (got, log) = run(&f, &mut c, tier1_full_alone);
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    let lines = log.join("\n");
    assert!(
        lines.contains(&format!("reject: {WORK} no room")),
        "{lines}"
    );
    assert!(
        lines.contains(&format!("swap {TIER1}->{CREDITS} ")),
        "{lines}"
    );
    assert!(!lines.contains(&format!("reread: {CREDITS}")), "{lines}");
    assert_ne!(f.home_login(), tier1, "tier 1 is left: {log:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn a_credit_login_below_a_full_session_window_and_not_declined_stays() {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    let tier1 = f.home_login();
    let (got, log) = run(&f, &mut c, tier1_below_kept);
    assert_eq!(
        STAY_DECISION.lock().unwrap().clone(),
        Some(Decision::Stay),
        "{log:?}"
    );
    assert_eq!(got, CycleOutcome::Stayed, "{log:?}");
    assert_eq!(f.home_login(), tier1, "tier 1 stays live: {log:?}");
    assert_eq!(listed(&f, TIER1), None, "tier 1 is not blocked");
}

/// A spend block on `who` as a step's writer stored one before issue #3537:
/// stating its kind, from now until the month's end.
#[cfg(target_os = "linux")]
pub(super) fn seed_step_block(f: &Fx, who: &str) {
    use super::super::ledger::OverflowBlock;
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    let block = OverflowBlock {
        kind: Some("spend_limit".into()),
        ..OverflowBlock::spend_limit(now())
    };
    l.overflow_blocked.insert(who.into(), block);
    f.rs.save_ledger(&l).unwrap();
}
