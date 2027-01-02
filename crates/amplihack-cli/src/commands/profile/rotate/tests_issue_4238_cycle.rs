//! An unrecorded login held by two folders must not strand a full live login.
//! Real cycle, authorization and placement, with synthetic identities and usage.
use super::super::cycle::{Ctx, CycleOutcome, Mode, claimed, run_cycle};
use super::super::decide::Decision;
use super::super::tests_issue_1804_cycle::{CREDS, Fx, WORK, n};
use super::super::tests_swap::{ino_at, login, private};
use super::tests_issue_3867_cycle::{
    RESERVE, SPARE, decided, live_after, new_window, private_env, reading_of, readings, room,
    spent, start as fixture,
};
use crate::test_support::env_lock;
use std::collections::BTreeSet;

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

fn doubled_plan(f: &Fx) -> u64 {
    readings(&[
        (WORK, spent()),
        (SPARE, room(5.0, 10.0)),
        (OTHER, room(10.0, 20.0)),
        (RESERVE, spent()),
    ]);
    duplicate(f)
}

// Match whole names so that "another profile" cannot stand in for "other".
fn names_both(text: &str) -> bool {
    [SPARE, OTHER].iter().all(|name| {
        text.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|word| word == *name)
    })
}

fn shows_skip(line: &str) -> bool {
    line.contains("cycle live=")
        && line.split(';').any(|entry| {
            entry.trim_start().starts_with("skipped ")
                && entry.contains("claim")
                && names_both(entry)
        })
}

/// The profiles that `line` says are skipped.
fn left_out(line: &str) -> BTreeSet<&str> {
    line.split("skipped")
        .skip(1)
        .filter_map(|rest| rest.trim_start_matches(':').split_whitespace().next())
        .collect()
}

fn pair() -> BTreeSet<&'static str> {
    BTreeSet::from([OTHER, SPARE])
}

/// Says what to do about the pair: both names and the command that ends it.
fn gives_the_command(line: &str) -> bool {
    names_both(line) && line.contains("amplihack profile login")
}

fn last_cycle_line(log: &[String]) -> &str {
    let line = log.iter().rfind(|line| line.contains("cycle live="));
    line.unwrap_or_else(|| panic!("no cycle line: {log:?}"))
}

fn claim_alerts(log: &[String]) -> Vec<&String> {
    log.iter()
        .filter(|line| line.starts_with("ALERT:") && line.contains("claim"))
        .collect()
}

fn check_claim_alert(log: &[String]) {
    let alerts = claim_alerts(log);
    assert!(
        matches!(alerts.as_slice(), [one] if names_both(one)),
        "{log:?}"
    );
}

#[test]
fn the_next_cycle_passes_over_both_until_one_login_is_removed() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    let other = doubled_plan(&f);
    let spare = ino_at(&f.root.join(SPARE).join(CREDS)).unwrap();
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
    let first = f.logged();
    check_claim_alert(&first);
    let mut restarted = f.ctx(|_| Ok("fake"));
    restarted.settings = c.settings;
    restarted.measure = c.measure;
    restarted.reread = c.reread;
    run_cycle(&mut restarted, Mode::Watch).unwrap();
    let log = f.logged();
    assert_eq!(decided().0, Decision::Alert, "{log:?}");
    check_claim_alert(&log);
    assert!(
        log[first.len()..].iter().any(|line| shows_skip(line)),
        "{log:?}"
    );
    assert_eq!(live_after(&f).as_deref(), Some(WORK));
    std::fs::remove_file(f.root.join(OTHER).join(CREDS)).unwrap();
    assert!(status().is_empty());
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(f.home_login(), Some(spare));
}

/// Neither profile of the pair has a record, so nothing says which of them
/// is meant to hold the account. Both stay out, the report names both, and
/// signing one of them in to another account frees the other.
#[test]
fn a_pair_without_a_record_is_left_out_and_reported_until_one_signs_in_elsewhere() {
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::expected;
    use crate::commands::profile::usage_cmd::CallAnswer;

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(Some(RESERVE));
    let _env = private_env(&f, &c);
    c.call_check = Some(|_, _, _, _| CallAnswer::Accepted);
    let other = duplicate(&f);
    readings(&[
        (WORK, spent()),
        (SPARE, spent()),
        (OTHER, spent()),
        (RESERVE, spent()),
    ]);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    super::tests_issue_3504_cycle::swapped_earlier(&f);

    // The account's session renews.
    readings(&[
        (WORK, spent()),
        (SPARE, new_window(room(0.0, 75.0))),
        (OTHER, new_window(room(0.0, 75.0))),
        (RESERVE, spent()),
    ]);
    run_cycle(&mut c, Mode::Watch).unwrap();
    assert!(matches!(decided().0, Decision::Swap { to, .. } if to == n(OTHER)));
    assert_eq!(live_after(&f).as_deref(), Some(RESERVE));
    check_claim_alert(&f.logged());

    let state = State::new(&f.root).unwrap();
    for _ in 0..2 {
        run_cycle(&mut c, Mode::Watch).unwrap();
        let log = f.logged();
        let line = last_cycle_line(&log);
        assert_eq!(live_after(&f).as_deref(), Some(RESERVE), "{log:?}");
        assert!(
            pair()
                .iter()
                .all(|name| !line.contains(&format!(" {name}:"))),
            "{line}"
        );
        assert_eq!(left_out(line), pair(), "{line}");
        check_claim_alert(&log);
        assert!(gives_the_command(claim_alerts(&log)[0]), "{log:?}");
        for name in pair() {
            assert!(expected::lookup(&state, &n(name)).unwrap().is_none());
        }
    }

    let dir = f.root.join(SPARE);
    private(
        &dir.join(".claude.json"),
        r#"{"oauthAccount":{"accountUuid":"u-else","emailAddress":"else@example.com"}}"#,
    );
    login(&dir.join(CREDS));
    readings(&[
        (WORK, spent()),
        (SPARE, spent()),
        (OTHER, new_window(room(0.0, 75.0))),
        (RESERVE, spent()),
    ]);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{:?}",
        f.logged()
    );
    assert_eq!(live_after(&f).as_deref(), Some(OTHER));
    assert_eq!(f.home_login(), Some(other));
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
    use crate::commands::profile::root_config::RootSource;

    // Capture the real preview and status stdout without redirecting other tests.
    const CHILD: &str = "AMPLIHACK_TEST_4238_OUTPUT";
    if std::env::var_os(CHILD).is_none() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "tests_issue_4238_cycle::preview_and_watch_respect_a_new_target_record",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        let preview = stdout.lines().find(|line| line.contains("cycle live="));
        assert!(preview.is_some_and(shows_skip), "{stdout}");
        assert_eq!(preview.map(left_out), Some(pair()), "{stdout}");
        let status: Vec<_> = stdout
            .lines()
            .filter(|line| line.starts_with("skipped: "))
            .collect();
        assert!(
            status
                .iter()
                .all(|line| line.contains("claim") && names_both(line)),
            "{stdout}"
        );
        let named: BTreeSet<_> = status.iter().flat_map(|line| left_out(line)).collect();
        assert_eq!(named, pair(), "{stdout}");
        // One from the first dry run and one from status. The dry run after
        // the target has a record gives none.
        let (preview, status): (Vec<_>, Vec<_>) = stdout
            .lines()
            .filter(|line| gives_the_command(line) && !line.starts_with("skipped: "))
            .partition(|line| line.starts_with("would "));
        assert_eq!((preview.len(), status.len()), (1, 1), "{stdout}");
        return;
    }

    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    doubled_plan(&f);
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
    super::super::control::status(&f.store, Some(&c.home), RootSource::Env);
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
    let log = f.logged();
    assert_eq!(left_out(last_cycle_line(&log)), BTreeSet::from([SPARE]));
    assert!(
        !log.iter().any(|line| line.contains("profile login")),
        "{log:?}"
    );
    expected::forget(&f.root, &n(OTHER));
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(live_after(&f).as_deref(), Some(SPARE));
}

#[test]
fn a_failed_save_warns_and_leaves_the_claimed_logins_in_place() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = start(None);
    let _env = private_env(&f, &c);
    let other = doubled_plan(&f);
    let spare = ino_at(&f.root.join(SPARE).join(CREDS)).unwrap();
    // Block just this file, even when the tests run as root.
    std::fs::create_dir(f.rs.dir.join("claimed-targets.json")).unwrap();
    run_cycle(&mut c, Mode::Watch).unwrap();
    let log = f.logged();
    assert!(
        log.iter()
            .any(|line| line.starts_with("warning:") && line.contains("claimed targets")),
        "{log:?}"
    );
    assert_eq!(f.home_login(), Some(f.live));
    assert_eq!(ino_at(&f.root.join(OTHER).join(CREDS)), Some(other));
    assert_eq!(ino_at(&f.root.join(SPARE).join(CREDS)), Some(spare));
}
