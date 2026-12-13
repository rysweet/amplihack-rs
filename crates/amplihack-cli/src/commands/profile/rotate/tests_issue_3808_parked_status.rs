//! Parked identity failures are retained only for the file actually read.
use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::identify::Account;
use super::super::needs_sign_in::{Login, blocked};
use super::super::pin;
use super::super::tests_revalidate_cause::ctx_with;
use super::super::tests_swap::{env, ino, n, private};
use super::tests_fixture_identity;
use super::tests_issue_3808_status::{assert_ended, rows, status};
use crate::commands::profile::auto_switch::kit::{CREDS, Liveness};
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::profile::usage_direct::reason;
use std::cell::Cell;
use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

thread_local! {
    static CAUSE: Cell<Option<&'static str>> = const { Cell::new(None) };
    static REPLACE: Cell<bool> = const { Cell::new(false) };
    static SNAPSHOT_STARTED: Cell<bool> = const { Cell::new(false) };
}

fn identity(dir: &Path) -> Result<Account, &'static str> {
    if dir.ends_with("spare") {
        if SNAPSHOT_STARTED.with(Cell::get) && REPLACE.with(|v| v.replace(false)) {
            let path = dir.join(CREDS);
            let bytes = fs::read(&path).unwrap();
            fs::rename(&path, dir.join("retained-fixture")).unwrap();
            private(&path, std::str::from_utf8(&bytes).unwrap());
        }
        if let Some(cause) = CAUSE.with(Cell::get) {
            return Err(cause);
        }
    }
    tests_fixture_identity::read(dir)
}

#[test]
fn issue_3808_parked_nonrenewable_identity_is_ended_in_usage_and_status() {
    for mode in [Mode::Watch, Mode::OneShot] {
        let e = env();
        let mut ctx = ctx_with(&e, |_, _| panic!("held cycle must not measure usage"));
        ctx.identity = identity;
        ctx.sign_in_claude = Claude::CacheOnly;
        CAUSE.with(|v| v.set(Some(reason::SIGN_IN_ENDED)));
        REPLACE.with(|v| v.set(false));
        SNAPSHOT_STARTED.with(|v| v.set(false));
        pin::write(&e.rs, &n("work")).unwrap();
        let original = e.rs.load_ledger().unwrap().unwrap();
        let bytes = fs::read(e.slot("spare")).unwrap();
        let file = Login::at(&e.root.join("spare")).unwrap();
        for _ in 0..2 {
            assert_eq!(run_cycle(&mut ctx, mode).unwrap(), CycleOutcome::Held);
            let ledger = e.rs.load_ledger().unwrap().unwrap();
            assert!(blocked(&ledger, "spare", &e.root.join("spare")));
            assert_eq!(ledger.live, original.live);
            assert_eq!(ledger.live_credentials, original.live_credentials);
            assert_eq!(ledger.login_identity, original.login_identity);
            assert_eq!(ledger.ended_observation, None);
            assert_eq!(fs::read(e.slot("spare")).unwrap(), bytes);
            assert_eq!(Login::at(&e.root.join("spare")), Some(file.clone()));
            assert_ended(&rows(&e, &Claude::CacheOnly), "spare");
            assert!(status(&e).contains("spare unknown (sign-in ended)"));
        }
        // A new login cannot inherit the old file's sign-in state.
        fs::rename(e.slot("spare"), e.root.join("retained-fixture")).unwrap();
        private(&e.slot("spare"), std::str::from_utf8(&bytes).unwrap());
        assert_ne!(ino(&e.slot("spare")), file.ino);
        CAUSE.with(|v| v.set(None));
        assert_eq!(run_cycle(&mut ctx, mode).unwrap(), CycleOutcome::Held);
        assert!(!rows(&e, &Claude::CacheOnly)[1].sign_in_ended);
        assert!(!status(&e).contains("sign-in ended"));
    }
}

#[test]
fn issue_3808_parked_failure_cannot_mark_replacement_or_inconclusive_identity() {
    for (cause, replace) in [
        (reason::SIGN_IN_ENDED, true),
        (reason::HTTP_401, false),
        (reason::TIMEOUT, false),
        (reason::TRANSPORT, false),
    ] {
        let e = env();
        let mut ctx = ctx_with(&e, |_, _| panic!("held cycle must not measure usage"));
        ctx.identity = identity;
        ctx.sign_in_claude = Claude::CacheOnly;
        CAUSE.with(|v| v.set(Some(cause)));
        REPLACE.with(|v| v.set(replace));
        SNAPSHOT_STARTED.with(|v| v.set(false));
        // Hand-change detection reads identities before the snapshot. Arm the
        // replacement at its process scan, immediately before candidate reads,
        // so the refusal concerns the file captured by the parked-file guard.
        ctx.scan = |_| {
            SNAPSHOT_STARTED.with(|v| v.set(true));
            Liveness::Known(BTreeSet::new())
        };
        pin::write(&e.rs, &n("work")).unwrap();
        assert_eq!(
            run_cycle(&mut ctx, Mode::Watch).unwrap(),
            CycleOutcome::Held
        );
        assert!(
            e.rs.load_ledger()
                .unwrap()
                .unwrap()
                .needs_sign_in
                .is_empty(),
            "cause {cause}, replacement {replace}"
        );
        assert!(!rows(&e, &Claude::CacheOnly)[1].sign_in_ended);
        assert!(!status(&e).contains("sign-in ended"));
    }
}
