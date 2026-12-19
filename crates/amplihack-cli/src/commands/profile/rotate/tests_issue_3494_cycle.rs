//! Issue #3494: a plan login with an active block in the ledger is never
//! counted as unknown or unmeasured by the overflow decision, whatever its
//! usage read returned. A plan login without a block whose read is unknown
//! still holds the move onto overflow (issue #1698).
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: a private HOME and
//! profile root under the test's temporary folder, `work` live and out of
//! room, and `team-credits`, a usable credit profile marked for overflow.
//! The usage source is a stand-in (`Ctx.measure`). The invented plan login
//! `spare` is also out of room, and its read came back unknown, as an
//! HTTP 429 does, with its last reading standing in. The earliest plan reset
//! is four hours away, beyond `--overflow-wait 300`.
//!
//! The tests assert on the outcome, on which login is live afterwards and
//! on the decision's own record of unknown logins and holders. They pin no
//! wording, no time and no retry count.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Probed, Reading, Win, Windows};
use super::super::ledger::OverflowBlock;
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::overflow::Hold;
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, fx_credits, n};
use super::super::tests_swap::{ino_at, login};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::sync::Mutex;

const SPARE: &str = "spare";

/// What the overflow decision recorded in a cycle: the unknown plan logins
/// and the logins that kept a marked overflow profile unused.
type Seen = Option<(Vec<ProfileName>, Vec<(ProfileName, Hold)>)>;

/// One record for each test, so that the two can run side by side.
static BLOCKED_SEEN: Mutex<Seen> = Mutex::new(None);
static UNBLOCKED_SEEN: Mutex<Seen> = Mutex::new(None);

fn win(used: f64, resets_at: i64) -> Option<Win> {
    Some(Win {
        used,
        resets_at: Some(resets_at),
    })
}

fn probed(reading: Reading, session: f64, week: f64, unknown: bool) -> Probed {
    let reset = now() + 4 * 3600;
    Probed {
        reading,
        windows: Windows {
            session: win(session, reset),
            week: win(week, reset),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit: false,
        unknown,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// `work` and `spare` out of room, `spare` read as unknown with its last
/// reading standing in; `team-credits` usable.
fn measure_into(ctx: &Ctx, snap: &Snap, seen: &Mutex<Seen>) -> Result<Measurement, ProfileError> {
    let live = probed(Reading::EXHAUSTED, 100.0, 40.0, false);
    let spare = probed(
        Reading::Measured {
            session: 97.0,
            week: 77.0,
        },
        97.0,
        77.0,
        true,
    );
    let credits = probed(
        Reading::Measured {
            session: 10.0,
            week: 10.0,
        },
        10.0,
        10.0,
        false,
    );
    let m = decide_measured(
        ctx,
        snap,
        live,
        vec![(n(SPARE), spare), (n(CREDITS), credits)],
        now(),
    )?;
    *seen.lock().unwrap() = Some((m.unknown_plan.clone(), m.overflow_held.clone()));
    Ok(m)
}

fn measure_blocked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_into(ctx, snap, &BLOCKED_SEEN)
}

fn measure_unblocked(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_into(ctx, snap, &UNBLOCKED_SEEN)
}

/// The #1804 fixture with the plan login `spare` added.
fn fleet() -> Fx {
    let f = fx_credits();
    f.store.add(&n(SPARE)).unwrap();
    login(&f.root.join(SPARE).join(CREDS));
    f
}

/// Records an active spend block for `who` in the profile root's ledger.
fn block(f: &Fx, who: &str) {
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.insert(
        who.into(),
        OverflowBlock {
            model: None,
            at: now() - 60,
            until: now() + 3600,
            reason: "spend_limit".into(),
            kind: None,
        },
    );
    f.rs.save_ledger(&l).unwrap();
}

fn ctx(f: &Fx, measure: super::super::cycle::MeasureFn) -> Ctx {
    let mut c = f.ctx(|_| panic!("no login check for a credit profile"));
    c.measure = Some(measure);
    c.settings.overflow_wait = 300;
    c
}

#[cfg(target_os = "linux")]
#[test]
fn a_blocked_plan_login_with_an_unknown_read_does_not_hold_the_overflow_move() {
    let f = fleet();
    block(&f, SPARE);
    let credits_login = ino_at(&f.root.join(CREDITS).join(CREDS));
    assert!(credits_login.is_some());
    let mut c = ctx(&f, measure_blocked);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_eq!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(
        f.home_login(),
        credits_login,
        "team-credits is live: {log:?}"
    );
    let (unknown, held) = BLOCKED_SEEN.lock().unwrap().clone().expect("measured");
    assert!(!unknown.contains(&n(SPARE)), "{unknown:?}");
    assert!(!held.iter().any(|(who, _)| who == &n(SPARE)), "{held:?}");
}

#[cfg(target_os = "linux")]
#[test]
fn an_unblocked_plan_login_with_an_unknown_read_still_holds_the_overflow_move() {
    let f = fleet();
    let mut c = ctx(&f, measure_unblocked);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert_ne!(got, CycleOutcome::Swapped, "{log:?}");
    assert_eq!(f.home_login(), Some(f.live), "work stays live: {log:?}");
    let (unknown, held) = UNBLOCKED_SEEN.lock().unwrap().clone().expect("measured");
    assert!(unknown.contains(&n(SPARE)), "{unknown:?}");
    assert!(held.contains(&(n(SPARE), Hold::NotMeasured)), "{held:?}");
}
