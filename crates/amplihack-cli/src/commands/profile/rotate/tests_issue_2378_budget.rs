//! Issue #2378: the renewal of an expired candidate login is bounded by the
//! identity budget. A renewal that hangs is charged at most an identity
//! read's time limit, and one that succeeds is not charged, so unexpired
//! logins are still read. The budget runs on a stand-in clock.

use super::*;
use crate::commands::profile::rotate::login_identity::Budget;
use std::time::Instant;

thread_local! {
    /// The identity budget's stand-in clock: a fixed origin and the time
    /// the stand-in refreshes have let pass since.
    static ORIGIN: Instant = Instant::now();
    static PASSED: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

fn budget_now() -> Instant {
    ORIGIN.with(|o| *o) + PASSED.with(Cell::get)
}

/// A refresh that runs to its full limit (`LIVE_REFRESH_TIMEOUT`, 10 s)
/// on the budget's clock and then fails as a request whose answer never
/// came does: `refresh not saved`. Nothing is sent.
fn hung_refresh(root: &Path, dir: &Path) -> Result<bool, usage_direct::Refused> {
    let _ = root;
    POSTS.with(|p| {
        p.borrow_mut()
            .push((dir.to_path_buf(), dir.join(".oauth_refresh.lock").exists()))
    });
    PASSED.with(|p| p.set(p.get() + Duration::from_secs(10)));
    Err(reason::REFRESH_NOT_SAVED.into())
}

/// The real refresh against the stand-in server, after 10 s on the
/// budget's clock: a slow token server that does renew the login.
fn slow_refresh(root: &Path, dir: &Path) -> Result<bool, usage_direct::Refused> {
    PASSED.with(|p| p.set(p.get() + Duration::from_secs(10)));
    stand_in_refresh(root, dir)
}

/// Adds a plan profile `name` with a fixture login and identity; `expired`
/// gives it an access token that expired an hour ago and a refresh token.
fn add_login(e: &Env, name: &str, expired: bool) {
    e.store.add(&n(name)).unwrap();
    let dir = e.root.join(name);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
    private(
        &dir.join(".claude.json"),
        &json!({"oauthAccount": {"accountUuid": format!("u-{name}"), "emailAddress": format!("{name}@example.com")}})
            .to_string(),
    );
    login(&dir.join(CREDS));
    if expired {
        expire(&dir.join(CREDS), true);
    }
}

/// `spare` and two more expired logins whose renewals each run 10 s on the
/// budget's clock, and `zeta`, an unexpired login that sorts after them.
fn three_slow_renewals(
    refresh: crate::commands::profile::rotate::prelude::live_refresh::RefreshFn,
) -> (Env, Ctx) {
    let (e, mut ctx) = setup(200, true);
    for name in ["alpha", "beta"] {
        add_login(&e, name, true);
    }
    add_login(&e, "zeta", false);
    PASSED.with(|p| p.set(Duration::ZERO));
    ctx.identity_budget = Budget::with_clock(budget_now);
    ctx.refresh = refresh;
    (e, ctx)
}

#[test]
fn refreshes_that_hang_do_not_leave_an_unexpired_login_unread() {
    // Three renewals at their full 10 s would be the whole 30 s allowance;
    // each failure is charged at most an identity read's time limit.
    let (e, ctx) = three_slow_renewals(hung_refresh);
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(posts().len(), 3, "each expired login is tried once");
    assert!(
        PASSED.with(Cell::get) >= Duration::from_secs(30),
        "the renewals ran past the allowance on the clock"
    );
    assert_eq!(
        reads_of(&e.root.join("zeta")),
        1,
        "the unexpired login is read"
    );
    assert!(snap.candidates.contains(&n("zeta")), "{:?}", snap.skips);
    assert!(snap.measured_account(&n("zeta")).is_some());
    assert_eq!(skip_of(&snap, "zeta"), None);
    for name in ["alpha", "beta", "spare"] {
        assert!(!snap.candidates.contains(&n(name)), "{name}");
        assert_ne!(
            skip_of(&snap, name),
            Some(Skip::NeedsSignIn),
            "{name}: a hung refresh is not a verdict"
        );
    }
    assert!(ctx.identity_budget.available());
}

#[test]
fn slow_renewals_that_succeed_are_not_charged_to_the_identity_budget() {
    let (e, ctx) = three_slow_renewals(slow_refresh);
    let snap = first_snapshot(&e, &ctx);
    assert_eq!(posts().len(), 3, "each expired login is renewed once");
    for name in ["alpha", "beta", "spare", "zeta"] {
        assert!(
            snap.candidates.contains(&n(name)),
            "{name}: {:?}",
            snap.skips
        );
        assert!(snap.measured_account(&n(name)).is_some(), "{name}");
    }
    assert!(ctx.identity_budget.available());
}
