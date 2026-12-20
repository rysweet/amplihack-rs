//! Ended-login swaps use only synthetic credentials and private state.
use super::*;
use crate::commands::profile::auto_switch::kit::HostExchange;
use crate::commands::profile::rotate::login_identity::Budget;
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_swap::{Env, env, ino, n, private};
use crate::commands::profile::usage_direct::reason;

fn installed() -> Env {
    let e = env();
    e.swap().unwrap();
    e
}

fn ended_swap(e: &Env, cause: &'static str) -> Result<ProfileName, ProfileError> {
    let dead = ino(&e.live());
    let budget = Budget::new();
    let read = |dir: &Path| {
        if ino(&dir.join(CREDS)) == dead {
            Err(cause)
        } else {
            tests_fixture_identity::read(dir)
        }
    };
    swap_with(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("spare")),
        &n("work"),
        1_760_000_100,
        Reader {
            read: &read,
            budget: &budget,
        },
        None,
        Mover::Hand,
        &HostExchange,
    )
}

#[test]
fn missing_token_and_nonrenewable_logins_are_renamed_and_marked() {
    for missing in [false, true] {
        let e = installed();
        if missing {
            private(&e.live(), "{}");
        }
        let dead = fs::read(e.live()).unwrap();
        let dead_ino = ino(&e.live());
        // A missing token is local evidence, even if an identity request
        // would have returned only a generic auth error.
        let cause = if missing {
            reason::HTTP_401
        } else {
            reason::SIGN_IN_ENDED
        };
        assert_eq!(ended_swap(&e, cause).unwrap(), n("spare"));
        assert_eq!(ino(&e.slot("spare")), dead_ino);
        assert_eq!(fs::read(e.slot("spare")).unwrap(), dead);
        assert_eq!(ino(&e.live()), e.l);
        assert!(e.linked("work"), "the incoming folder holds the link");
        assert!(!e.rs.journal.exists());
        let l = e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.live.as_deref(), Some("work"));
        assert!(super::super::needs_sign_in::blocked(
            &l,
            "spare",
            &e.root.join("spare")
        ));
        assert_eq!(l.live_credentials.unwrap().ino, e.l);
    }
}

#[test]
fn missing_tokens_without_swap_provenance_cannot_be_treated_as_an_api_key() {
    for mode in 0..3 {
        let e = installed();
        private(&e.live(), r#"{"claudeAiOauth":{}}"#);
        let dead = (ino(&e.live()), fs::read(e.live()).unwrap());
        let mut l = e.rs.load_ledger().unwrap().unwrap();
        l.live_credentials = None;
        if mode == 1 {
            l.login_identity = None; // Older ledger with only its account key.
        } else if mode == 2 {
            l.account = None; // Identity alone still records an OAuth owner.
        }
        e.rs.save_ledger(&l).unwrap();
        let incoming = fs::read(e.slot("work")).unwrap();
        let error = ended_swap(&e, reason::HTTP_401).unwrap_err();
        assert!(error.to_string().contains("last swap"), "{error}");
        assert_eq!((ino(&e.live()), fs::read(e.live()).unwrap()), dead);
        assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
        assert!(e.linked("spare"), "the link stands");
        assert!(!e.rs.journal.exists());
        assert_eq!(e.rs.load_ledger().unwrap().unwrap(), l);
    }
}

#[test]
fn ownership_race_during_incoming_read_refuses_before_any_movement() {
    let e = installed();
    let dead = ino(&e.live());
    let before = fs::read(e.live()).unwrap();
    let incoming = fs::read(e.slot("work")).unwrap();
    let budget = Budget::new();
    let read = |dir: &Path| {
        if ino(&dir.join(CREDS)) == dead {
            return Err(reason::SIGN_IN_ENDED);
        }
        if e.home.join(".claude/.oauth_refresh.lock").exists() {
            let mut l = e.rs.load_ledger().unwrap().unwrap();
            l.live_credentials = None;
            e.rs.save_ledger(&l).unwrap();
        }
        tests_fixture_identity::read(dir)
    };
    assert!(
        swap_with(
            &e.store,
            &e.rs,
            &e.home,
            Source::Profile(n("spare")),
            &n("work"),
            1_760_000_100,
            Reader {
                read: &read,
                budget: &budget
            },
            None,
            Mover::Hand,
            &HostExchange,
        )
        .is_err()
    );
    assert_eq!(fs::read(e.live()).unwrap(), before);
    assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
    assert!(e.linked("spare"), "the link stands");
    assert!(!e.rs.journal.exists());
    assert!(!e.home.join(".claude/.oauth_refresh.lock").exists());
    assert!(!e.root.join("work/.oauth_refresh.lock").exists());
}

#[test]
fn a_preserved_login_stays_ineligible_even_if_its_identity_answers_again() {
    let e = installed();
    ended_swap(&e, reason::SIGN_IN_ENDED).unwrap();
    let before = fs::read(e.slot("spare")).unwrap();
    let error = e.swap().unwrap_err();
    assert!(error.to_string().contains("needs sign-in"), "{error}");
    assert_eq!(ino(&e.live()), e.l);
    assert_eq!(fs::read(e.slot("spare")).unwrap(), before);
    assert!(!e.rs.journal.exists());
    // Replacing the material supersedes the marker and still needs the
    // usual successful incoming identity. Preserve the original fixture.
    fs::rename(e.slot("spare"), e.root.join("old-dead-login")).unwrap();
    private(&e.slot("spare"), std::str::from_utf8(&before).unwrap());
    e.swap().unwrap();
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert!(!l.needs_sign_in.contains_key("spare"));
    assert!(e.root.join("old-dead-login").exists());
}

#[test]
fn ownership_and_destination_failures_move_nothing() {
    for mode in 0..5 {
        let e = installed();
        let mut l = e.rs.load_ledger().unwrap().unwrap();
        match mode {
            0 => l.live_credentials = None,
            1 => l.live_credentials.as_mut().unwrap().ino += 1,
            2 => l.account = Some("different-owner".into()),
            3 => {
                e.unlink("spare");
                private(&e.slot("spare"), "retained-other-login");
            }
            4 => {
                e.unlink("spare");
                std::os::unix::fs::symlink(e.root.join("absent"), e.slot("spare")).unwrap();
            }
            _ => unreachable!(),
        }
        e.rs.save_ledger(&l).unwrap();
        let dead = fs::read(e.live()).unwrap();
        let incoming = fs::read(e.slot("work")).unwrap();
        assert!(ended_swap(&e, reason::SIGN_IN_ENDED).is_err(), "{mode}");
        assert_eq!(fs::read(e.live()).unwrap(), dead);
        assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
        assert!(!e.rs.journal.exists());
        assert_eq!(e.rs.load_ledger().unwrap().unwrap(), l);
    }
}

#[test]
fn generic_identity_failures_never_take_the_ended_login_path() {
    for cause in [
        reason::HTTP_401,
        reason::HTTP_403,
        reason::TRANSPORT,
        reason::TIMEOUT,
        reason::UNPARSEABLE,
        reason::EXPIRED,
    ] {
        let e = installed();
        let before = fs::read(e.live()).unwrap();
        assert!(ended_swap(&e, cause).is_err(), "{cause}");
        assert_eq!(fs::read(e.live()).unwrap(), before);
        assert!(e.linked("spare"), "the link stands");
        assert!(!e.rs.journal.exists());
    }
}

#[test]
fn every_interrupted_ended_swap_placement_finishes_the_original_rename() {
    for phase in [Phase::J0, Phase::S1, Phase::S2, Phase::S3, Phase::S4] {
        let e = installed();
        // A journal of the exchange, from a build before the link.
        e.unlink("spare");
        let dead = fs::read(e.live()).unwrap();
        let dead_ino = ino(&e.live());
        let marker = super::super::needs_sign_in::Login::at(&e.home.join(".claude")).unwrap();
        let mut j = e.journal(phase);
        std::mem::swap(&mut j.from, &mut j.to);
        std::mem::swap(&mut j.live_ino, &mut j.target_ino);
        let identity = j.identity.as_mut().unwrap();
        std::mem::swap(&mut identity.outgoing, &mut identity.incoming);
        j.ended_login = Some(marker);
        e.rs.save_journal(&j).unwrap();
        let aside = e.root.join("aside");
        fs::rename(e.live(), &aside).unwrap();
        fs::rename(e.slot("work"), e.live()).unwrap();
        fs::rename(&aside, e.slot("work")).unwrap();
        if matches!(phase, Phase::S2 | Phase::S3 | Phase::S4) {
            fs::rename(e.slot("work"), e.slot("spare")).unwrap();
        }
        assert!(
            matches!(e.recover().unwrap(), RecoverOutcome::RolledForward { .. }),
            "{phase:?}"
        );
        assert_eq!(ino(&e.slot("spare")), dead_ino);
        assert_eq!(fs::read(e.slot("spare")).unwrap(), dead);
        assert_eq!(ino(&e.live()), e.l);
        let l = e.rs.load_ledger().unwrap().unwrap();
        assert!(super::super::needs_sign_in::blocked(
            &l,
            "spare",
            &e.root.join("spare")
        ));
        assert!(!e.rs.journal.exists());
    }
}

/// Issue #3945: a third profile, `third`, with its own login. When
/// `expired`, its token is past `expiresAt`, and its record is kept.
fn with_third(e: &Env, expired: bool) -> std::path::PathBuf {
    e.store.add(&n("third")).unwrap();
    let path = e.slot("third");
    super::super::tests_swap::login(&path);
    let account = tests_fixture_identity::read(&e.root.join("third")).unwrap();
    crate::commands::profile::expected::save(e.store.root(), &n("third"), &account, false);
    if expired {
        let mut v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        v["claudeAiOauth"]["expiresAt"] = (chrono::Utc::now().timestamp_millis() - 60_000).into();
        private(&path, &v.to_string());
    }
    e.root.join("third")
}

/// Issue #3945: no login in these cases is refreshed.
fn no_refresh(_: &Path, _: &Path) -> Result<bool, crate::commands::profile::usage_direct::Refused> {
    panic!("a recorded or unexpired login was refreshed")
}

/// Issue #3945: [`ended_swap`] with the cycle's refresh set and a reader
/// that refuses `third` with `third_cause`, or as expired when it is.
fn ended_swap_scanning(
    e: &Env,
    third: &Path,
    third_cause: Option<&'static str>,
) -> Result<ProfileName, ProfileError> {
    let dead = ino(&e.live());
    let budget = Budget::new();
    budget.set_refresh(&e.root, no_refresh);
    let read = |dir: &Path| {
        if ino(&dir.join(CREDS)) == dead {
            return Err(reason::SIGN_IN_ENDED);
        }
        if dir == third {
            if let Some(cause) = third_cause {
                return Err(cause);
            }
            if crate::commands::profile::usage_direct::expired(
                dir,
                chrono::Utc::now().timestamp_millis(),
            ) {
                return Err(reason::EXPIRED);
            }
        }
        tests_fixture_identity::read(dir)
    };
    swap_with(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("spare")),
        &n("work"),
        1_760_000_100,
        Reader {
            read: &read,
            budget: &budget,
        },
        None,
        Mover::Hand,
        &HostExchange,
    )
}

#[test]
fn ended_live_login_swap_goes_ahead_past_an_expired_recorded_profile() {
    let e = installed();
    let third = with_third(&e, true);
    let dead_ino = ino(&e.live());
    let result = ended_swap_scanning(&e, &third, None);
    assert_eq!(result.unwrap(), n("spare"));
    assert_eq!(ino(&e.slot("spare")), dead_ino);
    assert_eq!(ino(&e.live()), e.l);
}

#[test]
fn ended_live_login_scan_that_fails_names_the_profile() {
    let e = installed();
    let third = with_third(&e, false);
    let dead = fs::read(e.live()).unwrap();
    let error = ended_swap_scanning(&e, &third, Some(reason::TRANSPORT)).unwrap_err();
    assert!(error.to_string().contains("third"), "{error}");
    assert_eq!(fs::read(e.live()).unwrap(), dead);
    assert!(e.linked("spare"), "the link stands");
    assert!(!e.rs.journal.exists());
}
