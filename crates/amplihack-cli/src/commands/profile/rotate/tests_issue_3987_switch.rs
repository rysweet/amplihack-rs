//! Issue #3987: `profile switch` onto the login `--credit-fallback` names,
//! with a session running in its folder, takes the pointer-only path of
//! #3769 though the login is not marked overflow. Nothing is moved, no pin
//! is set, and the session's login file keeps its inode and bytes.

use super::super::cycle::Ctx;
use super::super::pin::{self, PinState};
use super::super::settings::{self, CreditFallback};
use super::super::switch::{Switched, switch_in};
use super::super::tests_swap::{CREDS, Env, env, ino_at, n};
use super::super::tests_switch::assert_refused;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::FakeExchange;
use crate::commands::profile::pointer;
use crate::test_support::proc::FAKE_PID_BASE;
use std::fs;

/// A hand switch to `name` with `fallback` as the named credit fallback.
fn switch_with(e: &Env, name: &str, fallback: &'static str) -> Result<Switched, ProfileError> {
    let mut s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None)?;
    s.credit_fallback = CreditFallback::of(fallback);
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.exchange = FakeExchange::working();
    match switch_in(ctx, &n(name))? {
        Ok(s) => Ok(s),
        Err(f) => panic!("unexpected partial failure: {}", f.what),
    }
}

/// The bytes and inode of `name`'s login file.
fn login(e: &Env, name: &str) -> (Vec<u8>, Option<u64>) {
    let path = e.root.join(name).join(CREDS);
    (fs::read(&path).unwrap(), ino_at(&path))
}

#[cfg(target_os = "linux")]
#[test]
fn the_named_fallback_with_a_session_gets_only_the_pointer() {
    let e = env();
    e.proc
        .running_session(FAKE_PID_BASE + 2, &e.root.join("spare"));
    let (live, before) = (ino_at(&e.live()), login(&e, "spare"));
    assert_eq!(
        switch_with(&e, "spare", "spare").unwrap(),
        Switched::PointedOnly(n("spare"))
    );
    assert_eq!(pointer::read(&e.root).unwrap(), Some(n("spare")));
    assert_eq!(pin::read(&e.rs), PinState::None, "no pin is set");
    assert_eq!(
        login(&e, "spare"),
        before,
        "the session's login is untouched"
    );
    assert_eq!(ino_at(&e.live()), live, "the live login stays");
    assert!(!e.rs.journal.exists(), "no swap was started");
}

/// Main's refusal stands for a login the fallback does not name.
#[cfg(target_os = "linux")]
#[test]
fn another_fallback_leaves_the_running_session_refusal() {
    let e = env();
    e.proc
        .running_session(FAKE_PID_BASE + 2, &e.root.join("spare"));
    assert_refused(&e, "spare", "(session running)");
    assert!(matches!(
        switch_with(&e, "spare", "work"),
        Err(ProfileError::RotateRefused(r)) if r.contains("(session running)")
    ));
}
