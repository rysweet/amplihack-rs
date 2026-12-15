//! Issue #3860 with #3873: the whole order in a real cycle, with the credit
//! fallback (`--credit-fallback`) named.
//!
//! The maintainer's order, first to last: a plan login under
//! `--target-week-max` with session room; a plan login above it with session
//! room; a credit login, as the overflow rules choose it; and the credit
//! fallback only after all of those.
//!
//! The fleet is the #3867 cycle fixture (`tests_issue_3867_cycle::start`)
//! with one more plan login, `extra`. `work` is live and spent. `reserve` is
//! the named fallback and is spent, `team-credits` and the API key are
//! marked overflow. Each rung runs one real `run_cycle` on a fresh fleet,
//! with the readings handed to the real decision by a stand-in measurement.
//! Plan readings reset in four hours. With the default `--overflow-wait` the
//! gate lets a credit move through; at a week it holds, so no credit move is
//! chosen. The test asserts the decision, the login recorded as taken above
//! the ceiling, the outcome and the swap record. It checks no wording.
//!
//! Review round 8, finding 1, as ruled by the maintainer: the fallback counts
//! a login above the ceiling as room only by the test the move uses
//! (`overflow_near::above_room`), per-model weeks included. Rung 5 is a
//! login above the ceiling with session room and a model week at or above
//! `--week-at`: the cycle does not take it, so it keeps neither the move onto
//! the fallback out nor a host already on the fallback off credits.

use super::super::cycle::{Ctx, CycleOutcome, MeasureFn, Mode, run_cycle};
use super::super::decide::{Decision, Probed, Reason};
use super::super::observe::{Measurement, Snap, decide_measured, live_name};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3504_cycle::swapped_earlier;
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, live_after, private_env, reading_of, readings, room, spent, start, swapped_to,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_parse::UsageWindow;
use crate::test_support::env_lock;
use std::sync::Mutex;

/// A third plan login, above the ceiling where a rung says so.
const EXTRA: &str = "extra";
/// The default `--overflow-wait`: four hours to the plan resets is far.
const GATE_OPEN: u64 = 1800;
/// A week: the overflow gate holds and no credit move is chosen.
const GATE_HELD: u64 = 604_800;

/// The last decision, the login it recorded as taken above the ceiling and
/// whether the host is on the fallback for want of plan room.
static DECIDED: Mutex<Option<(Decision, Option<ProfileName>, bool)>> = Mutex::new(None);

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let live = live_name(&snap.live).expect("a known live login");
    let others = snap
        .candidates
        .iter()
        .map(|c| (c.clone(), reading_of(c.as_str())))
        .collect();
    let m = decide_measured(ctx, snap, reading_of(live.as_str()), others, now())?;
    let on_credit = m.seen.credit_fallback.on_credit;
    *DECIDED.lock().unwrap() = Some((m.decision.clone(), m.seen.above_ceiling.clone(), on_credit));
    Ok(m)
}

/// The #3867 fleet with `reserve` named as the fallback, `extra` added, and
/// the overflow gate set by `wait`.
fn fleet(wait: u64) -> (Fx, Ctx) {
    let (f, mut c) = start(Some(RESERVE));
    f.store.add(&n(EXTRA)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": "u-extra", "emailAddress": "extra@example.com"}});
    private(
        &f.root.join(EXTRA).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(EXTRA).join(CREDS));
    c.settings.overflow_wait = wait;
    let m: MeasureFn = measure;
    c.measure = Some(m);
    // A confirming read gives the rung's reading, taken now.
    c.reread = Some(|ctx, who, _| {
        let mut p = reading_of(who.as_str());
        p.observed_at = Some((ctx.now)());
        (p, None)
    });
    (f, c)
}

/// What one rung of the order gives: the decision, the login recorded as
/// taken above the ceiling, the outcome and the login the swap record names.
type Got = (Decision, Option<ProfileName>, CycleOutcome, Option<String>);

fn rung(wait: u64, spare: Probed, extra: Probed) -> (Got, Vec<String>) {
    let (f, mut c) = fleet(wait);
    let _env = private_env(&f, &c);
    readings(&[
        (WORK, spent()),
        (SPARE, spare),
        (EXTRA, extra),
        (RESERVE, spent()),
    ]);
    *DECIDED.lock().unwrap() = None;
    let outcome = run_cycle(&mut c, Mode::Watch).unwrap();
    let (decision, above, _) = DECIDED.lock().unwrap().take().expect("a decision");
    ((decision, above, outcome, swapped_to(&f)), f.logged())
}

fn swap(to: &str, reason: Reason) -> Decision {
    Decision::Swap { to: n(to), reason }
}

/// The target of a swap.
fn target(d: &Decision) -> Option<&str> {
    match d {
        Decision::Swap { to, .. } => Some(to.as_str()),
        _ => None,
    }
}

#[test]
fn the_order_is_under_the_ceiling_then_above_it_then_credits_then_the_fallback() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let above_with_room = || room(10.0, 97.0);
    let above_no_session_room = || room(90.0, 97.0);

    // 1. A plan login under the ceiling with session room comes first, with
    // a plan login above the ceiling, credits and the fallback all usable.
    let ((d, above, out, rec), log) = rung(GATE_OPEN, room(10.0, 50.0), above_with_room());
    assert_eq!(target(&d), Some(SPARE), "{log:?}");
    assert_eq!(above, None, "{log:?}");
    assert_eq!(
        (out, rec.as_deref()),
        (CycleOutcome::Swapped, Some(SPARE)),
        "{log:?}"
    );

    // 2. With no plan login under the ceiling, the plan login above it with
    // session room comes before a usable credit login and the fallback.
    let ((d, above, out, rec), log) = rung(GATE_OPEN, spent(), above_with_room());
    assert_eq!(d, swap(EXTRA, Reason::Threshold), "{log:?}");
    assert_eq!(above, Some(n(EXTRA)), "{log:?}");
    assert_eq!(
        (out, rec.as_deref()),
        (CycleOutcome::Swapped, Some(EXTRA)),
        "{log:?}"
    );

    // 3. With no plan login that has session room, the credit login comes
    // before the fallback.
    let ((d, above, out, rec), log) = rung(GATE_OPEN, spent(), above_no_session_room());
    assert_eq!(d, swap(CREDITS, Reason::OverflowIn), "{log:?}");
    assert_eq!(above, None, "{log:?}");
    assert_eq!(
        (out, rec.as_deref()),
        (CycleOutcome::Swapped, Some(CREDITS))
    );

    // 4. With no plan room and no credit move chosen, the host takes the
    // named fallback.
    let ((d, above, out, rec), log) = rung(GATE_HELD, spent(), above_no_session_room());
    assert_eq!(d, swap(RESERVE, Reason::CreditFallback), "{log:?}");
    assert_eq!(above, None, "{log:?}");
    assert_eq!(
        (out, rec.as_deref()),
        (CycleOutcome::Swapped, Some(RESERVE))
    );

    // 5. A login above the ceiling that the cycle will not take keeps the
    // fallback neither out nor, once the host is on it, off credits.
    fifth_rung();
}

/// `p` with a Fable week at `used`.
fn with_model_week(mut p: Probed, used: f64) -> Probed {
    p.windows.week_models.push(UsageWindow {
        label: "Fable".into(),
        used_percentage: used,
        resets_at: None,
        resets_text: None,
        observed_at: None,
    });
    p
}

/// Rung 5. `extra` is above the ceiling with session room and both windows
/// below 100%, but its Fable week is past `--week-at` (90 by default), so the
/// move above the ceiling passes it over. With no credit move chosen the host
/// takes the fallback. In the next cycle, with the same readings, the host
/// stays on the fallback and is recorded as on credits.
fn fifth_rung() {
    let (f, mut c) = fleet(GATE_HELD);
    let _env = private_env(&f, &c);
    let extra = with_model_week(room(10.0, 97.0), 91.0);
    readings(&[
        (WORK, spent()),
        (SPARE, spent()),
        (EXTRA, extra),
        (RESERVE, spent()),
    ]);
    *DECIDED.lock().unwrap() = None;
    let out = run_cycle(&mut c, Mode::Watch).unwrap();
    let (d, above, on_credit) = DECIDED.lock().unwrap().take().expect("a decision");
    assert_eq!(d, swap(RESERVE, Reason::CreditFallback), "{:?}", f.logged());
    assert_eq!(above, None, "{:?}", f.logged());
    assert!(on_credit, "{:?}", f.logged());
    assert_eq!(
        (out, swapped_to(&f).as_deref()),
        (CycleOutcome::Swapped, Some(RESERVE))
    );

    // The host already on the fallback stays there, on credits.
    swapped_earlier(&f);
    let again = run_cycle(&mut c, Mode::Watch).unwrap();
    let (d, above, on_credit) = DECIDED.lock().unwrap().take().expect("a decision");
    assert_eq!(d, Decision::Stay, "{:?}", f.logged());
    assert_eq!(above, None, "{:?}", f.logged());
    assert!(on_credit, "{:?}", f.logged());
    assert_eq!(again, CycleOutcome::Stayed, "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
}
