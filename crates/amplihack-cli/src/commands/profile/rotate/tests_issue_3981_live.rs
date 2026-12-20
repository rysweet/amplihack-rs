//! Issue #3981, after the pinned login can serve again: the pin then holds
//! the host on whatever login the cycle moved to, which nobody pinned and no
//! held cycle measures. A limit on that live login releases the pin as one on
//! the pinned login does, and `rotate status` names the live login whenever
//! it is not the pinned one. Session and week limits (a window at 100%,
//! which the issue names) release the pin too. Issue #3997: a limit a step
//! meets is a one-time event the next cycle reads.
//!
//! The cycle test reuses the fixture and stubs of `tests_issue_3981_cycle`.

use super::super::cycle::{CycleOutcome, Mode, run_cycle};
use super::super::decide::{Decision, Reading, Reason};
use super::super::log::msg;
use super::super::observe::{Measurement, Snap};
use super::super::pin::{self, Gate, PinState, Unserving};
use super::super::spend_blocks::{SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT};
use super::super::step_block::handoff;
use super::super::tests_swap::{env, ino_at, n};
use super::tests_issue_3981_cycle::{
    ctx, hand_on_event, handoffs_left, log, move_to_work, pin_file, pinned_on_credit_login,
};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};

/// The decision with `work` live and spent and `spare` with room: move back
/// onto `spare`.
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
fn a_limit_event_on_the_live_login_the_pin_holds_releases_the_pin() {
    let e = env();
    pinned_on_credit_login(&e);
    let before = pin_file(&e);
    let t0 = now();
    E_CLOCK.store(t0, Ordering::SeqCst);
    hand_on_event(&e, t0);
    let mut c = ctx(&e, e_measure, e_clock);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "{}",
        log(&e)
    );
    assert_eq!(ino_at(&e.live()), Some(e.l), "work's login is live");

    // The next cycle has no event: the pin holds the host on work, which it
    // does not name, and status says so.
    assert_eq!(run_cycle(&mut c, Mode::Watch).unwrap(), CycleOutcome::Held);
    assert_eq!(E_MEASURED.load(Ordering::SeqCst), 1);
    let state = pin::read(&e.rs);
    let none = BTreeMap::new();
    let out = pin::unserving(&e.rs, &state, Some(&n("work")), &none, t0);
    assert_eq!(
        pin::status_line(&state, Some(&n("work")), &out).as_deref(),
        Some("hold: spare (holding live login work, not spare)")
    );

    // A step meets work's session limit: the next cycle must measure.
    assert!(handoff::hand_on(&e.rs, &n("work"), t0, None, SESSION_LIMIT));
    let limited = BTreeMap::from([(n("work"), SESSION_LIMIT)]);
    let out = pin::unserving(&e.rs, &state, Some(&n("work")), &limited, t0);
    let line = pin::not_followed_line(&n("spare"), &n("work"), (SESSION_LIMIT, None));
    assert_eq!(
        pin::gate(&state, Some(&n("work")), &out),
        Gate::Ignored(line.clone())
    );
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped,
        "the cycle measures and moves off the live login with no room: {}",
        log(&e)
    );
    assert_eq!(E_MEASURED.load(Ordering::SeqCst), 2, "measured again");
    assert_eq!(ino_at(&e.live()), Some(e.t), "spare's login is live again");
    assert!(log(&e).contains(&line), "{}", log(&e));
    assert_eq!(pin_file(&e), before, "the pin file is untouched");
    assert!(!handoffs_left(&e), "the cycle removed the hand-off it read");
}

fn on(who: &str, why: Unserving) -> BTreeMap<ProfileName, Unserving> {
    BTreeMap::from([(n(who), why)])
}

#[test]
fn session_and_week_limits_on_the_pinned_login_are_not_followed() {
    let pinned = PinState::Pinned(n("spare"));
    let spare = n("spare");
    for kind in [SESSION_LIMIT, WEEK_LIMIT] {
        for why in [(kind, Some(200)), (kind, None)] {
            assert_eq!(
                pin::gate(&pinned, Some(&spare), &on("spare", why)),
                Gate::Ignored(pin::not_followed_line(&spare, &spare, why)),
                "{kind}"
            );
        }
    }
    assert_eq!(
        pin::gate(&pinned, Some(&spare), &BTreeMap::new()),
        Gate::Held(msg::held(&spare)),
        "held again once it can serve"
    );
}

#[test]
fn the_pin_gate_reads_the_live_login_only_when_it_is_another_profile() {
    let pinned = PinState::Pinned(n("spare"));
    let (spare, work) = (n("spare"), n("work"));
    let on_work = on("work", (SESSION_LIMIT, Some(200)));
    // A login the pin does not hold that cannot serve changes nothing.
    assert_eq!(
        pin::gate(&pinned, Some(&spare), &on_work),
        Gate::Held(msg::held(&spare))
    );
    assert_eq!(
        pin::gate(&pinned, None, &on_work),
        Gate::Held(msg::held(&spare))
    );
    // The live login cannot serve: not followed, naming it.
    assert_eq!(
        pin::gate(&pinned, Some(&work), &on_work),
        Gate::Ignored(pin::not_followed_line(
            &spare,
            &work,
            (SESSION_LIMIT, Some(200))
        ))
    );
    // The pinned login is named first.
    let mut both = on_work.clone();
    both.insert(spare.clone(), (SPEND_LIMIT, None));
    assert_eq!(
        pin::gate(&pinned, Some(&work), &both),
        Gate::Ignored(pin::not_followed_line(&spare, &spare, (SPEND_LIMIT, None)))
    );
    // Both can serve and the host drifted: held, and status names the live login.
    assert_eq!(
        pin::gate(&pinned, Some(&work), &BTreeMap::new()),
        Gate::Held(msg::held(&spare))
    );
    assert_eq!(
        pin::status_line(&pinned, Some(&work), &BTreeMap::new()).as_deref(),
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
