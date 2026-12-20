//! Issue #3981, after the block on the pinned login has ended: the pin then
//! holds the host on whatever login the cycle moved to, which nobody pinned
//! and no held cycle measures. A standing block on that live login releases
//! the pin as a block on the pinned login does, and `rotate status` names the
//! live login whenever it is not the pinned one. Session and week blocks
//! (a window at 100%, which the issue names) release the pin too.
//!
//! The cycle test reuses the fixture and stubs of `tests_issue_3981_cycle`.

use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::decide::target_msg::utc_minute;
use super::super::decide::{Decision, Reading, Reason};
use super::super::ledger::OverflowBlock;
use super::super::log::{Sink, msg};
use super::super::observe::{Measurement, Snap};
use super::super::pin::{self, Gate, PinState};
use super::super::step_block::handoff;
use super::super::tests_swap::{env, ino_at, n};
use super::tests_issue_3981_cycle::{
    SPAN, ctx, hand_on_block, log, move_to_work, pin_file, pinned_on_credit_login,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// The decision with `work` live and spent and `spare` (its block over)
/// with room: move back onto `spare`.
fn move_to_spare() -> Measurement {
    let mut m = move_to_work();
    m.others = vec![(
        n("spare"),
        Reading::Measured {
            session: 10.0,
            week: 10.0,
        },
    )];
    m.decision = Decision::Swap {
        to: n("spare"),
        reason: Reason::Threshold,
    };
    m.tag = None;
    m
}

static E_CLOCK: AtomicI64 = AtomicI64::new(0);
static E_MEASURED: AtomicUsize = AtomicUsize::new(0);

fn e_clock() -> i64 {
    E_CLOCK.load(Ordering::SeqCst)
}

fn e_measure(_: &super::super::cycle::Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    match E_MEASURED.fetch_add(1, Ordering::SeqCst) {
        0 => Ok(move_to_work()),
        _ => Ok(move_to_spare()),
    }
}

#[test]
fn a_block_on_the_live_login_the_pin_holds_releases_the_pin() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    E_CLOCK.store(t0, Ordering::SeqCst);
    let until = hand_on_block(&e, t0);
    let mut c = ctx(&e, e_measure, e_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log(&e)
    );
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login is live");

    // The block on spare ends: the pin holds the host on work, which it
    // does not name, and status says so.
    E_CLOCK.store(until, Ordering::SeqCst);
    assert_eq!(run_cycle(&mut c, Mode::Watch).unwrap(), CycleOutcome::Held);
    assert_eq!(E_MEASURED.load(Ordering::SeqCst), 1);
    assert_eq!(
        pin::status_line(
            &pin::read(&e.rs),
            Some(&n("work")),
            &pin::blocks(&e.rs, &pin::read(&e.rs), Some(&n("work")), until),
            until
        )
        .as_deref(),
        Some("hold: spare (holding live login work, not spare)")
    );

    // A step meets work's session limit: the next cycle must measure.
    let work_until = until + SPAN;
    assert!(handoff::hand_on(
        &e.rs,
        &n("work"),
        until,
        work_until,
        LimitKind::Session
    ));
    handoff::apply_pending(&e.rs, until, &mut Sink::new(None, false, false));
    let blocks = pin::blocks(&e.rs, &pin::read(&e.rs), Some(&n("work")), until);
    let line = pin::live_blocked_line(&n("spare"), &n("work"), work_until, "session limit");
    assert_eq!(
        pin::gate(&pin::read(&e.rs), Some(&n("work")), &blocks, until),
        Gate::Ignored(line.clone())
    );
    assert_eq!(
        pin::status_line(&pin::read(&e.rs), Some(&n("work")), &blocks, until).unwrap(),
        format!(
            "hold: spare (live login work; not followed while work is blocked until {})",
            utc_minute(work_until)
        )
    );
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "the cycle measures and moves off the blocked live login: {}",
        log(&e)
    );
    assert_eq!(E_MEASURED.load(Ordering::SeqCst), 2, "measured again");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live again");
    assert!(log(&e).contains(&line), "{}", log(&e));
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
}

fn step_block(kind: &str, at: i64, until: i64) -> OverflowBlock {
    OverflowBlock {
        model: None,
        at,
        until,
        reason: kind.to_string(),
        kind: Some(kind.to_string()),
    }
}

#[test]
fn session_and_week_blocks_on_the_pinned_login_are_not_followed() {
    let pinned = PinState::Pinned(n("spare"));
    for (kind, label) in [
        ("session_limit", "session limit"),
        ("week_limit", "week limit"),
    ] {
        let blocks = BTreeMap::from([("spare".to_string(), step_block(kind, 100, 200))]);
        assert_eq!(
            pin::gate(&pinned, Some(&n("spare")), &blocks, 150),
            Gate::Ignored(msg::pin_blocked(&n("spare"), 200, label)),
            "{kind}"
        );
        assert_eq!(
            pin::gate(&pinned, Some(&n("spare")), &blocks, 200),
            Gate::Held(msg::held(&n("spare"))),
            "{kind}: held again at the block's end"
        );
    }
}

#[test]
fn the_pin_gate_reads_the_live_login_only_when_it_is_another_profile() {
    let pinned = PinState::Pinned(n("spare"));
    let on_work = BTreeMap::from([("work".to_string(), step_block("session_limit", 100, 200))]);
    // A block on some login the pin does not hold changes nothing.
    assert_eq!(
        pin::gate(&pinned, Some(&n("spare")), &on_work, 150),
        Gate::Held(msg::held(&n("spare")))
    );
    assert_eq!(
        pin::gate(&pinned, None, &on_work, 150),
        Gate::Held(msg::held(&n("spare")))
    );
    // The live login is blocked: not followed, naming it.
    assert_eq!(
        pin::gate(&pinned, Some(&n("work")), &on_work, 150),
        Gate::Ignored(pin::live_blocked_line(
            &n("spare"),
            &n("work"),
            200,
            "session limit"
        ))
    );
    // A block on the pinned login is named first.
    let both = BTreeMap::from([
        ("work".to_string(), step_block("session_limit", 100, 200)),
        ("spare".to_string(), step_block("spend_limit", 100, 300)),
    ]);
    assert_eq!(
        pin::gate(&pinned, Some(&n("work")), &both, 150),
        Gate::Ignored(msg::pin_blocked(&n("spare"), 300, "spend limit"))
    );
    // Unblocked and drifted: held, and status names the live login.
    assert_eq!(
        pin::gate(&pinned, Some(&n("work")), &BTreeMap::new(), 150),
        Gate::Held(msg::held(&n("spare")))
    );
    assert_eq!(
        pin::status_line(&pinned, Some(&n("work")), &BTreeMap::new(), 150).as_deref(),
        Some("hold: spare (holding live login work, not spare)")
    );
}

/// `rotate status` gives the pin gate the login identified in `~/.claude`,
/// as the cycle does, so after a hand change its `hold:` line and the cycle
/// agree. The ledger's record is used only when nothing is identified.
#[test]
fn status_uses_the_identified_live_login_before_the_ledger_record() {
    use super::super::identify::LiveId;
    let known = LiveId::Known(n("work"));
    assert_eq!(
        pin::status_live(Some(&known), Some("spare")),
        Some(n("work"))
    );
    let hand = LiveId::HandChanged(n("work"));
    assert_eq!(
        pin::status_live(Some(&hand), Some("spare")),
        Some(n("work"))
    );
    assert_eq!(
        pin::status_live(Some(&LiveId::Adopt), Some("spare")),
        Some(n("spare"))
    );
    assert_eq!(pin::status_live(None, Some("spare")), Some(n("spare")));
    assert_eq!(pin::status_live(None, None), None);
    assert_eq!(pin::status_live(None, Some("../bad")), None);
}
