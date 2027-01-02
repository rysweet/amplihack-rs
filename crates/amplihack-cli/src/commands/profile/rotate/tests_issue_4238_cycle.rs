//! An unrecorded login held by two folders must not strand a full live login.
//! Real cycle, authorization and placement, with synthetic identities and usage.
use super::super::cycle::{Ctx, CycleOutcome, Mode, claimed, run_cycle};
use super::super::decide::Decision;
use super::super::tests_issue_1804_cycle::{CREDS, Fx, WORK, n};
use super::super::tests_swap::{ino_at, login, private};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, decided, live_after, private_env, reading_of, readings, room, spent,
    start as fixture,
};
use crate::test_support::env_lock;

const OTHER: &str = "other";

fn start(fallback: Option<&'static str>) -> (Fx, Ctx) {
    let (f, mut ctx) = fixture(fallback);
    ctx.reread = Some(|ctx, name, _| {
        let mut p = reading_of(name.as_str());
        p.observed_at = Some((ctx.now)());
        (p, None)
    });
    (f, ctx)
}

fn duplicate(f: &Fx) -> u64 {
    let dir = f.store.add(&n(OTHER)).unwrap();
    private(
        &dir.join(".claude.json"),
        r#"{"oauthAccount":{"accountUuid":"u-spare","emailAddress":"spare@example.com"}}"#,
    );
    login(&dir.join(CREDS))
}

#[test]
fn the_next_cycle_passes_over_both_until_one_login_is_removed() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    let other = duplicate(&f);
    let spare = ino_at(&f.root.join(SPARE).join(CREDS)).unwrap();
    readings(&[
        (WORK, spent()),
        (SPARE, room(5.0, 10.0)),
        (OTHER, room(10.0, 20.0)),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert!(matches!(decided().0, Decision::Swap { to, .. } if to == n(SPARE)));
    assert_eq!(f.home_login(), Some(f.live));
    assert_eq!(ino_at(&f.root.join(OTHER).join(CREDS)), Some(other));
    assert_eq!(ino_at(&f.root.join(SPARE).join(CREDS)), Some(spare));
    // A change to an unrelated login must leave the refusal in effect,
    // including for a fresh process reading the state for status.
    login(&f.root.join(RESERVE).join(CREDS));
    let status = || claimed::current(&f.store, &f.rs);
    assert!(!status().is_empty());
    let mut restarted = f.ctx(|_| Ok("fake"));
    restarted.settings = c.settings;
    restarted.measure = c.measure;
    restarted.reread = c.reread;
    run_cycle(&mut restarted, Mode::Watch).unwrap();
    assert_eq!(decided().0, Decision::Alert, "{:?}", f.logged());
    assert_eq!(live_after(&f).as_deref(), Some(WORK));
    std::fs::remove_file(f.root.join(OTHER).join(CREDS)).unwrap();
    assert!(status().is_empty());
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(f.home_login(), Some(spare));
}

#[test]
fn the_same_cycle_takes_the_next_plan_or_the_checked_credit_fallback() {
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::usage_cmd::CallAnswer;

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    for credits in [false, true] {
        let (f, mut c) = start(Some(RESERVE));
        let _env = private_env(&f, &c);
        let other = duplicate(&f);
        let spare = ino_at(&f.root.join(SPARE).join(CREDS));
        let reserve = ino_at(&f.root.join(RESERVE).join(CREDS));
        readings(&[
            (WORK, spent()),
            (SPARE, room(5.0, 10.0)),
            (OTHER, room(10.0, 20.0)),
            (RESERVE, if credits { spent() } else { room(30.0, 40.0) }),
        ]);
        c.call_check = Some(|ctx, to, _, _| {
            assert_eq!(to, &n(RESERVE));
            let state = State::new(ctx.store.root()).unwrap();
            assert!(state.try_lock(std::time::Duration::ZERO).unwrap().is_some());
            std::fs::write(ctx.home.join("accepted"), b"yes").unwrap();
            CallAnswer::Accepted
        });
        let mode = if credits { Mode::Watch } else { Mode::OneShot };
        let result = run_cycle(&mut c, mode);
        assert_eq!(result.unwrap(), CycleOutcome::Swapped, "{:?}", f.logged());
        assert_eq!(f.home_login(), reserve);
        assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
        assert_eq!(c.home.join("accepted").exists(), credits);
        assert_eq!(ino_at(&f.root.join(OTHER).join(CREDS)), Some(other));
        assert_eq!(ino_at(&f.root.join(SPARE).join(CREDS)), spare);
    }
}

#[test]
fn preview_and_watch_respect_a_new_target_record() {
    use super::super::tests_issue_3856_swap::spare_account;
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::expected;

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    duplicate(&f);
    readings(&[
        (WORK, spent()),
        (SPARE, room(5.0, 10.0)),
        (OTHER, room(10.0, 20.0)),
        (RESERVE, spent()),
    ]);
    let ledger = std::fs::read(&f.rs.ledger).unwrap();
    assert_eq!(
        run_cycle(&mut c, Mode::DryRun).unwrap(),
        CycleOutcome::Alerted
    );
    assert_eq!(std::fs::read(&f.rs.ledger).unwrap(), ledger);
    assert!(claimed::current(&f.store, &f.rs).is_empty());
    assert_eq!(f.home_login(), Some(f.live));
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(f.home_login(), Some(f.live));
    assert!(!claimed::current(&f.store, &f.rs).is_empty());
    expected::record(&State::new(&f.root).unwrap(), &n(SPARE), &spare_account()).unwrap();
    assert!(claimed::current(&f.store, &f.rs).is_empty());
    assert_eq!(
        run_cycle(&mut c, Mode::DryRun).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(f.home_login(), Some(f.live));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(live_after(&f).as_deref(), Some(SPARE));
}

#[test]
fn a_record_alone_claims_the_target_until_that_record_is_removed() {
    use super::super::tests_issue_3856_swap::spare_account;
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::expected;

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    f.store.add(&n(OTHER)).unwrap();
    let state = State::new(&f.root).unwrap();
    expected::record(&state, &n(OTHER), &spare_account()).unwrap();
    readings(&[
        (WORK, spent()),
        (SPARE, room(5.0, 10.0)),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(f.home_login(), Some(f.live));
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(decided().0, Decision::Alert);
    expected::forget(&f.root, &n(OTHER));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(live_after(&f).as_deref(), Some(SPARE));
}
