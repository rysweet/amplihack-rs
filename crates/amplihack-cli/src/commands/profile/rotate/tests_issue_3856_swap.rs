//! Issue #3856: a profile whose login has no oauth token, or whose sign-in
//! ended, can claim no account. A swap to a target with no identity record
//! scans every other profile for a claim; that profile must not stop it.
//! Any other failed read still refuses, and a real claim still refuses.
//!
//! The fixture `env()` swaps `work` (live) to `spare`. Neither has a record,
//! so both the incoming and the outgoing sides run the claim scan.
use super::identify::Account;
use super::identity_claims;
use super::login_identity::{Budget, Reader, default_read};
use super::swap::{Source, swap_with};
use super::swap_authorize::Mover;
use super::tests_swap::{Env, NOW, env, ino, login, n, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{HostExchange, State};
use crate::commands::profile::expected;
use crate::commands::profile::usage_direct::reason;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// An OAuth-kind login whose tokens were emptied, as an ended sign-in leaves it.
pub(super) const EMPTY_TOKENS: &str = r#"{"claudeAiOauth":{"accessToken":"","refreshToken":""}}"#;

pub(super) fn spare_account() -> Account {
    Account::from_block(&serde_json::json!({
        "accountUuid": "u-spare",
        "emailAddress": "spare@example.com"
    }))
    .unwrap()
}

/// Adds profile `name` holding a login with empty tokens.
pub(super) fn add_empty(e: &Env, name: &str) {
    e.store.add(&n(name)).unwrap();
    private(&e.slot(name), EMPTY_TOKENS);
}

/// Adds profile `name` holding a signed-in fixture login for `uuid`.
fn add_signed_in(e: &Env, name: &str, uuid: &str) {
    let dir = e.store.add(&n(name)).unwrap();
    private(
        &dir.join(".claude.json"),
        &serde_json::json!({"oauthAccount": {
            "accountUuid": uuid,
            "emailAddress": format!("{}@example.com", uuid.trim_start_matches("u-"))
        }})
        .to_string(),
    );
    login(&e.slot(name));
}

/// `work` to `spare` with `read`, as the rotator's swap would run it.
fn swap_reading(
    e: &Env,
    read: &dyn Fn(&Path) -> Result<Account, &'static str>,
) -> Result<super::super::name::ProfileName, ProfileError> {
    let budget = Budget::new();
    swap_with(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
        Reader {
            read,
            budget: &budget,
        },
        None,
        Mover::Hand,
        &HostExchange,
    )
}

fn swap_default(e: &Env) -> Result<super::super::name::ProfileName, ProfileError> {
    let read = default_read();
    swap_reading(e, &read)
}

/// Reads every login with the fixture reader, but answers `cause` for `name`.
fn failing_for(
    e: &Env,
    name: &str,
    cause: &'static str,
) -> impl Fn(&Path) -> Result<Account, &'static str> {
    let dir = e.root.join(name);
    move |d: &Path| {
        if d == dir {
            Err(cause)
        } else {
            (default_read())(d)
        }
    }
}

fn assert_moved(e: &Env) {
    assert_eq!(ino(&e.live()), e.t, "spare's login is live");
    assert_eq!(ino(&e.slot("work")), e.l, "work's login is in its slot");
    assert!(!e.rs.journal.exists());
}

fn assert_refused(e: &Env, result: Result<super::super::name::ProfileName, ProfileError>) {
    assert!(matches!(result, Err(ProfileError::RotateRefused(_))));
    e.assert_unchanged();
}

#[test]
fn fixture_without_the_extra_profile_swaps() {
    let e = env();
    let state = State::new(&e.root).unwrap();
    assert!(matches!(
        identity_claims::record(&state, &n("spare")),
        Ok(None)
    ));
    assert!(swap_default(&e).is_ok());
    assert_moved(&e);
}

#[test]
fn a_profile_with_empty_tokens_does_not_stop_the_swap() {
    let e = env();
    add_empty(&e, "gone");
    assert!(swap_default(&e).is_ok());
    assert_moved(&e);
    assert!(e.slot("gone").exists());
}

#[test]
fn a_profile_whose_sign_in_ended_does_not_stop_the_swap() {
    let e = env();
    add_signed_in(&e, "gone", "u-gone");
    let read = failing_for(&e, "gone", reason::SIGN_IN_ENDED);
    assert!(swap_reading(&e, &read).is_ok());
    assert_moved(&e);
}

#[test]
fn a_login_that_claims_the_target_still_refuses() {
    let e = env();
    add_empty(&e, "gone");
    add_signed_in(&e, "twin", "u-spare");
    assert_refused(&e, swap_default(&e));
}

#[test]
fn a_record_that_claims_the_target_still_refuses() {
    let e = env();
    add_empty(&e, "gone");
    e.store.add(&n("twin")).unwrap();
    expected::save(&e.root, &n("twin"), &spare_account(), false);
    assert_refused(&e, swap_default(&e));
}

#[test]
fn the_skipped_profile_still_claims_by_its_record() {
    let e = env();
    add_empty(&e, "gone");
    expected::save(&e.root, &n("gone"), &spare_account(), false);
    assert_refused(&e, swap_default(&e));
}

#[test]
fn any_other_failed_read_still_refuses() {
    let e = env();
    add_signed_in(&e, "gone", "u-gone");
    let read = failing_for(&e, "gone", reason::HTTP_401);
    assert_refused(&e, swap_reading(&e, &read));

    let e = env();
    add_empty(&e, "gone");
    fs::set_permissions(e.slot("gone"), fs::Permissions::from_mode(0o620)).unwrap();
    assert_refused(&e, swap_default(&e));
}

#[test]
fn a_later_sign_in_of_the_skipped_profile_invalidates_the_scan() {
    let e = env();
    add_empty(&e, "gone");
    let state = State::new(&e.root).unwrap();
    let budget = Budget::new();
    let read = default_read();
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let claims = identity_claims::scan(
        &e.store,
        &state,
        Some(&n("spare")),
        &spare_account(),
        reader,
    )
    .unwrap();
    assert!(claims.current_ignoring(&e.store, &state, None));
    login(&e.slot("gone"));
    assert!(!claims.current_ignoring(&e.store, &state, None));
}

#[path = "tests_issue_3856_seed.rs"]
mod seed;
