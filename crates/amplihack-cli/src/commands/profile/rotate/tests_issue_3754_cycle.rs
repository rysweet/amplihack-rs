//! Issue #3754: a cycle that leaves a marked overflow profile live records
//! its room (`last_cycle.live_room`) as whether a spend block stands on it,
//! by the swap record's own test (`swap_record::spend_blocked`, #3484), and
//! not from its plan figures, which a credit profile in use reads at 100%.
//!
//! Before the fix a move onto a credit profile with no block recorded
//! `live_room: false`, so a step's usage-limit wait read the swap as a move
//! onto a full login and was never woken by it.
//!
//! The bit is pinned twice. The cycle tests run the real `run_cycle` on the #1804 credit fixture: `work`
//! live and out of room, `team-credits` marked at tier 2, `more-credits` at
//! tier 3 and `api-key` at the API-key tier. The usage source is a stand-in
//! that calls the real decision; a credit profile reads 0% of the session
//! and 100% of the plan week, as one in use does. The decision never leaves
//! a credit profile live under a standing block (it moves off, tag `out`),
//! so the block case is pinned on [`Done::live_room`] itself, with a real
//! snapshot of the same fixture and a ledger the test writes. Nothing reads
//! a real login, starts `claude` or uses the network.
//!
//! Wired from `cycle_record.rs`, so the tests can reach the private
//! `Done::live_room`.

use super::super::super::decide::{Probed, Reading, Win, Windows};
use super::super::super::identify::LiveId;
use super::super::super::ledger::{KEY_EXHAUSTED, OverflowBlock, RotateLedger};
use super::super::super::observe::{Measurement, Snap, decide_measured, snapshot};
use super::super::super::overflow::Tag;
use super::super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::super::tests_swap::{login, private};
use super::super::{Ctx, CycleOutcome, Mode, run_cycle};
use super::Done;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use std::fs;

const MORE: &str = "more-credits";
const KEY: &str = "api-key";

fn probed(reading: Reading, session: f64, week: f64) -> Probed {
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
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// A credit profile in use: 0% of the session, 100% of the plan week, no
/// spend limit in the reading.
fn per_token() -> Probed {
    let full_week = Reading::Exhausted {
        session: Some(0.0),
        week: Some(100.0),
    };
    probed(full_week, 0.0, 100.0)
}

/// `work` out of room whichever login is live; every credit profile reads
/// as one in use, with no spend limit.
fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let work = probed(Reading::EXHAUSTED, 100.0, 40.0);
    let on_work = snap.live == LiveId::Known(n(WORK));
    let (live, mut others) = if on_work {
        (work, vec![(n(CREDITS), per_token())])
    } else {
        (per_token(), vec![(n(WORK), work)])
    };
    others.push((n(MORE), per_token()));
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
    run_cycle(&mut c, Mode::Watch).unwrap()
}

/// `(live, last_cycle.outcome, last_cycle.overflow, last_cycle.live_room)`
/// of the ledger on disk.
fn last_cycle(f: &Fx) -> (String, String, String, Option<bool>) {
    let raw = fs::read_to_string(&f.rs.ledger).expect("the cycle wrote a ledger");
    let v: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let s = |x: &serde_json::Value| x.as_str().unwrap_or("").to_string();
    let c = &v["last_cycle"];
    (
        s(&v["live"]),
        s(&c["outcome"]),
        s(&c["overflow"]),
        c["live_room"].as_bool(),
    )
}

#[cfg(target_os = "linux")]
#[test]
fn a_move_onto_a_credit_profile_with_no_block_records_room() {
    let f = fleet();
    assert_eq!(cycle(&f), CycleOutcome::Swapped, "{:?}", f.logged());
    let (live, outcome, tag, room) = last_cycle(&f);
    assert_eq!(
        (live.as_str(), outcome.as_str(), tag.as_str()),
        (CREDITS, "swapped", "in")
    );
    assert_eq!(room, Some(true), "{:?}", f.logged());
}

#[cfg(target_os = "linux")]
#[test]
fn a_stay_on_a_credit_profile_with_no_block_records_room() {
    let f = fleet();
    cycle(&f);
    // Every other marked profile blocked, so the stay is the decision.
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    l.overflow_blocked
        .insert(MORE.into(), OverflowBlock::spend_limit(now() - 60));
    l.platform_block = Some(OverflowBlock::key(KEY_EXHAUSTED, now() - 60, now() + 3600));
    f.rs.save_ledger(&l).unwrap();
    cycle(&f);
    let (live, outcome, tag, room) = last_cycle(&f);
    assert_eq!(
        (live.as_str(), outcome.as_str(), tag.as_str()),
        (CREDITS, "stayed", "on"),
        "{:?}",
        f.logged()
    );
    assert_eq!(room, Some(true), "{:?}", f.logged());
}

// ── Done::live_room, with the ledger the test writes ─────────────────────

/// `Done::live_room` for a cycle on the fixture's own snapshot with `tag`,
/// having swapped `work` -> `team-credits` when `swapped`, and otherwise
/// leaving the snapshot's live login in place, judged against `l`.
fn live_room(f: &Fx, tag: Tag, swapped: bool, l: &RotateLedger) -> Option<bool> {
    let ctx = f.ctx(|_| panic!("no login check"));
    let snap = snapshot(&ctx, &State::new(ctx.store.root()).unwrap()).unwrap();
    let full_week = per_token().reading;
    let others = vec![(n(WORK), Reading::EXHAUSTED), (n(CREDITS), full_week)];
    let moved: [ProfileName; 2] = [n(CREDITS), n(WORK)];
    let t = now();
    let d = Done {
        outcome: if swapped {
            CycleOutcome::Swapped
        } else {
            CycleOutcome::Stayed
        },
        first: &snap,
        live: &full_week,
        others: &others,
        used: &others,
        probed: None,
        measured_at: t,
        t,
        tag: Some(tag),
        swapped: swapped.then_some(&moved),
        swapped_at: t,
        on_credit: false,
    };
    d.live_room(l, ctx.settings.session_at)
}

fn blocked_on(name: &str) -> RotateLedger {
    let mut l = RotateLedger::default();
    l.overflow_blocked
        .insert(name.into(), OverflowBlock::spend_limit(now() - 60));
    l
}

#[cfg(target_os = "linux")]
#[test]
fn a_move_onto_a_credit_profile_under_a_standing_block_records_no_room() {
    let f = fleet();
    let open = RotateLedger::default();
    assert_eq!(live_room(&f, Tag::In, true, &open), Some(true));
    assert_eq!(
        live_room(&f, Tag::In, true, &blocked_on(CREDITS)),
        Some(false)
    );
    // A block on another profile is not this one's.
    assert_eq!(live_room(&f, Tag::In, true, &blocked_on(MORE)), Some(true));
}

#[cfg(target_os = "linux")]
#[test]
fn a_stay_on_a_credit_profile_under_a_standing_block_records_no_room() {
    let f = fleet();
    cycle(&f);
    let open = RotateLedger::default();
    assert_eq!(live_room(&f, Tag::On, false, &open), Some(true));
    assert_eq!(
        live_room(&f, Tag::On, false, &blocked_on(CREDITS)),
        Some(false)
    );
    // An expired block no longer stands.
    let mut l = RotateLedger::default();
    let mut gone = OverflowBlock::spend_limit(now() - 7200);
    gone.until = now() - 60;
    l.overflow_blocked.insert(CREDITS.into(), gone);
    assert_eq!(live_room(&f, Tag::On, false, &l), Some(true));
}

/// A move off a credit profile, and every cycle with no overflow tag,
/// keep the plan rule: the credit profile's 100% week is no room.
#[cfg(target_os = "linux")]
#[test]
fn a_cycle_that_leaves_no_credit_profile_live_keeps_the_plan_rule() {
    let f = fleet();
    cycle(&f);
    let open = RotateLedger::default();
    assert_eq!(live_room(&f, Tag::Out, false, &open), Some(false));
}
