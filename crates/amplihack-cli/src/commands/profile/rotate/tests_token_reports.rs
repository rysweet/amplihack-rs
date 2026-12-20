//! Token state transitions through real cycles and synthetic identity reads.
use super::{Record, State};
use crate::commands::profile::rotate::alert::Severity;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::observe::{Measurement, Snap, decide_measured};
use crate::commands::profile::rotate::tests::tests_fixture_identity;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, probes_for};
use crate::commands::profile::rotate::tests_swap::{CREDS, env, login, n, private};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

thread_local! {
    static READS: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

fn read(dir: &Path) -> Result<crate::commands::profile::rotate::identify::Account, &'static str> {
    READS.with(|reads| reads.borrow_mut().push(dir.to_path_buf()));
    tests_fixture_identity::read(dir)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let probes = probes_for(snap, &[("spare", rd(10.0, 10.0, None))]);
    let live = if snap.live_excluded {
        crate::commands::profile::rotate::decide::Probed::excluded()
    } else {
        rd(10.0, 10.0, None)
    };
    decide_measured(ctx, snap, live, probes, (ctx.now)())
}

#[test]
fn missing_token_is_reported_once_and_recovers_once() {
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = read;
    let path = e.root.join("spare").join(CREDS);
    private(&path, r#"{"claudeAiOauth":{}}"#);
    READS.with(|reads| reads.borrow_mut().clear());
    for _ in 0..3 {
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert_eq!(
        ctx.token_reports.records,
        [Record {
            profile: n("spare"),
            state: State::Missing,
        }]
    );
    assert_eq!(ctx.token_reports.records[0].severity(), Severity::Alert);
    READS.with(|reads| {
        assert!(!reads.borrow().is_empty());
        assert!(
            reads
                .borrow()
                .iter()
                .all(|dir| dir == &e.home.join(".claude"))
        );
    });
    login(&path);
    for _ in 0..3 {
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert_eq!(
        ctx.token_reports.records,
        [
            Record {
                profile: n("spare"),
                state: State::Missing
            },
            Record {
                profile: n("spare"),
                state: State::Present
            },
        ]
    );
    assert_eq!(ctx.token_reports.records[1].severity(), Severity::Note);
    READS.with(|reads| assert!(reads.borrow().contains(&e.root.join("spare"))));
}

#[test]
fn live_missing_token_and_unproven_recovery_are_each_reported_once() {
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = read;
    private(&e.live(), r#"{"claudeAiOauth":{}}"#);
    READS.with(|reads| reads.borrow_mut().clear());
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    let size = std::fs::metadata(&e.rs.log).unwrap().len();
    let log = std::fs::read_to_string(&e.rs.log).unwrap();
    assert_eq!(
        log.matches("ALERT: trusted login identity unavailable for profile work: no oauth token")
            .count(),
        1,
        "{log}"
    );
    assert_eq!(
        log.matches("last swap's credential inode").count(),
        1,
        "{log}"
    );
    assert_eq!(super::super::tests_swap::ino_at(&e.live()), Some(e.l));
    assert_eq!(
        super::super::tests_swap::ino_at(&e.slot("spare")),
        Some(e.t)
    );
    for _ in 0..3 {
        assert_eq!(
            run_cycle(&mut ctx, Mode::Watch).unwrap(),
            CycleOutcome::Alerted
        );
        assert_eq!(std::fs::metadata(&e.rs.log).unwrap().len(), size);
    }
    assert_eq!(
        ctx.token_reports.records,
        [Record {
            profile: n("work"),
            state: State::Missing
        }]
    );
    assert_eq!(ctx.token_reports.records[0].severity(), Severity::Alert);
    READS.with(|reads| {
        assert!(!reads.borrow().is_empty());
        assert!(!reads.borrow().contains(&e.home.join(".claude")));
    });
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        ledger.alert,
        Some(crate::commands::profile::rotate::alert::alert_key(
            "ended-login",
            Some(&n("work"))
        ))
    );
    assert_eq!(
        ledger.last_cycle.unwrap().outcome,
        CycleOutcome::Alerted.as_str()
    );
    login(&e.live());
    for _ in 0..3 {
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert_eq!(ctx.token_reports.records.len(), 2);
    assert_eq!(
        ctx.token_reports.records[1],
        Record {
            profile: n("work"),
            state: State::Present
        }
    );
    assert_eq!(ctx.token_reports.records[1].severity(), Severity::Note);
    READS.with(|reads| assert!(reads.borrow().contains(&e.home.join(".claude"))));
    private(&e.live(), r#"{"claudeAiOauth":{}}"#);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(ctx.token_reports.records.len(), 3);
    assert_eq!(
        ctx.token_reports.records[2],
        Record {
            profile: n("work"),
            state: State::Missing
        }
    );
}

#[test]
fn an_excluded_live_login_without_a_token_still_moves_using_local_identity() {
    use crate::commands::profile::auto_switch::config::{self, ReadMode};
    use crate::commands::profile::auto_switch::kit::State as ProfileState;
    use crate::commands::profile::expected;
    use crate::commands::profile::rotate::identify::excluded_offline::may_write_back;
    use crate::commands::profile::rotate::tests_swap::ino_at;

    let e = env();
    // The existing local-only move requires the live account to agree
    // with work's ownership record, as well as the ledger naming work.
    expected::record(
        &ProfileState::new(&e.root).unwrap(),
        &n("work"),
        &tests_fixture_identity::read(&e.home.join(".claude")).unwrap(),
    )
    .unwrap();
    config::update(&e.root, ReadMode::Editable, |config| {
        config.exclude.push(n("work"));
        Ok(())
    })
    .unwrap();
    private(&e.live(), r#"{"claudeAiOauth":{}}"#);
    assert!(may_write_back(&e.store, &e.rs, &e.home, &n("work")));
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = read;
    READS.with(|reads| reads.borrow_mut().clear());
    assert_eq!(
        run_cycle(&mut ctx, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        std::fs::read_to_string(&e.rs.log).unwrap_or_default()
    );
    assert_eq!(ino_at(&e.live()), Some(e.t));
    assert_eq!(ino_at(&e.slot("work")), Some(e.l));
    assert!(e.linked("spare"), "the incoming folder holds the link");
    assert_eq!(
        e.rs.load_ledger().unwrap().unwrap().live.as_deref(),
        Some("spare")
    );
    READS.with(|reads| {
        assert!(!reads.borrow().is_empty());
        assert!(
            reads
                .borrow()
                .iter()
                .all(|dir| dir == &e.root.join("spare"))
        );
    });
    // Reporting the missing token neither stops the move nor reports a
    // recovery merely because work is no longer live or a candidate.
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(
        ctx.token_reports.records,
        [Record {
            profile: n("work"),
            state: State::Missing,
        }]
    );
    let bytes = std::fs::read(e.slot("work")).unwrap();
    assert_eq!(bytes, br#"{"claudeAiOauth":{}}"#);
    login(&e.slot("work"));
    for _ in 0..2 {
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    assert_eq!(
        ctx.token_reports.records,
        [
            Record {
                profile: n("work"),
                state: State::Missing,
            },
            Record {
                profile: n("work"),
                state: State::Present,
            }
        ]
    );
}

#[test]
fn invalid_live_credentials_are_not_missing_tokens_or_recovery() {
    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = read;
    let invalid = r#"{"claudeAiOauth":{"accessToken":42}}"#;
    private(&e.live(), invalid);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert!(ctx.token_reports.records.is_empty());
    private(&e.live(), r#"{"claudeAiOauth":{}}"#);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    private(&e.live(), invalid);
    READS.with(|reads| reads.borrow_mut().clear());
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(ctx.token_reports.records.len(), 1);
    READS.with(|reads| assert!(!reads.borrow().contains(&e.home.join(".claude"))));
    login(&e.live());
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(ctx.token_reports.records.len(), 2);
    assert_eq!(ctx.token_reports.records[1].state, State::Present);
}

#[test]
fn leaving_the_candidates_or_unreadable_credentials_do_not_report_recovery() {
    use crate::commands::profile::auto_switch::kit::Liveness;
    use std::collections::BTreeSet;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    let e = env();
    let mut ctx = ctx_with(&e, measure);
    ctx.pause = |_| {};
    ctx.identity = read;
    let path = e.root.join("spare").join(CREDS);
    private(&path, r#"{"claudeAiOauth":{}}"#);
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    ctx.scan = |_| Liveness::Known(BTreeSet::from(["spare".into()]));
    for body in [
        r#"{"claudeAiOauth":{}}"#,
        "{",
        r#"{"claudeAiOauth":{"accessToken":42}}"#,
    ] {
        private(&path, body);
        run_cycle(&mut ctx, Mode::Watch).unwrap();
    }
    login(&path);
    fs::set_permissions(&path, fs::Permissions::from_mode(0o622)).unwrap();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    fs::remove_file(&path).unwrap();
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(ctx.token_reports.records.len(), 1);
    login(&path);
    // A token observed locally establishes recovery even while the
    // profile is skipped for a synthetic running session.
    run_cycle(&mut ctx, Mode::Watch).unwrap();
    assert_eq!(
        ctx.token_reports.records.last().unwrap(),
        &Record {
            profile: n("spare"),
            state: State::Present,
        }
    );
    assert_eq!(ctx.token_reports.records.len(), 2);
}
