//! File binding and budget contracts with task-owned fake logins only.
use super::{Budget, Reader};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_swap::{env, private};
use std::fs;

#[test]
fn an_exhausted_shared_budget_starts_no_identity_read() {
    let e = env();
    let budget = Budget::new();
    budget.started.set(
        std::time::Instant::now()
            .checked_sub(super::super::cred_identity::identity_budget())
            .expect(
                "host uptime is shorter than the identity budget; \
                 unset AMPLIHACK_TEST_IDENTITY_* or reboot later",
            ),
    );
    let read = |_: &std::path::Path| -> Result<super::Account, &'static str> {
        panic!("identity read started after the shared deadline")
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    assert!(reader.bound(&e.home.join(".claude"), false).is_err());
    e.assert_unchanged();
}

#[test]
fn a_hard_link_or_symlink_never_reaches_the_identity_reader() {
    let e = env();
    let budget = Budget::new();
    let read = |_: &std::path::Path| -> Result<super::Account, &'static str> {
        panic!("unsafe login reached the reader")
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    fs::hard_link(e.live(), e.home.join("fake-link")).unwrap();
    assert!(reader.bound(&e.home.join(".claude"), false).is_err());
    fs::remove_file(e.home.join("fake-link")).unwrap();
    let held = e.home.join("held-fake-login");
    fs::rename(e.live(), &held).unwrap();
    std::os::unix::fs::symlink(&held, e.live()).unwrap();
    assert!(reader.bound(&e.home.join(".claude"), false).is_err());
}

#[test]
fn a_session_rewrite_during_a_read_does_not_invalidate_the_login() {
    let e = env();
    let budget = Budget::new();
    let read = |dir: &std::path::Path| {
        let account = tests_fixture_identity::read(dir)?;
        private(
            &e.home.join(".claude.json"),
            r#"{"oauthAccount":{"accountUuid":"u-stale"}}"#,
        );
        Ok(account)
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let bound = reader.bound(&e.home.join(".claude"), false).unwrap();
    assert_eq!(bound.account().unwrap().key(), "u-work");
    assert!(bound.current());
    assert!(!format!("{bound:?}").contains("u-work"));
}

#[test]
fn issue_3808_failed_identity_for_a_replaced_login_is_discarded() {
    use crate::commands::profile::usage_direct::reason;
    for cause in [
        reason::SIGN_IN_ENDED,
        reason::NO_TOKEN,
        reason::HTTP_401,
        reason::TIMEOUT,
        reason::TRANSPORT,
    ] {
        let e = env();
        let budget = Budget::new();
        let read = |dir: &std::path::Path| -> Result<super::Account, &'static str> {
            fs::rename(e.live(), e.home.join("preserved-fixture")).unwrap();
            private(
                &dir.join(".credentials.json"),
                r#"{"claudeAiOauth":{"accessToken":"fake-replacement"}}"#,
            );
            Err(cause)
        };
        let reader = Reader {
            read: &read,
            budget: &budget,
        };
        assert_eq!(
            reader.oauth(&e.home.join(".claude")),
            Err(super::LOGIN_CHANGED)
        );
    }
}

#[test]
fn issue_3808_only_positive_token_absence_is_conclusive() {
    use crate::commands::profile::usage_direct::reason;
    let cases = [
        ("{}", reason::NO_TOKEN),
        (r#"{"claudeAiOauth":{}}"#, reason::NO_TOKEN),
        (
            r#"{"claudeAiOauth":{"accessToken":null}}"#,
            reason::NO_TOKEN,
        ),
        (r#"{"claudeAiOauth":{"accessToken":""}}"#, reason::NO_TOKEN),
        (r#"{"renamedOAuth":{}}"#, reason::UNREADABLE_CREDS),
        (r#"{"primaryApiKey":"fake-key"}"#, reason::UNREADABLE_CREDS),
        (r#"{"claudeAiOauth":null}"#, reason::UNREADABLE_CREDS),
        (
            r#"{"claudeAiOauth":{"accessToken":42}}"#,
            reason::UNREADABLE_CREDS,
        ),
        ("{", super::LOGIN_UNTRUSTED),
    ];
    let e = env();
    let budget = Budget::new();
    let read = |_: &std::path::Path| -> Result<super::Account, &'static str> {
        panic!("token absence and malformed credentials make no identity request")
    };
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    for (body, cause) in cases {
        private(&e.live(), body);
        assert_eq!(reader.oauth(&e.home.join(".claude")), Err(cause), "{body}");
    }
}

/// Issue #1962 (D1): group write is accepted only for the directory's group, so
/// changing the group after a reading invalidates that reading.
#[test]
fn a_changed_directory_group_invalidates_the_reading() {
    let e = env();
    let dir = e.home.join(".claude");
    let budget = Budget::new();
    let read = tests_fixture_identity::read;
    let reader = Reader {
        read: &read,
        budget: &budget,
    };
    let bound = reader.bound(&dir, false).expect("a private fake login");
    assert!(bound.current());
    // SAFETY: getgroups fills at most the buffer's length.
    let mut groups = [0 as libc::gid_t; 64];
    let count = unsafe { libc::getgroups(64, groups.as_mut_ptr()) };
    let own = std::os::unix::fs::MetadataExt::gid(&fs::metadata(&dir).unwrap());
    let changed = groups[..count.max(0) as usize]
        .iter()
        .filter(|g| **g != own)
        .any(
            |other| match std::os::unix::fs::chown(&dir, None, Some(*other)) {
                Ok(()) => true,
                // A user namespace reports unmapped supplementary groups with
                // its overflow gid. Those gids cannot own a fixture directory.
                Err(e) if e.raw_os_error() == Some(libc::EINVAL) => false,
                Err(e) => panic!("cannot change the fixture directory's group: {e}"),
            },
        );
    if !changed {
        eprintln!("SKIP: this user has no other mapped supplementary group");
        return;
    }
    assert!(!bound.current(), "a new group is a new set of writers");
}
