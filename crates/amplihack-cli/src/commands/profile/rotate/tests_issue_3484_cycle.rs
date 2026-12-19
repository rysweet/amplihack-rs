//! Issue #3484: a swap onto a marked overflow profile writes the swap
//! record, with `overflow` giving the target's tier and whether a spend
//! block stood on it, and the limit-resume hook's rule resumes a stopped
//! session on such a record unless a block stood.
//!
//! The cycle tests run the real `run_cycle` on the #1804 cycle fixture: a
//! private HOME and profile root under the test's temporary folder, `work`
//! live and out of room, `team-credits` marked at tier 2, `more-credits` at
//! tier 3 and `api-key` at the API-key tier. The usage source is a stand-in
//! (`Ctx.measure`) that calls the real decision. Its per-token reading of a
//! credit profile is a fake probe at 0% of the session and 100% of the plan
//! week with no spend limit, which is what a credit profile in use reads.
//! The earliest plan reset is four hours away, beyond `--overflow-wait 300`.
//!
//! The record is read as the hook reads it (`parse_swap`, `judge_at`), and as
//! a hook built before the field reads it: a copy of the earlier schema and
//! its room rule. No test pins wording, a time or a retry count.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::{Probed, Reading, Win, Windows};
use super::super::identify::LiveId;
use super::super::ledger::{KEY_EXHAUSTED, OverflowBlock, RotateLedger, RotateState};
use super::super::log::Sink;
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::swap_record::{RotatorMove, after_swap};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{ino_at, login, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use amplihack_utils::rotator_status::swap_record::{
    Judgement, OverflowTarget, SwapRecord, judge_at, parse_swap,
};
use std::fs;

const MORE: &str = "more-credits";
const KEY: &str = "api-key";

fn probed(reading: Reading, session: f64, week: f64, spend_limit: bool) -> Probed {
    let reset = Some(now() + 4 * 3600);
    let win = |used| {
        Some(Win {
            used,
            resets_at: reset,
        })
    };
    Probed {
        reading,
        windows: Windows {
            session: win(session),
            week: win(week),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: false,
        },
        spend_limit,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// The fake per-token probe of a credit profile: 0% of the session, 100%
/// of the plan week, and a spend limit only when `spent`.
fn per_token(spent: bool) -> Probed {
    let full_week = Reading::Exhausted {
        session: Some(0.0),
        week: Some(100.0),
    };
    probed(full_week, 0.0, 100.0, spent)
}

/// `work` out of room with both credit profiles usable while `work` is
/// live. Once `team-credits` is live, its probe reports the spend limit.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let on_work = snap.live == LiveId::Known(n(WORK));
    let work = probed(Reading::EXHAUSTED, 100.0, 40.0, false);
    let (live, mut others) = if on_work {
        (work, vec![(n(CREDITS), per_token(false))])
    } else {
        (per_token(true), vec![(n(WORK), work)])
    };
    others.push((n(MORE), per_token(false)));
    others.push((n(KEY), Probed::platform()));
    decide_measured(ctx, snap, live, others, now())
}

/// The #1804 credit fixture with `more-credits` stored and marked at tier 3.
fn fleet() -> Fx {
    let f = fx_credits();
    f.store.add(&n(MORE)).unwrap();
    let account = serde_json::json!({"oauthAccount": {"accountUuid": "u-more"}});
    private(
        &f.root.join(MORE).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(MORE).join(CREDS));
    private(
        &f.root.join(".auto-switch"),
        "enabled=off\noverflow=team-credits:2,more-credits:3,api-key\n",
    );
    f
}

fn cycle(f: &Fx) -> CycleOutcome {
    let mut c = f.ctx(|_| panic!("no login check for a credit profile"));
    c.measure = Some(measure);
    c.settings.overflow_wait = 300;
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    got
}

fn raw_record(rs: &RotateState) -> Vec<u8> {
    fs::read(rs.dir.join("swap.json")).expect("a swap record")
}

fn on_disk(rs: &RotateState) -> SwapRecord {
    parse_swap(&raw_record(rs), now() + 1).expect("the hook parses the record")
}

/// The hook's decision for a session that stopped before the record's swap
/// and whose hook saw no record when it started.
fn judged(r: &SwapRecord) -> Judgement {
    let start = r.swapped_at - 10;
    judge_at(None, r, start, Some(start - 2), None)
}

fn unblocked(tier: u8) -> Option<OverflowTarget> {
    Some(OverflowTarget {
        tier,
        spend_block: false,
    })
}

/// The record as a hook built before issue #3484 reads it: the earlier
/// schema, which has no `overflow` field, and the earlier room rule.
#[derive(serde::Deserialize)]
struct OlderRecord {
    seq: u64,
    live_login: String,
    from_login: String,
    swapped_at: i64,
    reading: OlderReading,
}

#[derive(serde::Deserialize)]
struct OlderReading {
    session: u8,
    week: u8,
    measured_at: i64,
}

/// Whether a hook built before issue #3484 resumes on `raw`. It panics
/// where that hook would fail.
fn older_hook_resumes(raw: &[u8]) -> bool {
    let r: OlderRecord = serde_json::from_slice(raw).expect("an older hook parses the record");
    assert!(r.seq >= 1 && r.swapped_at > 0 && r.reading.measured_at > 0);
    assert!(!r.live_login.is_empty() && !r.from_login.is_empty());
    r.reading.session < 100 && r.reading.week < 100
}

#[cfg(target_os = "linux")]
#[test]
fn an_overflow_in_cycle_writes_a_record_the_hook_resumes_on() {
    let f = fleet();
    let credits_login = ino_at(&f.root.join(CREDITS).join(CREDS));
    cycle(&f);
    assert_eq!(f.home_login(), credits_login, "{:?}", f.logged());
    let r = on_disk(&f.rs);
    assert_eq!(
        (r.from_login.as_str(), r.live_login.as_str()),
        (WORK, CREDITS)
    );
    assert_eq!(r.overflow, unblocked(2));
    assert_eq!((r.reading.session, r.reading.week), (0, 100));
    assert!(r.has_room());
    assert_eq!(judged(&r), Judgement::Resume);
}

#[cfg(target_os = "linux")]
#[test]
fn a_move_from_one_overflow_profile_to_another_writes_the_record() {
    let f = fleet();
    let more_login = ino_at(&f.root.join(MORE).join(CREDS));
    cycle(&f);
    let first = on_disk(&f.rs);
    // Issue #3627: a declined call, not the spend reading, blocks the live
    // credit login, and the next cycle moves on.
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    let block = OverflowBlock::spend_limit(now() - 60);
    l.overflow_blocked.insert(CREDITS.into(), block);
    f.rs.save_ledger(&l).unwrap();
    cycle(&f);
    assert_eq!(f.home_login(), more_login, "{:?}", f.logged());
    let r = on_disk(&f.rs);
    assert_eq!(
        (r.from_login.as_str(), r.live_login.as_str()),
        (CREDITS, MORE)
    );
    assert_eq!(r.overflow, unblocked(3));
    assert_eq!(r.seq, first.seq + 1);
    assert_eq!(judged(&r), Judgement::Resume);
}

#[cfg(target_os = "linux")]
#[test]
fn the_same_record_with_a_spend_block_on_the_target_is_no_room() {
    let f = fleet();
    cycle(&f);
    let mut v: serde_json::Value = serde_json::from_slice(&raw_record(&f.rs)).unwrap();
    v["overflow"]["spend_block"] = true.into();
    let r = parse_swap(&serde_json::to_vec(&v).unwrap(), now() + 1).unwrap();
    assert!(!r.has_room());
    assert_eq!(judged(&r), Judgement::NoRoom);
}

#[cfg(target_os = "linux")]
#[test]
fn an_older_hook_reads_the_new_record_and_waits() {
    let f = fleet();
    cycle(&f);
    let raw = raw_record(&f.rs);
    assert!(raw.len() < 4096);
    assert!(
        !older_hook_resumes(&raw),
        "100% of the plan week reads as no room"
    );
}

// ── after_swap with a ledger written by the test ─────────────────────────

const T: i64 = 1_792_592_000;

/// A rotate dir whose ledger shows `live` live, with `blocks` standing on
/// profiles and the API-key block standing when `key_blocked`.
fn ledger_with(live: &str, blocks: &[&str], key_blocked: bool) -> (tempfile::TempDir, RotateState) {
    let tmp = tempfile::tempdir().unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    let block = || OverflowBlock {
        model: None,
        at: T - 60,
        until: T + 3600,
        reason: "spend_limit".into(),
        kind: None,
    };
    rs.save_ledger(&RotateLedger {
        live: Some(live.into()),
        overflow_blocked: blocks.iter().map(|b| (b.to_string(), block())).collect(),
        platform_block: key_blocked.then(|| OverflowBlock::key(KEY_EXHAUSTED, T - 60, T + 3600)),
        ..RotateLedger::default()
    })
    .unwrap();
    (tmp, rs)
}

fn record_after(rs: &RotateState, to: &str, reading: Option<Reading>, tier: Option<u8>) {
    let others: Vec<(ProfileName, Reading)> = reading.map(|r| (n(to), r)).into_iter().collect();
    let mut quiet = Sink::new(None, false, false);
    after_swap(
        rs,
        &mut quiet,
        &n(WORK),
        &n(to),
        &others,
        T - 30,
        T,
        (None, None),
        tier,
        (None, 90),
        RotatorMove::None,
    );
}

fn credits_reading() -> Reading {
    per_token(false).reading
}

#[test]
fn a_standing_spend_block_on_the_target_is_recorded_and_is_no_room() {
    let (_tmp, rs) = ledger_with(CREDITS, &[CREDITS], false);
    record_after(&rs, CREDITS, Some(credits_reading()), Some(2));
    let r = parse_swap(&raw_record(&rs), T).unwrap();
    let blocked = Some(OverflowTarget {
        tier: 2,
        spend_block: true,
    });
    assert_eq!(r.overflow, blocked);
    assert_eq!(judged(&r), Judgement::NoRoom);
    assert!(!older_hook_resumes(&raw_record(&rs)));
}

#[test]
fn the_api_key_block_is_recorded_for_the_api_key_profile_only() {
    let platform = Reading::Measured {
        session: 0.0,
        week: 0.0,
    };
    let (_tmp, rs) = ledger_with(KEY, &[], true);
    record_after(&rs, KEY, Some(platform), Some(PLATFORM_TIER));
    let r = parse_swap(&raw_record(&rs), T).unwrap();
    assert_eq!(r.overflow.map(|o| o.spend_block), Some(true));
    assert_eq!(judged(&r), Judgement::NoRoom);
    let (_tmp, rs) = ledger_with(CREDITS, &[], true);
    record_after(&rs, CREDITS, Some(credits_reading()), Some(2));
    assert_eq!(
        parse_swap(&raw_record(&rs), T).unwrap().overflow,
        unblocked(2)
    );
    let (_tmp, rs) = ledger_with(KEY, &[], false);
    record_after(&rs, KEY, Some(platform), Some(PLATFORM_TIER));
    let raw = raw_record(&rs);
    let r = parse_swap(&raw, T).unwrap();
    assert_eq!(r.overflow, unblocked(PLATFORM_TIER));
    assert_eq!(judged(&r), Judgement::Resume);
    assert!(older_hook_resumes(&raw), "0% on both windows, as before");
}

#[test]
fn an_unknown_figure_of_a_marked_target_is_written_as_full() {
    let cases = [
        (None, (100, 100)),
        (Some(Reading::Failed), (100, 100)),
        (
            Some(Reading::Exhausted {
                session: None,
                week: Some(100.0),
            }),
            (100, 100),
        ),
        (
            Some(Reading::Measured {
                session: f64::NAN,
                week: 20.0,
            }),
            (100, 20),
        ),
    ];
    for (reading, want) in cases {
        let (_tmp, rs) = ledger_with(CREDITS, &[], false);
        record_after(&rs, CREDITS, reading, Some(2));
        let raw = raw_record(&rs);
        let r = parse_swap(&raw, T).unwrap();
        assert_eq!((r.reading.session, r.reading.week), want, "{reading:?}");
        assert_eq!(judged(&r), Judgement::Resume, "{reading:?}");
        assert!(!older_hook_resumes(&raw), "{reading:?}");
    }
}

#[test]
fn a_plan_login_swap_is_recorded_whether_measured_or_not() {
    let (_tmp, rs) = ledger_with(CREDITS, &[CREDITS], false);
    // Issue #3798: a plan target that is not measured is still recorded,
    // its unknown week as 100.
    record_after(&rs, CREDITS, Some(credits_reading()), None);
    let r = parse_swap(&raw_record(&rs), T).unwrap();
    assert_eq!((r.reading.session, r.reading.week), (0, 100));
    assert_eq!(judged(&r), Judgement::NoRoom);
    let full_week = Reading::Measured {
        session: 10.0,
        week: 100.0,
    };
    record_after(&rs, CREDITS, Some(full_week), None);
    let raw = raw_record(&rs);
    let v: serde_json::Value = serde_json::from_slice(&raw).unwrap();
    assert!(v.get("overflow").is_none(), "{v}");
    let r = parse_swap(&raw, T).unwrap();
    assert_eq!(judged(&r), Judgement::NoRoom);
    let room = Reading::Measured {
        session: 10.0,
        week: 40.0,
    };
    record_after(&rs, CREDITS, Some(room), None);
    let r = parse_swap(&raw_record(&rs), T).unwrap();
    assert_eq!((r.overflow, judged(&r)), (None, Judgement::Resume));
}
