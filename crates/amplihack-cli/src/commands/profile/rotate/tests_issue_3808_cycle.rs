//! Ownership-proven ended logins use the real cycle, decision and swap.
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::tests_revalidate_cause::{ctx_with, log_of, ok, probes_for};
use super::super::tests_swap::{Env, env, ino, private};
use super::tests_fixture_identity;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::profile::usage_direct::reason;
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

thread_local! {
    static DEAD: Cell<u64> = const { Cell::new(0) };
    static CAUSE: Cell<&'static str> = const { Cell::new(reason::SIGN_IN_ENDED) };
    static TARGET_FULL: Cell<bool> = const { Cell::new(false) };
    static RACE: Cell<bool> = const { Cell::new(false) };
}

fn identity(dir: &Path) -> Result<Account, &'static str> {
    if fs::symlink_metadata(dir.join(CREDS)).is_ok_and(|m| m.ino() == DEAD.with(Cell::get)) {
        Err(CAUSE.with(Cell::get))
    } else {
        tests_fixture_identity::read(dir)
    }
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let target = if TARGET_FULL.with(Cell::get) {
        100.0
    } else {
        10.0
    };
    let probes = probes_for(snap, &[("work", ok(target, target))]);
    let measured = decide_measured(ctx, snap, ok(5.0, 5.0), probes, (ctx.now)())?;
    if RACE.with(Cell::get) {
        let mut ledger = ctx.rs.load_ledger()?.unwrap();
        ledger.live_credentials = None;
        ctx.rs.save_ledger(&ledger)?;
    }
    Ok(measured)
}

fn setup() -> (Env, Ctx) {
    let e = env();
    e.swap().unwrap();
    DEAD.with(|c| c.set(ino(&e.live())));
    CAUSE.with(|c| c.set(reason::SIGN_IN_ENDED));
    TARGET_FULL.with(|c| c.set(false));
    RACE.with(|c| c.set(false));
    let mut ctx = ctx_with(&e, measure);
    ctx.identity = identity;
    ctx.sign_in_claude = Claude::CacheOnly;
    ctx.pause = |_| {};
    (e, ctx)
}

#[test]
fn issue_3808_cycle_recovers_in_the_detecting_watch_or_one_shot_cycle() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for missing in [false, true] {
            let (e, mut ctx) = setup();
            if missing {
                private(&e.live(), "{}");
                CAUSE.with(|c| c.set(reason::HTTP_401));
            }
            let dead = fs::read(e.live()).unwrap();
            let dead_ino = ino(&e.live());
            assert_eq!(
                run_cycle(&mut ctx, mode).unwrap(),
                CycleOutcome::Swapped,
                "{}",
                log_of(&e)
            );
            assert_eq!(ino(&e.live()), e.l);
            assert_eq!(ino(&e.slot("spare")), dead_ino);
            assert_eq!(fs::read(e.slot("spare")).unwrap(), dead);
            let ledger = e.rs.load_ledger().unwrap().unwrap();
            assert_eq!(ledger.live.as_deref(), Some("work"));
            assert!(super::super::needs_sign_in::blocked(
                &ledger,
                "spare",
                &e.root.join("spare")
            ));
            assert!(!e.rs.journal.exists());
            let shown = super::tests_issue_3808_status::rows(&e, &Claude::CacheOnly);
            super::tests_issue_3808_status::assert_ended(&shown, "spare");
            assert!(
                super::tests_issue_3808_status::status(&e)
                    .contains("spare unknown (sign-in ended)")
            );
        }
    }
}

#[test]
fn issue_3808_cycle_preserved_tokenless_login_reports_only_one_missing_transition() {
    use super::super::pin;
    use super::super::tests_swap::n;
    use super::super::token_reports::State;

    let (e, mut ctx) = setup();
    private(&e.live(), r#"{"claudeAiOauth":{}}"#);
    let dead = fs::read(e.live()).unwrap();
    let dead_ino = ino(&e.live());
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    pin::write(&e.rs, &n("work")).unwrap();
    for _ in 0..3 {
        assert_eq!(
            run_cycle(&mut ctx, Mode::Watch).unwrap(),
            CycleOutcome::Held
        );
        assert_eq!(ino(&e.slot("spare")), dead_ino);
        assert_eq!(fs::read(e.slot("spare")).unwrap(), dead);
        let ledger = e.rs.load_ledger().unwrap().unwrap();
        assert!(super::super::needs_sign_in::blocked(
            &ledger,
            "spare",
            &e.root.join("spare")
        ));
        assert_eq!(ledger.live.as_deref(), Some("work"));
    }
    let records: Vec<_> = ctx
        .token_reports
        .records
        .iter()
        .filter(|r| r.profile == n("spare"))
        .map(|r| r.state)
        .collect();
    assert_eq!(records, [State::Missing], "{}", log_of(&e));
    assert_eq!(
        log_of(&e)
            .matches("ALERT: trusted login identity unavailable for profile spare: no oauth token")
            .count(),
        1,
        "{}",
        log_of(&e)
    );
    assert!(!log_of(&e).contains("ALERT: profile spare needs sign-in"));
}

#[test]
fn issue_3808_cycle_without_capacity_reports_no_target_and_preserves_all_files() {
    let (e, mut ctx) = setup();
    TARGET_FULL.with(|c| c.set(true));
    let dead = fs::read(e.live()).unwrap();
    let incoming = fs::read(e.slot("work")).unwrap();
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    assert_eq!(fs::read(e.live()).unwrap(), dead);
    assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
    assert!(e.linked("spare"), "the link stands");
    assert!(!e.rs.journal.exists());
    assert!(
        log_of(&e).contains("no profile has capacity"),
        "{}",
        log_of(&e)
    );
    assert_eq!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .last_cycle
            .unwrap()
            .live_room,
        Some(false)
    );
    assert_eq!(
        e.rs.load_ledger().unwrap().unwrap().live.as_deref(),
        Some("spare")
    );
}

#[test]
fn issue_3808_cycle_refuses_unproven_or_inconclusive_dead_logins() {
    for mode in 0..5 {
        let (e, mut ctx) = setup();
        let mut ledger = e.rs.load_ledger().unwrap().unwrap();
        match mode {
            0 => ledger.live_credentials = None,
            1 => ledger.live_credentials.as_mut().unwrap().ino += 1,
            2 => ledger.account = Some("other-owner".into()),
            3 => {
                e.unlink("spare");
                private(&e.slot("spare"), "retained-login");
            }
            4 => CAUSE.with(|c| c.set(reason::TRANSPORT)),
            _ => unreachable!(),
        }
        e.rs.save_ledger(&ledger).unwrap();
        let dead = fs::read(e.live()).unwrap();
        let incoming = fs::read(e.slot("work")).unwrap();
        assert_eq!(
            run_cycle(&mut ctx, Mode::Watch).unwrap(),
            CycleOutcome::Alerted
        );
        assert_eq!(fs::read(e.live()).unwrap(), dead);
        assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
        assert!(!e.rs.journal.exists());
        let after = e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(after.live_credentials, ledger.live_credentials);
        assert!(after.needs_sign_in.is_empty());
        assert_eq!(after.ended_observation.is_some(), mode != 4);
        let shown = super::tests_issue_3808_status::rows(&e, &Claude::CacheOnly);
        if mode != 4 {
            super::tests_issue_3808_status::assert_ended(&shown, "spare");
            assert!(
                super::tests_issue_3808_status::status(&e)
                    .contains("spare unknown (sign-in ended)")
            );
            // Keep the refused file allocated so a replacement cannot reuse its inode.
            fs::rename(e.live(), e.home.join("retained-ended-fixture")).unwrap();
            private(&e.live(), std::str::from_utf8(&dead).unwrap());
            assert!(!super::tests_issue_3808_status::rows(&e, &Claude::CacheOnly)[1].sign_in_ended);
            assert!(!super::tests_issue_3808_status::status(&e).contains("sign-in ended"));
        } else {
            assert!(!shown[1].sign_in_ended);
            assert!(!super::tests_issue_3808_status::status(&e).contains("sign-in ended"));
        }
    }
}

#[test]
fn issue_3808_cycle_revalidates_ownership_after_measurement() {
    let (e, mut ctx) = setup();
    RACE.with(|c| c.set(true));
    let dead = fs::read(e.live()).unwrap();
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Skipped
    );
    assert_eq!(fs::read(e.live()).unwrap(), dead);
    assert!(e.slot("work").exists());
    assert!(e.linked("spare"), "the link stands");
    assert!(!e.rs.journal.exists());
}

#[test]
fn issue_3808_cycle_signed_out_oauth_cannot_be_reclassified_as_an_api_key() {
    let (e, mut ctx) = setup();
    e.store
        .add(&super::super::tests_swap::n("api-key"))
        .unwrap();
    private(&e.slot("api-key"), "{}");
    private(&e.live(), "{}");
    let dead_ino = ino(&e.live());
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log_of(&e)
    );
    assert_eq!(ino(&e.slot("spare")), dead_ino);
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    assert!(super::super::needs_sign_in::blocked(
        &ledger,
        "spare",
        &e.root.join("spare")
    ));
    assert_eq!(ledger.live.as_deref(), Some("work"));
    assert_eq!(fs::read_to_string(e.slot("api-key")).unwrap(), "{}");
}

#[test]
fn issue_3808_cycle_replacement_api_key_and_legacy_ledgers_converge_to_platform() {
    use super::super::pin;
    use super::super::tests_swap::n;

    for mode in [Mode::Watch, Mode::OneShot] {
        for legacy in 0..4 {
            let (e, mut ctx) = setup();
            e.store.add(&n("api-key")).unwrap();
            private(&e.slot("api-key"), "{}");
            // Preserve the installed file so the replacement cannot reuse its inode.
            let retained = e.home.join("retained-oauth-login");
            fs::rename(e.live(), &retained).unwrap();
            private(&e.live(), "{}");
            let replacement_ino = ino(&e.live());
            assert_ne!(replacement_ino, ino(&retained));
            let mut ledger = e.rs.load_ledger().unwrap().unwrap();
            if legacy != 0 {
                ledger.live_credentials = None;
                if legacy == 2 {
                    ledger.login_identity = None; // Legacy account-only ownership.
                } else if legacy == 3 {
                    ledger.account = None; // Identity-only ownership.
                }
                e.rs.save_ledger(&ledger).unwrap();
            }
            let retained_bytes = fs::read(&retained).unwrap();
            let incoming = fs::read(e.slot("work")).unwrap();
            // Existing kind detection assigns the login without OAuth to
            // the ledger's current profile, even with another API-key profile.
            pin::write(&e.rs, &n("spare")).unwrap();
            for _ in 0..2 {
                assert_eq!(run_cycle(&mut ctx, mode).unwrap(), CycleOutcome::Held);
                let ledger = e.rs.load_ledger().unwrap().unwrap();
                assert_eq!(ledger.live.as_deref(), Some("spare"));
                assert_eq!(ledger.live_kind.as_deref(), Some("platform"));
                assert!(ledger.account.is_none());
                assert!(ledger.login_identity.is_none());
                assert!(ledger.live_credentials.is_none());
                assert!(ledger.needs_sign_in.is_empty());
                assert_eq!(ino(&e.live()), replacement_ino);
                assert_eq!(fs::read_to_string(e.live()).unwrap(), "{}");
                assert_eq!(fs::read(&retained).unwrap(), retained_bytes);
                assert_eq!(fs::read(e.slot("work")).unwrap(), incoming);
                assert!(e.linked("spare"), "the link stands");
                assert!(!e.rs.journal.exists());
                assert!(
                    !log_of(&e).contains("ended login recovery"),
                    "{}",
                    log_of(&e)
                );
            }
        }
    }
}
