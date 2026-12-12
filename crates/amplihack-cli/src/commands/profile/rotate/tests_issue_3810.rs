//! Issue #3810: a login whose sign-in end has passed is never a swap target,
//! and `profile switch` to it is refused with the reason. A login past its
//! end works only until its access token expires (#3808).
//!
//! `work` is live in `~/.claude` and `spare` is parked, in a private home
//! and profile root (`tests_swap::env`). A stand-in `claude auth status`
//! (`StandIn`) reports the end times. Usage readings come from a stand-in
//! reader. No real login or tool is read.

use super::cycle::{Ctx, Mode, run_cycle};
use super::decide::Probed;
use super::identify::Skip;
use super::log::Sink;
use super::observe::{Measurement, Snap, decide_measured, snapshot};
use super::settings;
use super::switch::switch_in;
use super::tests_fixture_identity;
use super::tests_issue_1870::rd;
use super::tests_revalidate_cause::{ctx_with, log_of, probes_for};
use super::tests_swap::{Env, env, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{FakeExchange, State};
use crate::commands::profile::sign_in_end::{Place, read_all, utc};
use crate::commands::profile::tests_sign_in_end::StandIn;

const HOUR: i64 = 3600;
const DAY: i64 = 86_400;

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `work` at its session threshold, so a swap is due; `spare` has room.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let spare: Probed = rd(1.0, 10.0, None);
    let probes = probes_for(snap, &[("spare", spare)]);
    decide_measured(ctx, snap, rd(90.0, 10.0, None), probes, (ctx.now)())
}

fn live_of(e: &Env) -> Option<String> {
    e.rs.load_ledger().unwrap().unwrap().live
}

#[test]
fn a_parked_login_past_its_sign_in_end_is_no_target() {
    let (e, s) = (env(), StandIn::new());
    s.answer("live", &utc(Some(now() + 30 * DAY)));
    s.answer("spare", &utc(Some(now() - 3 * HOUR)));
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = tests_fixture_identity::read;
    ctx.sign_in_claude = s.claude();
    assert!(ctx.settings.sign_in_end_margin > 0);

    let mut snap = snapshot(&ctx, &State::new(&e.root).unwrap()).unwrap();
    let mut out = Sink::new(None, false, false);
    super::sign_in_end::read_unlocked(&ctx, &mut out, &mut snap);
    assert!(
        snap.skips.contains(&(n("spare"), Skip::SignInEnd)),
        "{:?}",
        snap.skips
    );
    assert!(!snap.candidates.contains(&n("spare")));

    ctx.identity_budget.reset();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(live_of(&e).as_deref(), Some("work"), "{}", log_of(&e));
}

#[test]
fn switch_to_a_login_past_its_sign_in_end_is_refused_and_changes_nothing() {
    let e = env();
    let s = StandIn::new();
    let end = now() - 3 * HOUR;
    s.answer("spare", &utc(Some(end)));
    let logins = [(n("spare"), Place::Parked)];
    let (ends, unsaved) = read_all(&e.store, &e.home, &s.claude(), &logins, 1, false);
    assert_eq!((ends[0].end, unsaved), (Some(end), None));

    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    assert!(settings.sign_in_end_margin > 0);
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.exchange = FakeExchange::working();
    let before = live_of(&e);
    match switch_in(ctx, &n("spare")) {
        Err(ProfileError::RotateRefused(reason)) => {
            assert!(reason.contains(&utc(Some(end))), "{reason}");
        }
        Err(other) => panic!("expected a refusal, got {other}"),
        Ok(_) => panic!("the switch to a login past its sign-in end went ahead"),
    }
    assert_eq!(live_of(&e), before);
    assert_ne!(live_of(&e).as_deref(), Some("spare"));
}
