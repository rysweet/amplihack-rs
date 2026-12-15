//! Issue #3771: a hand `profile switch` that moves a login writes the swap
//! record the limit-resume hook waits on, so a session stopped on a usage
//! limit before the switch resumes as it does after a rotator swap. Before
//! the fix the switch wrote only the ledger's last cycle, which no waiting
//! hook watches, and those waits logged nothing until a person typed.
//!
//! Each test runs the real switch on the `tests_swap.rs` fixture, then
//! judges the record it wrote with the hook's own rule, `judge_model_at`,
//! for a session that stopped before the switch.

use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::rotate::ledger::high_water::HighWater;
use crate::commands::profile::rotate::plan_room::no_room::NoRoom;
use crate::commands::profile::rotate::switch::Switched;
use crate::commands::profile::rotate::tests_swap::{Env, env, n};
use crate::commands::profile::rotate::tests_switch::switch;
use amplihack_utils::rotator_status::swap_record::{
    Judgement, SwapReading, SwapRecord, judge_model_at, parse_swap,
};
use std::fs;

/// The record a rotator swap left before the stop: what the hook saw when
/// it started.
fn earlier_swap(e: &Env, t: i64) -> SwapRecord {
    let r = SwapRecord {
        from_org: None,
        to_org: None,
        affinity: None,
        seq: 4,
        live_login: "work".into(),
        from_login: "spare".into(),
        swapped_at: t,
        reading: SwapReading {
            session: 10,
            week: 20,
            measured_at: t,
        },
        overflow: None,
        no_room_models: Vec::new(),
        rotator_plan_move: false,
        rotator_credit_move: false,
    };
    e.rs.write("swap.json", &serde_json::to_vec(&r).unwrap())
        .unwrap();
    r
}

fn written(e: &Env) -> Option<SwapRecord> {
    let raw = fs::read(e.rs.dir.join("swap.json")).ok()?;
    parse_swap(&raw, now() + 1)
}

/// A session that stopped `ago` seconds before now and whose hook started a
/// second later, judged against the record on disk.
fn judge(e: &Env, snapshot: &SwapRecord, ago: i64) -> Judgement {
    let stop = now() - ago;
    let r = written(e).expect("the switch wrote a swap record");
    judge_model_at(Some(snapshot), &r, stop + 1, Some(stop), None, None)
}

fn with_ledger(
    e: &Env,
    f: impl FnOnce(&mut crate::commands::profile::rotate::ledger::RotateLedger),
) {
    let mut l = e.rs.load_ledger().unwrap().unwrap_or_default();
    f(&mut l);
    e.rs.save_ledger(&l).unwrap();
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_onto_a_login_with_room_resumes_a_session_stopped_before_it() {
    let e = env();
    let before = earlier_swap(&e, now() - 600);
    assert_eq!(
        switch(&e, "spare").unwrap(),
        Switched::Moved {
            from: n("work"),
            to: n("spare")
        }
    );
    let r = written(&e).expect("a swap record");
    assert_eq!(
        (r.from_login.as_str(), r.live_login.as_str()),
        ("work", "spare")
    );
    assert_eq!(
        r.seq,
        before.seq + 1,
        "the switch follows the rotator's seq"
    );
    assert!(
        r.has_room(),
        "a login the ledger knows nothing against has room"
    );
    assert_eq!(r.affinity, None, "a hand switch has no organisation rule");
    assert!(
        !r.rotator_plan_move,
        "the move-resume hook never acts on a hand switch"
    );
    assert_eq!(judge(&e, &before, 90), Judgement::Resume);
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_onto_a_login_the_ledger_holds_full_does_not_resume() {
    let e = env();
    let before = earlier_swap(&e, now() - 600);
    let t = now();
    with_ledger(&e, |l| {
        l.no_room = Some(NoRoom {
            at: t - 60,
            until: t + 600,
            profiles: vec!["spare".into()],
        });
    });
    switch(&e, "spare").unwrap();
    let r = written(&e).expect("a swap record");
    assert_eq!((r.reading.session, r.reading.week), (100, 100));
    assert_eq!(judge(&e, &before, 90), Judgement::NoRoom);
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_records_the_login_s_high_water_peak() {
    let e = env();
    let before = earlier_swap(&e, now() - 600);
    let resets = now() + 3600;
    let peaks: HighWater = serde_json::from_value(serde_json::json!({
        "spare": {
            "session": {"used": 100.0, "resets_at": resets},
            "aggregate_week": {"used": 41.2, "resets_at": resets + 86_400}
        }
    }))
    .unwrap();
    with_ledger(&e, |l| l.high_water = peaks);
    switch(&e, "spare").unwrap();
    let r = written(&e).expect("a swap record");
    assert_eq!((r.reading.session, r.reading.week), (100, 42));
    assert_eq!(judge(&e, &before, 90), Judgement::NoRoom);
}

#[cfg(target_os = "linux")]
#[test]
fn a_session_stopped_after_the_switch_is_not_resumed_by_it() {
    let e = env();
    let before = earlier_swap(&e, now() - 600);
    switch(&e, "spare").unwrap();
    let r = written(&e).expect("a swap record");
    // The hook started after the switch and saw its record as the snapshot.
    let stop = r.swapped_at + 30;
    assert_eq!(
        judge_model_at(Some(&r), &r, stop + 1, Some(stop), None, None),
        Judgement::Same
    );
    assert_ne!(r, before);
}

#[cfg(target_os = "linux")]
#[test]
fn switching_to_the_live_login_writes_no_swap_record() {
    let e = env();
    assert_eq!(
        switch(&e, "work").unwrap(),
        Switched::AlreadyLive(n("work"))
    );
    assert!(
        !e.rs.dir.join("swap.json").exists(),
        "nothing moved, so there is no swap to resume on"
    );
}
