//! Issue #3856: `profile seed-record` stopped on another profile whose login
//! has no oauth token. That profile can claim no account, so the seed goes on.
//! A profile that does claim the account still stops it.
use super::add_empty;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::identity_claims::{self, Claim};
use crate::commands::profile::rotate::login_identity::{Budget, Reader, default_read};
use crate::commands::profile::rotate::seed::{Explicit, explicit};
use crate::commands::profile::rotate::tests_swap::{Env, env, login, n, private};

fn spare_with_org() -> Account {
    Account::from_block(&serde_json::json!({
        "accountUuid": "u-spare",
        "organizationUuid": "org-spare",
        "emailAddress": "spare@example.com"
    }))
    .unwrap()
}

/// Gives profile `name` a signed-in login for the spare account, with its
/// organization, as a seed requires.
fn hold_spare(e: &Env, name: &str) {
    let dir = e.root.join(name);
    private(
        &dir.join(".claude.json"),
        &serde_json::json!({"oauthAccount": spare_with_org().block()}).to_string(),
    );
    login(&e.slot(name));
}

fn seeded() -> Env {
    let e = env();
    hold_spare(&e, "spare");
    add_empty(&e, "gone");
    e
}

fn recorded(e: &Env) -> bool {
    let state = State::new(&e.root).unwrap();
    matches!(identity_claims::record(&state, &n("spare")), Ok(Some(_)))
}

#[test]
fn a_profile_with_empty_tokens_does_not_stop_seed_record() {
    let e = seeded();
    let result = explicit(&e.store, &e.home, &n("spare"), true).unwrap();
    assert!(matches!(result, Explicit::Recorded(_)));
    assert!(recorded(&e));
}

#[test]
fn a_profile_that_claims_the_account_still_stops_seed_record() {
    let e = seeded();
    e.store.add(&n("twin")).unwrap();
    hold_spare(&e, "twin");
    let result = explicit(&e.store, &e.home, &n("spare"), true).unwrap();
    assert!(matches!(result, Explicit::Refused(_)));
    assert!(!recorded(&e));

    let state = State::new(&e.root).unwrap();
    let budget = Budget::new();
    let read = default_read();
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let claims =
        identity_claims::scan_for_seed(&e.store, &state, &n("spare"), &spare_with_org(), reader)
            .unwrap();
    assert!(matches!(claims.claim, Claim::Claimed));
    assert_eq!(claims.claimers, vec![n("twin")]);
}
