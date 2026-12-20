//! Ownership fixtures never use host credentials, processes or state.
use super::*;
use crate::commands::profile::expected;
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_swap::{Env, env, n, private};
use std::os::unix::fs::PermissionsExt;

fn installed() -> Env {
    let e = env();
    e.swap().unwrap();
    e
}

fn read(e: &Env, cause: &'static str) -> Result<Ended, ProfileError> {
    let budget = Budget::new();
    let read = |dir: &Path| {
        if dir == e.home.join(".claude") {
            Err(cause)
        } else {
            tests_fixture_identity::read(dir)
        }
    };
    Ended::read(
        &e.store,
        &e.rs,
        &e.home,
        Reader {
            read: &read,
            budget: &budget,
        },
    )
}

#[test]
fn missing_tokens_are_authorized_only_by_the_retained_owner_and_inode() {
    let e = installed();
    private(&e.live(), "{}"); // Simulate sign-out in place, preserving the proven inode.
    let before = fs::read(e.live()).unwrap();
    let proof = read(&e, reason::HTTP_401).unwrap(); // No server call is needed for absent tokens.
    assert_eq!(proof.owner, n("spare"));
    assert_eq!(proof.account.key(), "u-spare");
    assert!(proof.current(&e.store, &e.rs));
    assert_eq!(fs::read(e.live()).unwrap(), before);
    assert!(e.linked("spare"), "the link stands");
}

#[test]
fn nonrenewable_identity_is_conclusive_but_generic_failures_are_not() {
    let e = installed();
    let proof = read(&e, reason::SIGN_IN_ENDED).unwrap();
    assert!(proof.current(&e.store, &e.rs));
    for cause in [
        reason::HTTP_401,
        reason::HTTP_429,
        reason::TRANSPORT,
        reason::TIMEOUT,
        reason::UNREADABLE_CREDS,
        reason::EXPIRED,
        reason::NO_REFRESH_TOKEN,
    ] {
        assert!(read(&e, cause).is_err(), "{cause}");
    }
    let budget = Budget::new();
    assert!(
        Ended::read(
            &e.store,
            &e.rs,
            &e.home,
            Reader {
                read: &tests_fixture_identity::read,
                budget: &budget
            }
        )
        .is_err()
    );
}

#[test]
fn absent_legacy_and_conflicting_ledger_evidence_refuses_without_writes() {
    for mode in 0..7 {
        let e = installed();
        let mut ledger = e.rs.load_ledger().unwrap().unwrap();
        match mode {
            0 => {
                fs::remove_file(&e.rs.ledger).unwrap();
            }
            1 => ledger.live_credentials = None,
            2 => ledger.login_identity = None,
            3 => ledger.account = Some("different-account".into()),
            4 => ledger.live_credentials.as_mut().unwrap().profile = "work".into(),
            5 => ledger.live_credentials.as_mut().unwrap().ino += 1,
            6 => ledger.live_credentials.as_mut().unwrap().dev += 1,
            _ => unreachable!(),
        }
        if mode != 0 {
            e.rs.save_ledger(&ledger).unwrap();
        }
        let body = fs::read(e.live()).unwrap();
        assert!(read(&e, reason::SIGN_IN_ENDED).is_err(), "mode {mode}");
        assert_eq!(fs::read(e.live()).unwrap(), body);
        assert!(e.linked("spare"), "the link stands");
    }
}

#[test]
fn replacement_live_inode_cannot_supply_its_own_provenance() {
    let e = installed();
    fs::rename(e.live(), e.home.join("retained-original")).unwrap();
    private(&e.live(), "{}");
    let error = read(&e, reason::SIGN_IN_ENDED).err().unwrap();
    assert!(error.to_string().contains("inode differs"));
    assert!(e.home.join("retained-original").exists());
    assert_eq!(fs::read_to_string(e.live()).unwrap(), "{}");
}

#[test]
fn successful_token_refresh_does_not_rewrite_last_swap_proof() {
    use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
    use crate::commands::profile::usage_direct::{self, Ctx, Endpoints, Request};
    use crate::test_support::virtual_clock::VirtualClock;
    use std::os::unix::fs::MetadataExt;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::time::Duration;

    let e = installed();
    let ledger = fs::read(&e.rs.ledger).unwrap();
    let original_inode = fs::symlink_metadata(e.live()).unwrap().ino();
    let mut login: serde_json::Value =
        serde_json::from_slice(&fs::read(e.live()).unwrap()).unwrap();
    login["claudeAiOauth"]["expiresAt"] = 1.into();
    login["claudeAiOauth"]["refreshToken"] = "FAKE-REFRESH-3808".into();
    private(&e.live(), &login.to_string());
    let fake = FakeHttp::scripted(|seen, _| {
        assert_eq!(seen.method, "POST");
        assert_eq!(seen.path, "/v1/oauth/token");
        Reply::json(
            200,
            &serde_json::json!({
                "access_token": "FAKE-ACCESS-3808-RENEWED",
                "refresh_token": "FAKE-REFRESH-3808-RENEWED",
                "expires_in": 28800
            }),
        )
    });
    let (endpoints, warnings) =
        Endpoints::resolve(Some(fake.base().as_ref()), Some(fake.token_url().as_ref()));
    assert!(warnings.is_empty());
    let clock = VirtualClock::new();
    let counter = AtomicUsize::new(0);
    let cancel = AtomicBool::new(false);
    let dir = e.home.join(".claude");
    let journals = [e.rs.journal.clone()];
    let request = Request {
        creds_dir: &dir,
        journals: &journals,
        allow_refresh: true,
        cancel: &cancel,
        timeout: Duration::from_secs(10),
        now_ms: 2000,
    };
    let ctx = Ctx::new(&clock, &counter, Duration::from_secs(120)).with_transport(&fake);
    assert_eq!(
        usage_direct::refresh_expired_noted(&endpoints, &request, &ctx).map_err(|r| r.why),
        Ok(true)
    );
    assert_eq!(fake.seen().len(), 1);
    assert_ne!(
        fs::symlink_metadata(e.live()).unwrap().ino(),
        original_inode
    );
    let refreshed = fs::read(e.live()).unwrap();
    assert_eq!(fs::read(&e.rs.ledger).unwrap(), ledger);
    assert!(
        read(&e, reason::SIGN_IN_ENDED)
            .err()
            .unwrap()
            .to_string()
            .contains("inode differs")
    );
    assert_eq!(fs::read(e.live()).unwrap(), refreshed);
    assert_eq!(fs::read(&e.rs.ledger).unwrap(), ledger);
    assert!(e.linked("spare"), "the link stands");
}

#[test]
fn occupied_or_symlink_preservation_destination_refuses_and_keeps_both_files() {
    for symlink in [false, true] {
        let e = installed();
        e.unlink("spare");
        if symlink {
            std::os::unix::fs::symlink(e.home.join("absent"), e.slot("spare")).unwrap();
        } else {
            private(&e.slot("spare"), "preserved-login");
        }
        let body = fs::read(e.live()).unwrap();
        assert!(read(&e, reason::SIGN_IN_ENDED).is_err());
        assert_eq!(fs::read(e.live()).unwrap(), body);
        assert!(fs::symlink_metadata(e.slot("spare")).is_ok());
    }
}

#[test]
fn conflicting_expected_owner_or_other_profile_claim_refuses() {
    for other in [false, true] {
        let e = installed();
        let ledger = e.rs.load_ledger().unwrap().unwrap();
        let account = ledger.login_identity.as_ref().unwrap().account().unwrap();
        if other {
            e.store.add(&n("duplicate")).unwrap();
            expected::save(e.store.root(), &n("duplicate"), &account, false);
        } else {
            let wrong = tests_fixture_identity::read(&e.root.join("work")).unwrap();
            expected::save(e.store.root(), &n("spare"), &wrong, false);
        }
        assert!(read(&e, reason::SIGN_IN_ENDED).is_err());
        assert!(e.linked("spare"), "the link stands");
    }
}

#[test]
fn unsafe_live_file_is_never_accepted() {
    for mode in 0..3 {
        let e = installed();
        match mode {
            0 => fs::hard_link(e.live(), e.home.join("extra-link")).unwrap(),
            1 => fs::set_permissions(e.live(), fs::Permissions::from_mode(0o666)).unwrap(),
            2 => {
                let held = e.home.join("held");
                fs::rename(e.live(), &held).unwrap();
                std::os::unix::fs::symlink(held, e.live()).unwrap();
            }
            _ => unreachable!(),
        }
        assert!(read(&e, reason::SIGN_IN_ENDED).is_err());
    }
}

#[test]
fn ownership_and_file_races_invalidate_the_retained_authorization() {
    for mode in 0..5 {
        let e = installed();
        let proof = read(&e, reason::SIGN_IN_ENDED).unwrap();
        match mode {
            0 => private(&e.live(), "{}"),
            1 => {
                e.store.add(&n("new-profile")).unwrap();
            }
            2 => private(&e.slot("spare"), "occupied"),
            3 => {
                let mut ledger = e.rs.load_ledger().unwrap().unwrap();
                ledger.live_credentials = None;
                e.rs.save_ledger(&ledger).unwrap();
            }
            4 => _ = expected::save(e.store.root(), &n("spare"), &proof.account, false),
            _ => unreachable!(),
        }
        assert!(!proof.current(&e.store, &e.rs), "race {mode}");
    }
}

#[test]
fn replacement_during_failed_identity_read_is_not_recovered() {
    let e = installed();
    let budget = Budget::new();
    let reader = |_: &Path| -> Result<Account, &'static str> {
        fs::rename(e.live(), e.home.join("held")).unwrap();
        private(&e.live(), "{}");
        Err(reason::SIGN_IN_ENDED)
    };
    assert!(
        Ended::read(
            &e.store,
            &e.rs,
            &e.home,
            Reader {
                read: &reader,
                budget: &budget
            }
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(e.live()).unwrap(), "{}");
    assert!(e.home.join("held").exists());
}
