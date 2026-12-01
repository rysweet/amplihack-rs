//! Issue #3277: a step-written limit block is recorded against the login
//! whose credentials were refused, the login in `~/.claude` when the attempt
//! ended, and a wrong spend or credit block on a credit login ends once a
//! later reading of that login shows room in both windows.
//!
//! The attribution tests call the pure `refused_login` and then the real
//! step writer (`note_limit_block`, `note_unattributed`) on a private root.
//! The cycle tests run the real `run_cycle` on the `tests_issue_2910_fixture`
//! fleet: a private HOME and profile root in a temporary folder, `work`
//! live, and a stand-in usage source on the fixture's synthetic clock. No
//! real login, rotator, usage request or tmux server is used. The tests
//! assert on the ledger, the live login and the number of log lines.
//!
//! Wired from `window_reset.rs`.

use super::{contradicted, lift_contradicted};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::limit_wait::fingerprint::Source;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::CycleOutcome;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, lines_with, name, run,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::ledger::{OverflowBlock, RotateLedger, RotateState};
use crate::commands::profile::rotate::log::{Sink, msg};
use crate::commands::profile::rotate::step_block::{
    handoff, note_limit_block, note_unattributed, refused_login,
};
use crate::commands::profile::rotate::tests_issue_1870::exh;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::rotator_status::swap_record::{SwapReading, SwapRecord};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::time::Duration;

/// The ledger's live login and when it became live.
type Live = Option<(&'static str, i64)>;

const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;
/// The real-clock start of an attempt in the attribution tests.
const START: i64 = 1_800_000_000;
/// When that attempt ended, ten minutes later.
const END: i64 = START + 600;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn key(src: Source, s: &str) -> (Source, String) {
    (src, s.to_string())
}

fn swap(from: &str, to: &str, at: i64) -> SwapRecord {
    SwapRecord {
        from_org: None,
        to_org: None,
        affinity: None,
        seq: 1,
        live_login: to.into(),
        from_login: from.into(),
        swapped_at: at,
        reading: SwapReading {
            session: 10,
            week: 10,
            measured_at: at - 30,
        },
        overflow: None,
    }
}

struct Root {
    _tmp: tempfile::TempDir,
    rs: RotateState,
}

/// A private profile root with an empty rotate ledger, as on a host where
/// the rotator runs.
fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger::default()).unwrap();
    Root { _tmp: tmp, rs }
}

impl Root {
    fn ledger(&self) -> RotateLedger {
        self.rs.load_ledger().unwrap().unwrap()
    }

    fn log(&self) -> String {
        fs::read_to_string(&self.rs.log).unwrap_or_default()
    }
}

/// A direct reading of both windows, each `(percent used, reset)`.
fn reading(session: (f64, i64), week: (f64, i64)) -> Probed {
    let win = |(used, reset): (f64, i64)| {
        Some(Win {
            used,
            resets_at: Some(reset),
        })
    };
    let reading = if session.0 >= 100.0 || week.0 >= 100.0 {
        Reading::Exhausted {
            session: Some(session.0),
            week: Some(week.0),
        }
    } else {
        Reading::Measured {
            session: session.0,
            week: week.0,
        }
    };
    Probed {
        reading,
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models: Vec::new(),
            no_session_limit: false,
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

// --- Which login was refused ----------------------------------------------------------

#[test]
fn a_swap_during_the_attempt_attributes_the_limit_to_the_login_swapped_in() {
    // (a) The step started under A; the rotator swapped A to C two seconds
    // before the attempt ended. The ledger's `live` may still lag the swap.
    let start = key(Source::Cycle, "login-a");
    for end in [key(Source::Cycle, "login-a"), key(Source::Cycle, "login-c")] {
        let s = swap("login-a", "login-c", END - 2);
        let got = refused_login(Some(&start), Some(&end), Some(&s), START, END);
        assert_eq!(got, Ok(n("login-c")), "end key {end:?}");
    }
    // The step writes the block on C with C's stated reset; A has none.
    let r = root();
    let until = END + 5 * HOUR;
    note_limit_block(
        &r.rs.root,
        &n("login-c"),
        END,
        Some(until),
        LimitKind::Spend,
    );
    let l = r.ledger();
    assert_eq!(l.overflow_blocked["login-c"].until, until);
    assert!(!l.overflow_blocked.contains_key("login-a"));
    let log = r.log();
    assert_eq!(lines_with(&log, "ALERT: login login-c").len(), 1, "{log}");
    assert!(lines_with(&log, "login-a").is_empty(), "{log}");
}

#[test]
fn with_no_swap_during_the_attempt_the_login_read_at_the_end_is_refused() {
    let a = key(Source::Cycle, "login-a");
    let old = swap("login-z", "login-a", START - HOUR);
    for s in [None, Some(&old)] {
        assert_eq!(
            refused_login(Some(&a), Some(&a), s, START, END),
            Ok(n("login-a"))
        );
        // The ledger moved on with no record seen: the login read at the end.
        let d = key(Source::Cycle, "login-d");
        assert_eq!(
            refused_login(Some(&a), Some(&d), s, START, END),
            Ok(n("login-d"))
        );
    }
}

#[test]
fn a_swap_too_close_to_the_refusal_or_keys_from_two_sources_write_nothing() {
    // (a') A swap in the same second as the end, or the second before it.
    let a = key(Source::Cycle, "login-a");
    for at in [END, END - 1] {
        let s = swap("login-a", "login-c", at);
        assert!(refused_login(Some(&a), Some(&a), Some(&s), START, END).is_err());
    }
    // Keys from different files are answers to different questions.
    let c = key(Source::Swap, "login-c");
    assert!(refused_login(Some(&a), Some(&c), None, START, END).is_err());
    // No key at all, or a name the profile rules reject.
    assert!(refused_login(None, Some(&a), None, START, END).is_err());
    assert!(refused_login(Some(&a), None, None, START, END).is_err());
    let bad = key(Source::Cycle, "../login-a");
    assert!(refused_login(Some(&bad), Some(&bad), None, START, END).is_err());
    let s = swap("login-a", "../x", END - 5);
    assert!(refused_login(Some(&a), Some(&a), Some(&s), START, END).is_err());
    // The step then writes no block and says why in the rotate log, once.
    let r = root();
    note_unattributed(&r.rs.root, &n("login-a"), END, LimitKind::Spend);
    assert!(r.ledger().overflow_blocked.is_empty());
    let log = r.log();
    assert_eq!(lines_with(&log, "live login unknown").len(), 1, "{log}");
    assert!(lines_with(&log, "blocked until").is_empty(), "{log}");
}

#[test]
fn an_unattributed_limit_on_a_host_with_no_rotator_says_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    note_unattributed(tmp.path(), &n("login-a"), END, LimitKind::Spend);
    assert!(!RotateState::new(tmp.path()).ledger.exists());
    assert!(!RotateState::new(tmp.path()).log.exists());
}

#[test]
fn a_block_handed_on_while_the_rotator_holds_the_lock_is_applied_to_the_refused_login() {
    // (d) The step resolves C, then finds the lock held and hands the block
    // on; the rotator applies it to C.
    let r = root();
    let a = key(Source::Cycle, "login-a");
    let s = swap("login-a", "login-c", END - 3);
    let login = refused_login(Some(&a), Some(&a), Some(&s), START, END).unwrap();
    let now = crate::commands::profile::auto_switch::kit::now();
    let state = State::new(&r.rs.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    note_limit_block(&r.rs.root, &login, now, Some(now + DAY), LimitKind::Spend);
    assert_eq!(handoff::pending(&r.rs).len(), 1);
    drop(held);
    let mut out = Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, now + 1, &mut out);
    let l = r.ledger();
    assert!(l.overflow_blocked.contains_key("login-c"), "{l:?}");
    assert!(!l.overflow_blocked.contains_key("login-a"), "{l:?}");
}

// --- A credit login's block that its own reading contradicts --------------------------

/// When the step met the limit: three hours before the cycle.
fn met() -> i64 {
    clock() - 3 * HOUR
}

/// `credit` with room in both windows, as C read on 30 November.
fn credit_room() -> Probed {
    reading((0.0, clock() + 4 * HOUR), (41.0, clock() + 3 * DAY))
}

/// A plan login with its session full and no reset for three days, so the
/// rotator has no plan reset to wait for and may move onto a credit login.
fn plan_full(week: f64) -> Probed {
    let far = clock() + 3 * DAY;
    reading((100.0, far), (week, far))
}

fn step_block(f: &Fleet, who: &str, kind: LimitKind) {
    // Issue #3537: a step no longer writes a block on a credit login, so the
    // block is seeded as the step's writer stored it before that change, to
    // keep the rule for blocks already in a ledger covered.
    let token = match kind {
        LimitKind::Credits => "credit_limit",
        _ => "spend_limit",
    };
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    let block = OverflowBlock {
        kind: Some(token.into()),
        ..OverflowBlock::spend_limit_until(met(), clock() + 5 * DAY)
    };
    l.overflow_blocked.insert(who.into(), block);
    f.e.rs.save_ledger(&l).unwrap();
}

/// Records `work` as live since `since`, as the rotator's ledger states it.
fn live_since(f: &Fleet, since: i64) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.live = Some("work".into());
    l.since = Some(since);
    f.e.rs.save_ledger(&l).unwrap();
}

fn block_of(f: &Fleet, who: &str) -> Option<OverflowBlock> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked.get(who).cloned()
}

#[test]
fn a_spend_block_on_a_credit_login_with_room_ends_and_the_login_is_a_target_at_once() {
    // (b) Every plan login is full; the one credit login carries a step's
    // spend block although it has room in both windows.
    for (label, s) in BOTH {
        for kind in [LimitKind::Spend, LimitKind::Credits] {
            let f = fleet(&["credit", "other"], &[]);
            f.mark_overflow("credit");
            live_since(&f, met() - HOUR);
            step_block(&f, "credit", kind);
            assert!(block_of(&f, "credit").is_some(), "{label}: written");
            let table = [("credit", credit_room()), ("other", plan_full(50.0))];
            let out = run(&f, s(), plan_full(44.0), &table, &[]);
            let log = f.log();
            assert_eq!(
                block_of(&f, "credit"),
                None,
                "{label} {kind:?}: pruned: {log}"
            );
            let line = msg::block_contradicted(&name("credit"));
            assert_eq!(lines_with(&log, &line).len(), 1, "{label} {kind:?}: {log}");
            assert_eq!(out, CycleOutcome::Swapped, "{label} {kind:?}: {log}");
            assert!(f.live_is("credit"), "{label} {kind:?}: a target now: {log}");
        }
    }
}

#[test]
fn a_spend_block_on_a_credit_login_with_a_full_window_stands() {
    // (b') The week is full, so the credit login may be spending credits.
    for (label, s) in BOTH {
        let f = fleet(&["credit", "other"], &[]);
        f.mark_overflow("credit");
        live_since(&f, met() - HOUR);
        step_block(&f, "credit", LimitKind::Spend);
        let before = block_of(&f, "credit");
        let full = reading((0.0, clock() + 4 * HOUR), (100.0, clock() + 3 * DAY));
        let table = [("credit", full), ("other", plan_full(50.0))];
        run(&f, s(), plan_full(44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "credit"), before, "{label}: {log}");
        assert!(!f.live_is("credit"), "{label}: {log}");
    }
}

#[test]
fn a_credit_logins_block_written_while_it_may_have_been_live_stands() {
    // (b') The live login changed after the block was written, so the
    // credit login may have been the one refused: the block is kept. This is
    // also what stops the rotator from moving straight back onto a credit
    // login it has just left because of its block.
    for (label, s) in BOTH {
        let f = fleet(&["credit", "other"], &[]);
        f.mark_overflow("credit");
        live_since(&f, met() + 60);
        step_block(&f, "credit", LimitKind::Spend);
        let before = block_of(&f, "credit");
        let table = [("credit", credit_room()), ("other", plan_full(50.0))];
        run(&f, s(), plan_full(44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "credit"), before, "{label}: {log}");
        assert!(!f.live_is("credit"), "{label}: {log}");
    }
}

#[test]
fn only_a_block_on_a_login_that_was_not_live_when_it_was_written_is_contradicted() {
    let credit = n("credit");
    let room = reading((0.0, START + 4 * HOUR), (41.0, START + 3 * DAY));
    let measured = START + HOUR;
    let now = START + 2 * HOUR;
    let cases: [(&str, Live, bool); 5] = [
        (
            "another login live since before",
            Some(("work", START - 1)),
            true,
        ),
        (
            "another login live since the same second",
            Some(("work", START)),
            true,
        ),
        (
            "another login live only since after",
            Some(("work", START + 1)),
            false,
        ),
        (
            "the login itself live",
            Some(("credit", START - HOUR)),
            false,
        ),
        ("no live login recorded", None, false),
    ];
    for (case, live, ends) in cases {
        let block = OverflowBlock {
            at: START,
            until: START + DAY,
            reason: "spend_limit".into(),
            kind: Some("spend_limit".into()),
        };
        let mut blocks = std::collections::BTreeMap::from([("credit".to_string(), block)]);
        let credits = std::slice::from_ref(&credit);
        let ended = lift_contradicted(
            &mut blocks,
            [(&credit, &room)],
            credits,
            live,
            measured,
            now,
        );
        assert_eq!(ended.len() == 1, ends, "{case}");
        if ends {
            assert_eq!(blocks["credit"].until, measured, "{case}");
        }
    }
    // A login outside the credit set is never ended here.
    let block = OverflowBlock {
        at: START,
        until: START + DAY,
        reason: "spend_limit".into(),
        kind: Some("spend_limit".into()),
    };
    let mut blocks = std::collections::BTreeMap::from([("credit".to_string(), block)]);
    let live = Some(("work", START - 1));
    assert!(
        lift_contradicted(&mut blocks, [(&credit, &room)], &[], live, measured, now).is_empty()
    );
}

#[test]
fn a_spend_block_on_a_plan_login_with_room_ends_by_the_plan_rule() {
    // (e) Issue #3537: a plan login spends credit only once a window is
    // full, so a later reading with room in both windows ends a step's spend
    // block on it too, by the plan rule and not by this one.
    for (label, s) in BOTH {
        let f = fleet(&["plan", "other"], &[]);
        step_block(&f, "plan", LimitKind::Spend);
        let table = [("plan", credit_room()), ("other", exh(100.0, 50.0))];
        run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "plan"), None, "{label}: {log}");
        let contra = msg::block_contradicted(&name("plan"));
        assert!(lines_with(&log, &contra).is_empty(), "{label}: {log}");
        let plan = msg::block_room_seen(&name("plan"));
        assert_eq!(lines_with(&log, &plan).len(), 1, "{label}: {log}");
        assert!(f.live_is("plan"), "{label}: {log}");
    }
}

#[test]
fn a_spend_block_on_the_live_refused_login_stands_until_its_end() {
    // (c) The live login was refused and nothing reads otherwise.
    for (label, s) in BOTH {
        let f = fleet(&["other"], &[]);
        step_block(&f, "work", LimitKind::Spend);
        let before = block_of(&f, "work");
        let table = [("other", exh(100.0, 50.0))];
        run(&f, s(), exh(100.0, 44.0), &table, &[]);
        let log = f.log();
        assert_eq!(block_of(&f, "work"), before, "{label}: {log}");
    }
}

#[test]
fn only_a_later_reading_with_room_in_both_windows_contradicts_a_step_spend_block() {
    let block = |kind: Option<&str>, reason: &str| OverflowBlock {
        at: START,
        until: START + DAY,
        reason: reason.into(),
        kind: kind.map(str::to_string),
    };
    let room = reading((0.0, START + 4 * HOUR), (41.0, START + 3 * DAY));
    let measured = START + HOUR;
    let at = |p: Probed, observed_at: i64| Probed {
        observed_at: Some(observed_at),
        ..p
    };
    let spend = Some("spend_limit");
    let cases: [(&str, Option<&str>, &str, Probed, bool); 9] = [
        ("spend, room", spend, "spend_limit", room.clone(), true),
        (
            "credit, room",
            Some("credit_limit"),
            "spend_limit",
            room.clone(),
            true,
        ),
        (
            "read before the block",
            spend,
            "spend_limit",
            at(room.clone(), START - 1),
            false,
        ),
        (
            "session full",
            spend,
            "spend_limit",
            reading((100.0, START + HOUR), (41.0, START + DAY)),
            false,
        ),
        (
            "week full",
            spend,
            "spend_limit",
            reading((0.0, START + HOUR), (100.0, START + DAY)),
            false,
        ),
        (
            "probe saw a spend limit",
            spend,
            "spend_limit",
            Probed {
                spend_limit: true,
                ..room.clone()
            },
            false,
        ),
        (
            "failed probe",
            spend,
            "spend_limit",
            Probed::failed(),
            false,
        ),
        ("no kind", None, "spend_limit", room.clone(), false),
        (
            "session kind",
            Some("session_limit"),
            "spend_limit",
            room.clone(),
            false,
        ),
    ];
    for (case, kind, reason, p, ends) in cases {
        let seen = contradicted(&block(kind, reason), &p, measured);
        assert_eq!(seen.is_some(), ends, "{case}: {seen:?}");
    }
    // An API-key reason is never ended here.
    let key = block(None, "key_exhausted");
    assert!(contradicted(&key, &room, measured).is_none());
}
