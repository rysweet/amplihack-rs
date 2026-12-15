//! Record-only hand-change recovery through actual cycles. All credentials,
//! ownership records, HOME, process scans and state belong to the fixture.
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::identify::LiveId;
use super::super::login_identity::Identity;
use super::super::needs_sign_in::{Login, blocked};
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::tests_handfix::{C, Fx, GAP, L, M, T, a_c, a_l, a_m, by_path, fx};
use super::super::tests_handfix_cycle::ctx;
use super::super::tests_revalidate_cause::ok;
use super::super::tests_swap::{ino_at, n, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::expected;
use crate::commands::profile::sign_in_end::Claude;
use crate::commands::profile::usage_direct::reason;
use std::cell::Cell;
use std::fs;
use std::os::unix::fs::PermissionsExt;

thread_local! {
    static NOW: Cell<i64> = const { Cell::new(T) };
}

fn now() -> i64 {
    NOW.with(Cell::get)
}

fn stay(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(snap.live, LiveId::Known(n(M)));
    decide_measured(ctx, snap, ok(10.0, 10.0), Vec::new(), now())
}

fn setup() -> (Fx, Ctx) {
    let f = fx(false, true);
    expected::save(&f.root, &n(L), &a_l(), false);
    expected::save(&f.root, &n(M), &a_m(), false);
    expected::save(&f.root, &n(C), &a_c(), false);
    private(&f.slot(L), "{}");
    let mut ledger = f.ledger();
    ledger.account = Some(a_l().key().to_string());
    ledger.login_identity = Some(Identity::new(&a_l()));
    ledger
        .needs_sign_in
        .insert(L.to_string(), Login::at(&f.root.join(L)).unwrap());
    f.rs.save_ledger(&ledger).unwrap();
    f.answer(C, Err(reason::UNREADABLE_CREDS));
    fs::set_permissions(f.slot(C), fs::Permissions::from_mode(0o0)).unwrap();
    let mut c = ctx(&f, stay);
    c.now = now;
    c.pause = |_| {};
    c.sign_in_claude = Claude::CacheOnly;
    NOW.with(|t| t.set(T));
    (f, c)
}

fn first_cycle(f: &Fx, c: &mut Ctx) {
    assert_eq!(run_cycle(c, Mode::Watch).unwrap(), CycleOutcome::Alerted);
    let ledger = f.ledger();
    assert_eq!(ledger.live.as_deref(), Some(L));
    let suspect = ledger.hand_suspect.unwrap();
    assert_eq!(suspect.profile, M);
    assert_eq!(suspect.first_seen, T);
}

#[test]
fn issue_3808_handfix_two_cycles_record_empty_slot_owner_without_moving_any_login() {
    let (f, mut c) = setup();
    let live = (ino_at(&f.live()), fs::read(f.live()).unwrap());
    let ended = (ino_at(&f.slot(L)), fs::read(f.slot(L)).unwrap());
    let other = ino_at(&f.slot(C));
    first_cycle(&f, &mut c);
    NOW.with(|t| t.set(T + GAP));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Stayed
    );
    let ledger = f.ledger();
    assert_eq!(ledger.live.as_deref(), Some(M));
    assert!(ledger.login_identity.unwrap().names(&a_m()));
    assert!(
        ledger.live_credentials.is_none(),
        "hand change is not swap proof"
    );
    assert!(ledger.hand_suspect.is_none());
    assert!(blocked(&f.ledger(), L, &f.root.join(L)));
    assert_eq!((ino_at(&f.live()), fs::read(f.live()).unwrap()), live);
    assert_eq!((ino_at(&f.slot(L)), fs::read(f.slot(L)).unwrap()), ended);
    assert_eq!(ino_at(&f.slot(C)), other);
    assert!(!f.slot(M).exists());
    assert!(!f.rejected().exists());
    assert!(!f.rs.journal.exists());
}

#[test]
fn issue_3808_handfix_waits_full_interval_and_marks_retained_tokenless_owner() {
    let (f, mut c) = setup();
    let mut ledger = f.ledger();
    ledger.needs_sign_in.clear();
    f.rs.save_ledger(&ledger).unwrap();
    first_cycle(&f, &mut c);
    NOW.with(|t| t.set(T + GAP - 1));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    assert_eq!(f.ledger().live.as_deref(), Some(L));
    NOW.with(|t| t.set(T + GAP));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Stayed
    );
    assert!(blocked(&f.ledger(), L, &f.root.join(L)));
}

#[test]
fn issue_3808_handfix_refuses_duplicate_unknown_or_occupied_record_only_slot() {
    for condition in 0..4 {
        let (f, mut c) = setup();
        match condition {
            0 => _ = expected::save(&f.root, &n(C), &a_m(), false),
            1 => expected::forget(&f.root, &n(C)),
            2 => private(&f.slot(M), "{}"),
            3 => std::os::unix::fs::symlink(f.slot(L), f.slot(M)).unwrap(),
            _ => unreachable!(),
        }
        let before = (ino_at(&f.live()), ino_at(&f.slot(L)), ino_at(&f.slot(M)));
        for t in [T, T + GAP] {
            NOW.with(|now| now.set(t));
            assert_eq!(
                run_cycle(&mut c, Mode::Watch).unwrap(),
                CycleOutcome::Alerted
            );
            assert_eq!(f.ledger().live.as_deref(), Some(L));
        }
        assert_eq!(
            (ino_at(&f.live()), ino_at(&f.slot(L)), ino_at(&f.slot(M))),
            before
        );
        assert!(!f.rejected().exists());
    }
}

#[test]
fn issue_3808_handfix_revalidates_ownership_and_slot_during_confirmation() {
    use super::super::handfix::{Step, step_with};
    use super::super::log::Sink;
    use super::super::tests_handfix::seam;
    use std::path::Path;

    for race in 0..3 {
        let (f, mut c) = setup();
        first_cycle(&f, &mut c);
        let calls = Cell::new(0);
        let read = |dir: &Path| {
            let account = by_path(dir);
            if dir == f.home.join(".claude") {
                calls.set(calls.get() + 1);
                if calls.get() == 2 {
                    match race {
                        0 => _ = expected::save(&f.root, &n(C), &a_m(), false),
                        1 => private(&f.slot(M), "{}"),
                        2 => {
                            fs::rename(f.live(), f.home.join("retained-live")).unwrap();
                            private(&f.live(), "{}");
                        }
                        _ => unreachable!(),
                    }
                }
            }
            account
        };
        let mut sink = Sink::new(None, false, true);
        assert_eq!(
            step_with(
                &f.store,
                &f.rs,
                &f.home,
                &mut sink,
                seam,
                &read,
                GAP,
                T + GAP
            )
            .unwrap(),
            Step::Guided
        );
        assert_eq!(f.ledger().live.as_deref(), Some(L));
        assert_eq!(calls.get(), 2);
        assert!(!f.rejected().exists());
    }
}
