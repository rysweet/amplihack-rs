//! Issues #2890 and #2882: a step's spend-limit failure blocks the login it
//! ran under, and the rotator reads that block as "no room".
//!
//! Contract:
//! - `ledger::OverflowBlock::spend_limit_until(at, until) -> OverflowBlock`:
//!   reason `spend_limit`, the stated end rather than the monthly assumption.
//!   `OverflowBlock::spend_limit(at)` is unchanged.
//! - `step_block::note_limit_block(root: &Path, login: &ProfileName, at: i64,
//!   until: Option<i64>, kind: LimitKind)` returns `()` (issue #2911, which
//!   replaced #2890's `note_spend_block`). For `LimitKind::Spend` with a
//!   stated reset, which is what this file exercises through the local
//!   `note_spend_block` helper, it inserts `overflow_blocked[login] =
//!   spend_limit_until(at, until)` under the rotate state lock and writes one
//!   `ALERT: login <name> hit its spend limit; blocked until <time>` line to
//!   the rotate log. Order: ledger exists, span valid, lock, load, prune and
//!   active check, cardinality, save, log. It never creates a ledger, never
//!   extends an active block, never stores a block `valid_overflow` would
//!   refuse, never panics, and reports every failure on stderr and in the
//!   rotate log as `ALERT: login <name> spend limit not blocked (<why>)`
//!   with `<why>` one of `stated reset already passed`, `stated reset out
//!   of range`, `rotator busy`, `ledger unreadable`, `ledger not written`,
//!   `too many blocks`. The other kinds are in `tests_step_block_kinds.rs`.
//!   Since issue #3515 a block the held lock keeps out is handed to the
//!   rotator instead, and `rotator busy` is reported only when the hand-off
//!   cannot be written (`tests_issue_3515_cycle.rs`).
//! - `msg::alert_step_limit_block(&ProfileName, LimitKind::Spend, until)` and
//!   `msg::step_limit_block_not_written(&ProfileName, LimitKind::Spend, why)`
//!   return the two texts above, `ALERT: ` prefix included; the local
//!   `spend_alert` and `spend_not_blocked` helpers name them for this file.
//! - `overflow::decide_restricted`: a plan login (not an overflow profile)
//!   with an active block contributes `Reading::Exhausted { None, None }`
//!   and no windows, as the live login and as a candidate.
//! - `control::blocked_logins_line(overflow_shown, ledger, now) -> String`:
//!   active blocks on logins not in `overflow_shown`, in name order, each
//!   `<name> (blocked until <time>)`, joined by `, `; `-` for none and for
//!   an unreadable ledger (no `(blocks unknown)` suffix).

/// Issue #2911's other limit kinds, in their own file so that this one stays
/// about the spend path. Wired from here rather than from `rotate/mod.rs`,
/// which is at the 400-line budget `tests_source_scan.rs` holds it to.
#[path = "tests_step_block_kinds.rs"]
mod kinds;

/// Issue #2967's reader of the same blocks, wired here for the same reason.
#[path = "tests_step_block_earliest.rs"]
mod earliest;

use super::control::blocked_logins_line;
use super::decide::{Decision, Measured, Probed, Reading, Reason, Windows};
use super::ledger::{
    MAX_BLOCK_SECS, MAX_BLOCKS, OverflowBlock, RotateLedger, RotateState, SPEND_LIMIT,
    active_blocks, prune_blocks,
};
use super::log::{msg, timestamp};
use super::overflow::{OverflowInput, decide_overflow};
use super::settings::Settings;
use super::step_block::{handoff, note_limit_block, note_model_block, writes_block};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};
use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

const NOW: i64 = 1_760_000_000;
const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// The spend-limit writer this file has always tested, now one kind of the
/// general [`note_limit_block`] (issue #2911). Every assertion below is
/// unchanged, which is the point: generalising the writer left the spend
/// path, its ALERT lines and its eight-step order exactly as 1.2.193 had
/// them. The other kinds are covered in `tests_step_block_kinds.rs`.
fn note_spend_block(root: &std::path::Path, login: &ProfileName, at: i64, until: i64) {
    note_limit_block(root, login, at, Some(until), LimitKind::Spend);
}

fn spend_alert(login: &ProfileName, until: i64) -> String {
    msg::alert_step_limit_block(login, LimitKind::Spend, until)
}

fn spend_not_blocked(login: &ProfileName, why: &str) -> String {
    msg::step_limit_block_not_written(login, LimitKind::Spend, why)
}

struct Root {
    _tmp: tempfile::TempDir,
    path: PathBuf,
    rs: RotateState,
}

/// A private root with an existing, empty rotate ledger.
fn root() -> Root {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let path = tmp.path().to_path_buf();
    let rs = RotateState::new(&path);
    rs.ensure().unwrap();
    rs.save_ledger(&RotateLedger {
        live: Some("login-bf".into()),
        ..RotateLedger::default()
    })
    .unwrap();
    Root {
        _tmp: tmp,
        path,
        rs,
    }
}

fn loaded(r: &Root) -> RotateLedger {
    r.rs.load_ledger().unwrap().expect("a ledger")
}

fn log_text(r: &Root) -> String {
    fs::read_to_string(&r.rs.log).unwrap_or_default()
}

fn spend(at: i64, until: i64) -> OverflowBlock {
    OverflowBlock {
        model: None,
        at,
        until,
        reason: SPEND_LIMIT.into(),
        kind: None,
    }
}

/// A spend block as a step writes it: it also states its kind (issue #3505).
fn stepped(at: i64, until: i64) -> OverflowBlock {
    OverflowBlock {
        kind: Some(SPEND_LIMIT.into()),
        ..spend(at, until)
    }
}

// --- the constructor -----------------------------------------------------------

#[test]
fn spend_limit_until_keeps_the_stated_end_and_the_reason() {
    let b = OverflowBlock::spend_limit_until(NOW, NOW + WEEK);
    assert_eq!(b, spend(NOW, NOW + WEEK));
    assert_eq!(b.reason, SPEND_LIMIT);
}

#[test]
fn the_overflow_constructor_keeps_the_monthly_assumption() {
    let b = OverflowBlock::spend_limit(NOW);
    assert_eq!(b.until, super::ledger::spend_reset(NOW));
}

// --- the writer -----------------------------------------------------------------

#[test]
fn a_stated_reset_is_stored_for_the_login_with_one_alert() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    let l = loaded(&r);
    assert_eq!(l.overflow_blocked.len(), 1);
    assert_eq!(l.overflow_blocked["login-bf"], stepped(NOW, NOW + WEEK));
    assert_eq!(l.live.as_deref(), Some("login-bf"), "other fields kept");
    let log = log_text(&r);
    let expected = spend_alert(&n("login-bf"), NOW + WEEK);
    assert_eq!(
        expected,
        format!(
            "ALERT: login login-bf hit its spend limit; blocked until {}",
            timestamp(NOW + WEEK)
        )
    );
    assert_eq!(log.matches(&expected).count(), 1, "{log}");
}

#[test]
fn the_stored_block_is_active_until_the_reset_and_expires_with_it() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    let l = loaded(&r);
    assert!(active_blocks(&l, NOW + WEEK - 1).contains_key("login-bf"));
    assert!(!active_blocks(&l, NOW + WEEK).contains_key("login-bf"));
    let mut l = l;
    prune_blocks(&mut l, NOW + WEEK);
    assert!(l.overflow_blocked.is_empty(), "no new lifecycle");
}

#[test]
fn a_step_written_ledger_still_loads_through_the_validator() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + MAX_BLOCK_SECS);
    assert!(r.rs.load_ledger().is_ok());
    assert_eq!(loaded(&r).overflow_blocked.len(), 1);
}

#[test]
fn an_active_block_is_neither_extended_nor_alerted_twice() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    note_spend_block(&r.path, &n("login-bf"), NOW + 60, NOW + 2 * WEEK);
    let l = loaded(&r);
    assert_eq!(l.overflow_blocked["login-bf"], stepped(NOW, NOW + WEEK));
    let first = spend_alert(&n("login-bf"), NOW + WEEK);
    assert_eq!(log_text(&r).matches(&first).count(), 1);
    assert!(!log_text(&r).contains("not blocked"), "{}", log_text(&r));
}

#[test]
fn an_expired_block_is_replaced() {
    let r = root();
    let mut l = loaded(&r);
    l.overflow_blocked
        .insert("login-bf".into(), spend(NOW - 3 * DAY, NOW - DAY));
    r.rs.save_ledger(&l).unwrap();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    assert_eq!(
        loaded(&r).overflow_blocked["login-bf"],
        stepped(NOW, NOW + WEEK)
    );
}

#[test]
fn a_second_login_gets_its_own_block() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    note_spend_block(&r.path, &n("other"), NOW, NOW + 2 * DAY);
    let l = loaded(&r);
    assert_eq!(l.overflow_blocked.len(), 2);
    assert_eq!(l.overflow_blocked["other"].until, NOW + 2 * DAY);
}

#[test]
fn a_missing_ledger_is_not_created() {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    note_spend_block(tmp.path(), &n("login-bf"), NOW, NOW + WEEK);
    let rs = RotateState::new(tmp.path());
    assert!(!rs.ledger.exists(), "the writer must not create a ledger");
}

#[test]
fn a_reset_in_the_past_or_out_of_range_is_reported_and_not_stored() {
    // The two cases read differently to whoever finds the line: a reset the
    // clock has already gone past is an ordinary limit that has lapsed, not
    // a reset too far ahead to store.
    for (label, until, why) in [
        ("past", NOW - 1, "stated reset already passed"),
        ("equal to now", NOW, "stated reset already passed"),
        ("minimum integer", i64::MIN, "stated reset already passed"),
        (
            "beyond the cap",
            NOW + MAX_BLOCK_SECS + 1,
            "stated reset out of range",
        ),
        ("maximum integer", i64::MAX, "stated reset out of range"),
    ] {
        let r = root();
        note_spend_block(&r.path, &n("login-bf"), NOW, until);
        let l = loaded(&r);
        assert!(l.overflow_blocked.is_empty(), "{label}: stored");
        let line = spend_not_blocked(&n("login-bf"), why);
        assert_eq!(
            line,
            format!("ALERT: login login-bf spend limit not blocked ({why})")
        );
        assert!(log_text(&r).contains(&line), "{label}: {}", log_text(&r));
    }
}

#[test]
fn a_reset_exactly_at_the_cap_is_accepted() {
    let r = root();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + MAX_BLOCK_SECS);
    assert_eq!(loaded(&r).overflow_blocked.len(), 1);
}

/// Issue #3627: `writes_block`, which decides from a spend-limit message
/// alone whether a credit login's wait may be one a block ends, gives the
/// answer the writer gives, for every reset the writer judges: a block is
/// stored exactly when it says one is. A model's limit writes none through
/// `note_model_limit` (`tests_issue_3537.rs`), and it says so for any reset.
#[test]
fn writes_block_answers_as_the_writer_stores() {
    for until in [
        None,
        Some(i64::MIN),
        Some(NOW - 1),
        Some(NOW),
        Some(NOW + 1),
        Some(NOW + WEEK),
        Some(NOW + MAX_BLOCK_SECS),
        Some(NOW + MAX_BLOCK_SECS + 1),
        Some(i64::MAX),
    ] {
        let r = root();
        note_limit_block(&r.path, &n("login-bf"), NOW, until, LimitKind::Spend);
        let stored = !loaded(&r).overflow_blocked.is_empty();
        assert_eq!(
            writes_block(NOW, until, LimitKind::Spend, None),
            stored,
            "{until:?}"
        );
        assert!(
            !writes_block(NOW, until, LimitKind::Spend, Some(LimitModel::Fable)),
            "{until:?}"
        );
    }
}

#[test]
fn a_non_positive_clock_is_reported_and_not_stored() {
    for at in [0, -5, i64::MIN] {
        let r = root();
        note_spend_block(&r.path, &n("login-bf"), at, NOW + WEEK);
        assert!(loaded(&r).overflow_blocked.is_empty(), "at={at}");
    }
}

#[test]
fn a_full_ledger_stores_nothing_and_still_loads() {
    let r = root();
    let mut l = loaded(&r);
    for i in 0..MAX_BLOCKS {
        l.overflow_blocked
            .insert(format!("p{i}"), spend(NOW, NOW + WEEK));
    }
    r.rs.save_ledger(&l).unwrap();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    let l = loaded(&r);
    assert_eq!(l.overflow_blocked.len(), MAX_BLOCKS);
    assert!(!l.overflow_blocked.contains_key("login-bf"));
    assert!(
        log_text(&r).contains("ALERT: login login-bf spend limit not blocked (too many blocks)"),
        "{}",
        log_text(&r)
    );
}

#[test]
fn the_largest_permitted_ledger_with_long_names_still_loads() {
    // 256 entries must stay under the ledger's document cap, or a write the
    // entry check allowed would produce a ledger the next load refuses.
    let r = root();
    let mut l = loaded(&r);
    let long = "x".repeat(60);
    for i in 0..MAX_BLOCKS - 1 {
        l.overflow_blocked
            .insert(format!("{long}{i:03}"), spend(NOW, NOW + MAX_BLOCK_SECS));
    }
    r.rs.save_ledger(&l).unwrap();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + MAX_BLOCK_SECS);
    let l = loaded(&r);
    assert_eq!(l.overflow_blocked.len(), MAX_BLOCKS);
}

#[test]
fn a_busy_rotator_is_handed_the_block_and_the_step_never_stalls() {
    // Issue #3515: the block is handed to the rotator, not lost. Applying
    // it is the rotator's part (`tests_issue_3515_cycle.rs`).
    let r = root();
    let state = State::new(&r.rs.root).unwrap();
    let _held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    let ledger_before = fs::read(&r.rs.ledger).unwrap();
    let started = std::time::Instant::now();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    assert!(
        started.elapsed() < Duration::from_secs(60),
        "the writer waits a bounded time"
    );
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), ledger_before);
    assert_eq!(handoff::pending(&r.rs).len(), 1, "one hand-off waits");
    drop(_held);
    assert!(loaded(&r).overflow_blocked.is_empty());
}

#[test]
fn issue_3994_a_busy_rotator_is_handed_the_blocks_model_with_the_block() {
    // A weekly stop naming no model, met by a step on Fable, while the
    // rotator holds the lock: the block is handed on as before, and so is
    // the record its end would leave, so the model is not lost.
    let r = root();
    let state = State::new(&r.rs.root).unwrap();
    let held = state
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("the test takes the lock first");
    let until = NOW + 3 * DAY;
    note_model_block(
        &r.path,
        &n("login-bf"),
        NOW,
        Some(until),
        LimitKind::Weekly,
        LimitModel::Fable,
    );
    assert_eq!(handoff::pending(&r.rs).len(), 2, "two hand-offs wait");
    drop(held);
    let mut out = super::log::Sink::new(None, false, true);
    handoff::apply_pending(&r.rs, NOW + 1, &mut out);
    let l = loaded(&r);
    let b = l.overflow_blocked.get("login-bf").expect("the block");
    assert_eq!((b.at, b.until), (NOW, until));
    let rec = l
        .model_limits
        .get("login-bf", LimitModel::Fable)
        .expect("the record");
    assert_eq!(
        (rec.at, rec.until, rec.stated, rec.credit),
        (NOW, until, true, false)
    );
    assert!(handoff::pending(&r.rs).is_empty());
    // The same stop with the model unknown hands on the block alone.
    let r = root();
    let held = State::new(&r.rs.root)
        .unwrap()
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("free");
    note_limit_block(&r.path, &n("login-bf"), NOW, Some(until), LimitKind::Weekly);
    assert_eq!(handoff::pending(&r.rs).len(), 1, "one hand-off waits");
    drop(held);
}

#[test]
fn issue_3994_a_standing_block_keeps_the_steps_model_as_a_busy_rotator_would() {
    // The direct path and the hand-off leave the same ledger for the same
    // stop: a block standing on the login, a weekly stop naming no model met
    // by a step on Fable. The standing block is kept as it is, and the
    // record is kept beside it.
    let until = NOW + 3 * DAY;
    let stop = |r: &Root, model: Option<LimitModel>| match model {
        Some(m) => note_model_block(
            &r.path,
            &n("login-bf"),
            NOW,
            Some(until),
            LimitKind::Weekly,
            m,
        ),
        None => note_limit_block(&r.path, &n("login-bf"), NOW, Some(until), LimitKind::Weekly),
    };
    let direct = root();
    stop(&direct, None);
    stop(&direct, Some(LimitModel::Fable));
    let handed = root();
    stop(&handed, None);
    let held = State::new(&handed.rs.root)
        .unwrap()
        .try_lock(Duration::from_secs(1))
        .unwrap()
        .expect("free");
    stop(&handed, Some(LimitModel::Fable));
    drop(held);
    let mut out = super::log::Sink::new(None, false, true);
    handoff::apply_pending(&handed.rs, NOW + 1, &mut out);
    for r in [&direct, &handed] {
        let l = loaded(r);
        let b = l.overflow_blocked.get("login-bf").expect("the block");
        assert_eq!((b.at, b.until, b.model.as_deref()), (NOW, until, None));
        let rec = l
            .model_limits
            .get("login-bf", LimitModel::Fable)
            .expect("the record");
        assert_eq!(
            (rec.at, rec.until, rec.stated, rec.credit),
            (NOW, until, true, false)
        );
        assert_eq!(l.model_limits.len(), 1);
    }
    let line = msg::step_model_limit(&n("login-bf"), LimitModel::Fable, until);
    assert_eq!(
        log_text(&direct).matches(&line).count(),
        1,
        "{}",
        log_text(&direct)
    );
    // A second Fable stop finds the record held and writes nothing more.
    stop(&direct, Some(LimitModel::Fable));
    assert_eq!(log_text(&direct).matches(&line).count(), 1);
    // A stop with the model unknown on a standing block leaves no record.
    let r = root();
    stop(&r, None);
    stop(&r, None);
    assert!(loaded(&r).model_limits.is_empty());
}

#[test]
fn an_unreadable_ledger_is_left_alone() {
    let r = root();
    fs::write(&r.rs.ledger, b"{ not json").unwrap();
    fs::set_permissions(&r.rs.ledger, fs::Permissions::from_mode(0o600)).unwrap();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    assert_eq!(fs::read(&r.rs.ledger).unwrap(), b"{ not json");
}

#[test]
fn a_symlinked_ledger_is_not_followed() {
    let r = root();
    let target = r.path.join("elsewhere.json");
    fs::write(&target, b"original").unwrap();
    fs::remove_file(&r.rs.ledger).unwrap();
    std::os::unix::fs::symlink(&target, &r.rs.ledger).unwrap();
    note_spend_block(&r.path, &n("login-bf"), NOW, NOW + WEEK);
    assert_eq!(fs::read(&target).unwrap(), b"original");
}

#[test]
fn the_alert_lines_carry_only_a_name_a_time_and_a_closed_reason() {
    // The message the step read never reaches the log: the writer takes no
    // text, so an escape sequence or newline in agent output cannot appear.
    let line = spend_alert(&n("login-bf"), NOW + WEEK);
    assert!(!line.contains('\n') && !line.contains('\u{1b}'));
    for why in [
        "stated reset already passed",
        "stated reset out of range",
        "rotator busy",
        "ledger unreadable",
        "ledger not written",
        "too many blocks",
    ] {
        let l = spend_not_blocked(&n("login-bf"), why);
        assert_eq!(
            l,
            format!("ALERT: login login-bf spend limit not blocked ({why})")
        );
    }
}

#[test]
fn the_existing_overflow_message_is_left_alone() {
    // Its text says "overflow profile", which is wrong for a plan login.
    let line = msg::spend_limit_not_blocked(&n("cred"), "x");
    assert!(line.contains("overflow profile cred"), "{line}");
}

// --- the rotator reads the block as "no room" -------------------------------------

fn settings() -> Settings {
    Settings {
        session_at: 85,
        week_at: 90,
        margin: 5,
        upgrade_margin: 30,
        hold: 3600,
        interval: 600,
        overflow_wait: 1800,
        overflow_unknown_reset: false,
        target_week_max: 95,
        overflow_ignores_model_week: Default::default(),
        sign_in_end_margin: 7200,
        sign_in_end_alert_days: 3,
        models: Default::default(),
        credit_fallback: Default::default(),
        shared_live: Default::default(),
        approve_account_moves: true,
    }
}

fn healthy(session: f64, week: f64) -> Probed {
    Probed {
        reading: Reading::Measured { session, week },
        windows: Windows::default(),
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

fn cand(name: &str, p: &Probed) -> Measured {
    Measured {
        name: n(name),
        reading: p.reading,
        windows: p.windows.clone(),
        spend_limit: p.spend_limit,
        unknown: p.unknown,
        live_elsewhere: false,
    }
}

fn cycle(
    live: &str,
    live_p: &Probed,
    cands: &[Measured],
    blocks: &BTreeMap<String, OverflowBlock>,
    now: i64,
) -> Decision {
    let live_name = n(live);
    decide_overflow(&OverflowInput {
        settings: &settings(),
        live_name: Some(&live_name),
        live: live_p,
        candidates: cands,
        unmeasured_plan: &[],
        refused: &[],
        overflow: &[],
        blocks,
        platform_block: None,
        live_projected: None,
        regains_first: None,
        live_counted: false,
        swapped_at: None,
        now,
    })
    .decision
}

fn one_block(name: &str, until: i64) -> BTreeMap<String, OverflowBlock> {
    BTreeMap::from([(name.to_string(), spend(NOW - 60, until))])
}

#[test]
fn a_healthy_live_login_with_no_block_stays() {
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    assert_eq!(cycle("a", &live, &c, &BTreeMap::new(), NOW), Decision::Stay);
}

#[test]
fn a_blocked_live_login_swaps_to_a_login_with_room() {
    // The probe cannot see the spend limit, so the reading is healthy.
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    let d = cycle("a", &live, &c, &one_block("a", NOW + WEEK), NOW);
    assert!(
        matches!(&d, Decision::Swap { to, .. } if to.as_str() == "b"),
        "{d:?}"
    );
}

#[test]
fn a_blocked_candidate_is_not_chosen_even_with_the_most_room() {
    let live = healthy(90.0, 50.0);
    let c = [
        cand("blocked", &healthy(0.0, 0.0)),
        cand("free", &healthy(40.0, 40.0)),
    ];
    let d = cycle("a", &live, &c, &one_block("blocked", NOW + WEEK), NOW);
    assert!(
        matches!(&d, Decision::Swap { to, .. } if to.as_str() == "free"),
        "{d:?}"
    );
}

#[test]
fn the_blocked_login_is_chosen_again_only_after_its_reset() {
    let live = healthy(90.0, 50.0);
    let c = [cand("blocked", &healthy(0.0, 0.0))];
    let blocks = one_block("blocked", NOW + WEEK);
    let before = cycle("a", &live, &c, &blocks, NOW + WEEK - 1);
    assert!(
        !matches!(&before, Decision::Swap { to, .. } if to.as_str() == "blocked"),
        "{before:?}"
    );
    let after = cycle("a", &live, &c, &blocks, NOW + WEEK);
    assert!(
        matches!(&after, Decision::Swap { to, .. } if to.as_str() == "blocked"),
        "{after:?}"
    );
}

#[test]
fn an_expired_block_on_the_live_login_changes_nothing() {
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    let d = cycle("a", &live, &c, &one_block("a", NOW - 1), NOW);
    assert_eq!(d, Decision::Stay);
}

#[test]
fn a_blocked_live_login_with_no_login_to_go_to_alerts_and_does_not_panic() {
    let live = healthy(10.0, 10.0);
    let d = cycle("a", &live, &[], &one_block("a", NOW + WEEK), NOW);
    assert!(matches!(d, Decision::Alert | Decision::Stay), "{d:?}");
    assert!(!matches!(d, Decision::Swap { .. }));
}

#[test]
fn a_blocked_live_login_is_not_swapped_onto_another_blocked_login() {
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(0.0, 0.0))];
    let mut blocks = one_block("a", NOW + WEEK);
    blocks.insert("b".into(), spend(NOW - 60, NOW + WEEK));
    let d = cycle("a", &live, &c, &blocks, NOW);
    assert!(!matches!(d, Decision::Swap { .. }), "{d:?}");
}

#[test]
fn the_swap_off_a_blocked_login_is_not_held_by_the_swap_hold() {
    // The login cannot be used at all, so the usual hold after a swap
    // must not keep the cycle on it. (`swapped_at` is recent here.)
    let live_name = n("a");
    let live = healthy(10.0, 10.0);
    let c = [cand("b", &healthy(20.0, 20.0))];
    let blocks = one_block("a", NOW + WEEK);
    let d = decide_overflow(&OverflowInput {
        settings: &settings(),
        live_name: Some(&live_name),
        live: &live,
        candidates: &c,
        unmeasured_plan: &[],
        refused: &[],
        overflow: &[],
        blocks: &blocks,
        platform_block: None,
        live_projected: None,
        regains_first: None,
        live_counted: false,
        swapped_at: Some(NOW - 10),
        now: NOW,
    })
    .decision;
    assert!(
        matches!(&d, Decision::Swap { to, reason } if to.as_str() == "b" && *reason != Reason::OverflowIn),
        "{d:?}"
    );
}

// --- rotate status ----------------------------------------------------------------

fn ledger_with(blocks: &[(&str, i64)]) -> RotateLedger {
    let mut l = RotateLedger::default();
    for (name, until) in blocks {
        l.overflow_blocked
            .insert((*name).to_string(), spend(NOW - 60, *until));
    }
    l
}

#[test]
fn no_active_block_prints_a_dash() {
    let l = ledger_with(&[]);
    assert_eq!(blocked_logins_line(&[], Ok(Some(&l)), NOW), "-");
    assert_eq!(blocked_logins_line(&[], Ok(None), NOW), "-");
}

#[test]
fn an_active_block_is_listed_with_its_reset() {
    let l = ledger_with(&[("login-bf", NOW + WEEK)]);
    assert_eq!(
        blocked_logins_line(&[], Ok(Some(&l)), NOW),
        format!("login-bf (blocked until {})", timestamp(NOW + WEEK))
    );
}

#[test]
fn blocks_are_listed_in_name_order_and_expired_ones_are_left_out() {
    let l = ledger_with(&[("zed", NOW + DAY), ("amy", NOW + 2 * DAY), ("old", NOW - 1)]);
    assert_eq!(
        blocked_logins_line(&[], Ok(Some(&l)), NOW),
        format!(
            "amy (blocked until {}), zed (blocked until {})",
            timestamp(NOW + 2 * DAY),
            timestamp(NOW + DAY)
        )
    );
}

#[test]
fn a_login_the_overflow_field_already_shows_is_not_repeated() {
    let l = ledger_with(&[("cred", NOW + DAY), ("login-bf", NOW + WEEK)]);
    let shown = [n("cred")];
    assert_eq!(
        blocked_logins_line(&shown, Ok(Some(&l)), NOW),
        format!("login-bf (blocked until {})", timestamp(NOW + WEEK))
    );
    let only = ledger_with(&[("cred", NOW + DAY)]);
    assert_eq!(blocked_logins_line(&shown, Ok(Some(&only)), NOW), "-");
}

#[test]
fn an_unreadable_ledger_prints_a_dash_without_the_overflow_suffix() {
    let e = ProfileError::RotateInconsistent("x".into());
    let line = blocked_logins_line(&[], Err(&e), NOW);
    assert_eq!(line, "-");
    assert!(!line.contains("blocks unknown"));
}
