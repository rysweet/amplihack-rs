//! Issue #3812: `profile switch` to a login whose sign-in end has passed is
//! refused when that end was never cached. The switch reads it with the
//! rotator's reader (a stand-in `claude auth status`) before the lock, and
//! moves nothing.

use super::cycle::Ctx;
use super::settings;
use super::switch::{switch_in, unread_line};
use super::tests_swap::{env, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::FakeExchange;
use crate::commands::profile::pointer;
use crate::commands::profile::sign_in_end::{Cause, utc};
use crate::commands::profile::tests_sign_in_end::StandIn;
use std::fs;

#[test]
fn switch_reads_an_uncached_passed_end_and_refuses() {
    let (e, s) = (env(), StandIn::new());
    let end = chrono::Utc::now().timestamp() - 3 * 3600;
    s.answer("spare", &utc(Some(end)));
    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.sign_in_claude = s.claude();
    ctx.exchange = FakeExchange::working();
    let live_file = e.home.join(".claude").join(".credentials.json");
    let spare_file = e.root.join("spare").join(".credentials.json");
    let ledger = |e: &super::tests_swap::Env| e.rs.load_ledger().unwrap().and_then(|l| l.live);
    let before = (
        ledger(&e),
        fs::read(&live_file).unwrap(),
        fs::read(&spare_file).unwrap(),
    );
    let pointer_before = pointer::read(&e.root).unwrap();

    // The refusal names the end the reader returned, so a refusal for an
    // unrelated reason does not pass.
    match switch_in(ctx, &n("spare")) {
        Err(ProfileError::RotateRefused(reason)) => {
            assert!(reason.contains(&utc(Some(end))), "{reason}");
        }
        other => panic!("expected a refusal naming the end, got {other:?}"),
    }
    assert_eq!(s.count("spare"), 1, "the reader ran once for the target");
    let after = (
        ledger(&e),
        fs::read(&live_file).unwrap(),
        fs::read(&spare_file).unwrap(),
    );
    assert_eq!(after, before);
    assert_ne!(after.0.as_deref(), Some("spare"));
    assert_eq!(pointer::read(&e.root).unwrap(), pointer_before);
}

/// A read that gives no end is not a gate (the switch goes on), but the
/// log names its cause, so "not checked" is told apart from "not passed".
#[test]
fn switch_logs_the_cause_when_the_end_read_fails() {
    let (e, s) = (env(), StandIn::new());
    s.fail("spare");
    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.sign_in_claude = s.claude();
    ctx.exchange = FakeExchange::working();

    let result = switch_in(ctx, &n("spare"));
    assert!(
        !matches!(&result, Err(ProfileError::RotateRefused(r)) if r.contains("end has passed")),
        "a failed read must not refuse as a passed end: {result:?}"
    );
    assert_eq!(s.count("spare"), 1, "the reader ran once for the target");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    let line = unread_line(&n("spare"), Some(Cause::Exited.text()));
    assert!(log.contains(&line), "{line:?} not in the log:\n{log}");
}
