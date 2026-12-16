//! Issue #3945: a swap's own read of the outgoing and the incoming login
//! renews an expired token once, through the refresh the cycle set, and then
//! reads the identity from the renewed login, as #1753 does for the live
//! login before the snapshot.
//!
//! No cycle can bring an expired outgoing or incoming login to the swap
//! without the clock: the prelude renews `~/.claude` and the snapshot renews
//! each candidate. So this test drives the swap itself. The fixture `env()`
//! swaps `work` (live) to `spare`; both tokens are past `expiresAt`, and the
//! reader refuses an expired token as the direct identity read does.
use super::super::login_identity::{Budget, Reader, default_read};
use super::super::swap::{Source, swap_with};
use super::super::tests_swap::{NOW, env, ino, n};
use super::Mover;
use crate::commands::profile::auto_switch::kit::HostExchange;
use crate::commands::profile::usage_direct::{self, Refused, reason};
use std::path::Path;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Sets the login's `expiresAt` to `at`, in place, with a refresh token.
fn expires(path: &Path, at: i64) {
    let mut v: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    v["claudeAiOauth"]["refreshToken"] = "SENTINEL-REFRESH".into();
    v["claudeAiOauth"]["expiresAt"] = at.into();
    std::fs::write(path, v.to_string()).unwrap();
}

/// The stand-in refresh: renews the login in `dir` for an hour.
fn renew(_root: &Path, dir: &Path) -> Result<bool, Refused> {
    expires(&dir.join(".credentials.json"), now_ms() + 3_600_000);
    Ok(true)
}

/// The fixture reader, refusing an expired token as the direct read does.
fn read(dir: &Path) -> Result<super::super::identify::Account, &'static str> {
    if usage_direct::expired(dir, now_ms()) {
        return Err(reason::EXPIRED);
    }
    (default_read())(dir)
}

#[test]
fn expired_refreshable_outgoing_and_incoming_logins_are_renewed_then_swapped() {
    let e = env();
    let live = e.live();
    let target = e.slot("spare");
    for path in [&live, &target] {
        expires(path, now_ms() - 60_000);
    }
    let budget = Budget::new();
    budget.set_refresh(&e.root, renew);
    let result = swap_with(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
        Reader {
            read: &read,
            budget: &budget,
        },
        None,
        Mover::Hand,
        &HostExchange,
    );
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(ino(&e.live()), e.t, "spare's login is live");
    assert_eq!(ino(&e.slot("work")), e.l, "work's login is in its slot");
}
