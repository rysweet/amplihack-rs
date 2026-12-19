//! Real explicit switches with isolated homes, synthetic logins and no network.
use super::*;
use crate::commands::profile::auto_switch::kit::{CREDS, FakeExchange, Liveness, State};
use crate::commands::profile::rotate::TuneFlags;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::settings;
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_swap::{Env, env, ino, login, n, private};
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::profile::usage_direct::reason;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;

thread_local! {
    static DEAD: Cell<u64> = const { Cell::new(0) };
    static CAUSE: Cell<&'static str> = const { Cell::new(reason::SIGN_IN_ENDED) };
}

fn identity(dir: &Path) -> Result<Account, &'static str> {
    if fs::symlink_metadata(dir.join(CREDS)).is_ok_and(|m| {
        use std::os::unix::fs::MetadataExt;
        m.ino() == DEAD.with(Cell::get)
    }) {
        Err(CAUSE.with(Cell::get))
    } else {
        tests_fixture_identity::read(dir)
    }
}

fn setup() -> Env {
    let e = env();
    e.swap().unwrap(); // A completed swap, not a manufactured recovery proof.
    DEAD.with(|c| c.set(ino(&e.live())));
    CAUSE.with(|c| c.set(reason::SIGN_IN_ENDED));
    e
}

fn context(e: &Env) -> Ctx {
    let s = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.identity = identity;
    ctx.scan = |_| Liveness::Known(BTreeSet::new());
    ctx.exchange = FakeExchange::working();
    ctx.sign_in_claude = Claude::CacheOnly;
    ctx
}

#[test]
fn explicit_switch_preserves_ended_login_and_activates_requested_target() {
    for missing in [false, true] {
        let e = setup();
        if missing {
            private(&e.live(), "{}");
            CAUSE.with(|c| c.set(reason::HTTP_401));
        }
        let dead = fs::read(e.live()).unwrap();
        let dead_ino = ino(&e.live());
        let result = switch_in(context(&e), &n("work")).unwrap().unwrap();
        assert_eq!(
            result,
            Switched::Moved {
                from: n("spare"),
                to: n("work")
            }
        );
        assert_eq!(ino(&e.live()), e.l);
        assert_eq!(ino(&e.slot("spare")), dead_ino);
        assert_eq!(fs::read(e.slot("spare")).unwrap(), dead);
        assert_eq!(pointer::read(&e.root).unwrap(), Some(n("work")));
        assert!(e.rs.pin.exists());
        let ledger = e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(ledger.live.as_deref(), Some("work"));
        assert!(super::super::needs_sign_in::blocked(
            &ledger,
            "spare",
            &e.root.join("spare")
        ));
        assert!(!e.rs.journal.exists());
    }
}

#[test]
fn explicit_switch_refuses_unproven_ownership_or_occupied_preservation() {
    for mode in 0..5 {
        let e = setup();
        let mut ledger = e.rs.load_ledger().unwrap().unwrap();
        match mode {
            0 => ledger.live_credentials = None,
            1 => ledger.live_credentials.as_mut().unwrap().ino += 1,
            2 => ledger.account = Some("conflicting-owner".into()),
            3 => private(&e.slot("spare"), "retained-login"),
            4 => {
                // Keep the original inode allocated so the replacement cannot reuse it.
                fs::rename(e.live(), e.home.join("retained-original-login")).unwrap();
                login(&e.live());
                assert_ne!(
                    ino(&e.live()),
                    ledger.live_credentials.as_ref().unwrap().ino,
                    "replacement fixture reused the recorded inode"
                );
                DEAD.with(|c| c.set(ino(&e.live())));
            }
            _ => unreachable!(),
        }
        e.rs.save_ledger(&ledger).unwrap();
        let dead = fs::read(e.live()).unwrap();
        let incoming = fs::read(e.slot("work")).unwrap();
        let error = switch_in(context(&e), &n("work")).unwrap_err();
        assert!(
            error.to_string().contains("ended login recovery"),
            "{mode}: {error}"
        );
        assert_eq!(fs::read(e.live()).unwrap(), dead);
        assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
        let mut observed = e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(
            observed.ended_observation,
            super::super::needs_sign_in::Login::at(&e.home.join(".claude"))
        );
        observed.ended_observation = None;
        assert_eq!(observed, ledger, "refusal cannot change recovery authority");
        assert_eq!(pointer::read(&e.root).unwrap(), None);
        assert!(!e.rs.pin.exists());
        assert!(!e.rs.journal.exists());
    }
}

#[test]
fn explicit_switch_from_replacement_api_key_needs_no_intervening_cycle() {
    for legacy in 0..4 {
        let e = setup();
        let retained = e.home.join("retained-oauth-login");
        fs::rename(e.live(), &retained).unwrap();
        let retained_bytes = fs::read(&retained).unwrap();
        private(&e.live(), "{}");
        let replacement_ino = ino(&e.live());
        assert_ne!(replacement_ino, ino(&retained));
        let mut ledger = e.rs.load_ledger().unwrap().unwrap();
        if legacy != 0 {
            ledger.live_credentials = None;
            if legacy == 2 {
                ledger.login_identity = None;
            } else if legacy == 3 {
                ledger.account = None;
            }
            e.rs.save_ledger(&ledger).unwrap();
        }
        assert_eq!(
            switch_in(context(&e), &n("work")).unwrap().unwrap(),
            Switched::Moved {
                from: n("spare"),
                to: n("work")
            }
        );
        assert_eq!(ino(&e.live()), e.l);
        assert_eq!(ino(&e.slot("spare")), replacement_ino);
        assert_eq!(fs::read_to_string(e.slot("spare")).unwrap(), "{}");
        assert_eq!(fs::read(&retained).unwrap(), retained_bytes);
        let ledger = e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(ledger.live.as_deref(), Some("work"));
        assert!(ledger.needs_sign_in.is_empty());
        assert!(!e.rs.journal.exists());
    }
}

#[test]
fn explicit_switch_refuses_generic_identity_failures() {
    for cause in [
        reason::HTTP_401,
        reason::HTTP_403,
        reason::TIMEOUT,
        reason::TRANSPORT,
        reason::UNPARSEABLE,
    ] {
        let e = setup();
        CAUSE.with(|c| c.set(cause));
        let before = fs::read(e.live()).unwrap();
        assert!(switch_in(context(&e), &n("work")).is_err(), "{cause}");
        assert_eq!(fs::read(e.live()).unwrap(), before);
        assert!(!e.slot("spare").exists());
        assert!(!e.rs.pin.exists());
    }
}

#[test]
fn switching_to_the_ended_live_login_is_not_success() {
    let e = setup();
    let before = fs::read(e.live()).unwrap();
    let error = switch_in(context(&e), &n("spare")).unwrap_err();
    assert!(error.to_string().contains("sign-in ended"), "{error}");
    assert_eq!(fs::read(e.live()).unwrap(), before);
    assert!(!e.rs.pin.exists());
    assert_eq!(pointer::read(&e.root).unwrap(), None);
}

#[test]
fn preserved_login_is_skipped_until_its_material_is_replaced() {
    let e = setup();
    switch_in(context(&e), &n("work")).unwrap().unwrap();
    DEAD.with(|c| c.set(0)); // Even a successful reader cannot resurrect the dead file.
    let ctx = context(&e);
    let state = State::new(&e.root).unwrap();
    let snap = super::super::observe::snapshot(&ctx, &state).unwrap();
    assert!(
        snap.skips
            .contains(&(n("spare"), super::super::identify::Skip::NeedsSignIn))
    );
    assert!(!snap.candidates.contains(&n("spare")));
    fs::rename(e.slot("spare"), e.root.join("retained-dead-login")).unwrap();
    login(&e.slot("spare"));
    let snap = super::super::observe::snapshot(&ctx, &state).unwrap();
    assert!(snap.candidates.contains(&n("spare")));
    assert!(e.root.join("retained-dead-login").exists());
}

#[test]
fn issue_3808_switch_never_activates_elapsed_targets_even_with_zero_margin() {
    use crate::commands::profile::sign_in_end::{Place, Reader, timeout, utc};
    use crate::commands::profile::tests_sign_in_end::StandIn;

    for margin in [0, 7200] {
        for offset in [-86400, -1, 0] {
            let e = env();
            DEAD.with(|c| c.set(0));
            let mut ctx = context(&e);
            ctx.settings.sign_in_end_margin = margin;
            let stand_in = StandIn::new();
            let end = (ctx.now)() + offset;
            stand_in.answer("spare", &utc(Some(end)));
            let mut reader = Reader::new(&e.store, &e.home, stand_in.claude(), timeout());
            assert_eq!(reader.end(&n("spare"), Place::Parked).end, Some(end));
            reader.save().unwrap();
            let live = (ino(&e.live()), fs::read(e.live()).unwrap());
            let parked = (ino(&e.slot("spare")), fs::read(e.slot("spare")).unwrap());
            let ledger = e.rs.load_ledger().unwrap();
            let error = switch_in(ctx, &n("spare")).unwrap_err();
            assert!(error.to_string().contains("sign-in end"), "{error}");
            assert_eq!((ino(&e.live()), fs::read(e.live()).unwrap()), live);
            assert_eq!(
                (ino(&e.slot("spare")), fs::read(e.slot("spare")).unwrap()),
                parked
            );
            assert_eq!(e.rs.load_ledger().unwrap(), ledger);
            assert!(!e.rs.pin.exists());
            assert_eq!(pointer::read(&e.root).unwrap(), None);
            assert!(!e.rs.journal.exists());
        }
    }
}
