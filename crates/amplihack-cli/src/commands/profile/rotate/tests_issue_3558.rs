//! Issue #3558, the overflow decision alone: a plan login whose stored reset
//! has passed is unknown, never capacity regained within `--overflow-wait`.
//! Its reset is left out of the earliest plan reset. Before a fallback,
//! the cycle reads it again regardless of credit availability.
//!
//! Pure tests of `overflow::decide_overflow` on readings, windows and
//! settings written here, at a fixed clock. They check the verdict's values.
//! The cycle that reads the named logins again is tested in
//! `tests_issue_3558_cycle`. Wired from `overflow_capacity.rs`.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::OverflowEntry;
use crate::commands::profile::rotate::decide::{
    Decision, Measured, Probed, Reading, Reason, Win, Windows, session_room,
};
use crate::commands::profile::rotate::ledger::OverflowBlock;
use crate::commands::profile::rotate::overflow::{
    Hold, OverflowInput, Tag, Verdict, decide_overflow,
};
use crate::commands::profile::rotate::settings::Settings;
use std::collections::BTreeMap;

const NOW: i64 = 1_796_000_000;
const MINUTE: i64 = 60;
const HOUR: i64 = 3_600;
const DAY: i64 = 86_400;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

/// `--session-at 95 --week-at 98 --overflow-wait wait`.
fn settings(wait: u64) -> Settings {
    Settings {
        session_at: 95,
        week_at: 98,
        margin: 3,
        upgrade_margin: 30,
        hold: 3600,
        interval: 60,
        overflow_wait: wait,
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

/// A reading of both windows, each `(percent used, reset)`.
fn probe(session: (f64, i64), week: (f64, i64)) -> Probed {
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
            model_account: None,
            no_session_limit: false,
        },
        ..Probed::platform()
    }
}

/// The live login: its session full until three hours from now.
fn live() -> Probed {
    probe((100.0, NOW + 3 * HOUR), (63.0, NOW + 3 * DAY))
}

/// A plan login at 97%, its session resetting in two hours.
fn near() -> Measured {
    Measured::new(
        n("p2"),
        &probe((97.0, NOW + 2 * HOUR), (11.0, NOW + 5 * DAY)),
    )
}

/// `who` stored with its session full, resetting `reset` seconds from now
/// (negative: already passed).
fn full(who: &str, reset: i64) -> Measured {
    Measured::new(n(who), &probe((100.0, NOW + reset), (2.0, NOW + 6 * DAY)))
}

fn credit(who: &str) -> Measured {
    Measured::new(n(who), &probe((0.0, NOW + 4 * HOUR), (41.0, NOW + 3 * DAY)))
}

struct Case {
    s: Settings,
    live_name: ProfileName,
    live: Probed,
    candidates: Vec<Measured>,
    overflow: Vec<OverflowEntry>,
    blocks: BTreeMap<String, OverflowBlock>,
}

impl Case {
    /// The issue's case: `work` live and full, `p2` near its limit, `p6`
    /// full with a reset `p6_reset` from now, `credit` marked and usable.
    fn issue(wait: u64, p6_reset: i64) -> Self {
        Self {
            s: settings(wait),
            live_name: n("work"),
            live: live(),
            candidates: vec![near(), full("p6", p6_reset), credit("credit")],
            overflow: vec![OverflowEntry::new(n("credit"), 1)],
            blocks: BTreeMap::new(),
        }
    }

    fn verdict(&self) -> Verdict {
        decide_overflow(&OverflowInput {
            settings: &self.s,
            live_name: Some(&self.live_name),
            live: &self.live,
            candidates: &self.candidates,
            unmeasured_plan: &[],
            refused: &[],
            overflow: &self.overflow,
            blocks: &self.blocks,
            platform_block: None,
            live_projected: None,
            regains_first: None,
            live_counted: false,
            swapped_at: None,
            now: NOW,
        })
    }

    /// The plan rule alone on the plan logins, as with no overflow profile:
    /// `decide` with the session-room guard of issue #1906.
    fn plan_decision(&self) -> Decision {
        let plan: Vec<Measured> = self
            .candidates
            .iter()
            .filter(|c| !self.overflow.iter().any(|e| e.name == c.name))
            .cloned()
            .collect();
        session_room::decide(&self.s, &self.live, false, &plan, None, NOW)
    }
}

fn spend_block() -> OverflowBlock {
    OverflowBlock {
        model: None,
        at: NOW - HOUR,
        until: NOW + DAY,
        reason: "spend_limit".into(),
        kind: None,
    }
}

fn overflow_in(to: &str) -> Decision {
    Decision::Swap {
        to: n(to),
        reason: Reason::OverflowIn,
    }
}

#[test]
fn a_passed_reset_is_unknown_and_named_for_a_re_read_not_capacity_within_the_wait() {
    for wait in [0, 1800] {
        let v = Case::issue(wait, -4 * MINUTE).verdict();
        assert_ne!(v.decision, overflow_in("credit"), "wait {wait}");
        assert_eq!(v.tag, None, "wait {wait}");
        assert_eq!(v.passed, vec![n("p6")], "wait {wait}");
        assert!(v.unknown_plan.contains(&n("p6")), "wait {wait}");
        assert!(
            v.overflow_held.contains(&(n("p6"), Hold::NotMeasured)),
            "wait {wait}: {:?}",
            v.overflow_held
        );
        assert!(
            !v.overflow_held
                .iter()
                .any(|(_, h)| *h == Hold::ResetsInWait),
            "wait {wait}: {:?}",
            v.overflow_held
        );
        assert_eq!(v.next_plan_reset, None, "wait {wait}");
    }
}

#[test]
fn a_reset_exactly_now_has_passed() {
    let v = Case::issue(0, 0).verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert_ne!(v.decision, overflow_in("credit"));
}

#[test]
fn a_reset_ahead_within_the_wait_holds_the_credit_move_as_before() {
    let v = Case::issue(1800, 10 * MINUTE).verdict();
    assert_ne!(v.decision, overflow_in("credit"));
    assert!(v.passed.is_empty());
    assert!(v.overflow_held.contains(&(n("p6"), Hold::ResetsInWait)));
    assert!(!v.unknown_plan.contains(&n("p6")));
}

#[test]
fn a_reset_ahead_beyond_the_wait_lets_the_credit_move_go_ahead() {
    let v = Case::issue(0, 5 * HOUR).verdict();
    assert_eq!(v.decision, overflow_in("credit"));
    assert_eq!(v.tag, Some(Tag::In));
    assert!(v.passed.is_empty());
    // The earliest reset still ahead: `p2`'s session.
    assert_eq!(v.next_plan_reset, Some(NOW + 2 * HOUR));
}

#[test]
fn with_credit_blocked_a_passed_reset_is_read_before_the_plan_decision() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.blocks.insert("credit".into(), spend_block());
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert_eq!(v.decision, c.plan_decision());
}

#[test]
fn without_overflow_a_passed_reset_is_read_before_the_plan_decision() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.overflow.clear();
    c.candidates.retain(|m| m.name != n("credit"));
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert_eq!(v.decision, c.plan_decision());
}

#[test]
fn a_plan_login_below_session_at_is_chosen_and_nothing_is_named() {
    let mut c = Case::issue(0, -4 * MINUTE);
    let roomy = probe((50.0, NOW + 2 * HOUR), (20.0, NOW + 5 * DAY));
    c.candidates.push(Measured::new(n("p5"), &roomy));
    let v = c.verdict();
    assert!(v.passed.is_empty());
    assert!(
        matches!(&v.decision, Decision::Swap { to, .. } if *to == n("p5")),
        "{:?}",
        v.decision
    );
}

#[test]
fn a_passed_reset_on_the_live_login_keeps_the_plan_decision_and_is_not_named() {
    // The live login is not read again by this step, so its passed reset
    // stops the credit move and the plan decision stands, as before.
    let mut c = Case::issue(0, 5 * HOUR);
    c.live = probe((100.0, NOW - 4 * MINUTE), (63.0, NOW + 3 * DAY));
    let v = c.verdict();
    assert_eq!(v.decision, c.plan_decision());
    assert_ne!(v.decision, overflow_in("credit"));
    assert!(v.passed.is_empty());
}

#[test]
fn only_logins_whose_stored_reset_has_passed_are_named() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.candidates.push(full("p7", -HOUR));
    c.candidates.push(full("p8", HOUR));
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6"), n("p7")]);
}

#[test]
fn on_a_blocked_credit_login_a_passed_reset_is_named_for_a_re_read() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.live_name = n("credit");
    c.live = probe((0.0, NOW + 4 * HOUR), (41.0, NOW + 3 * DAY));
    c.candidates.retain(|m| m.name != n("credit"));
    c.candidates.push(credit("credit2"));
    c.overflow.push(OverflowEntry::new(n("credit2"), 2));
    c.blocks.insert("credit".into(), spend_block());
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert!(v.next_plan_reset.is_none_or(|t| t > NOW));
}

#[test]
fn with_only_the_api_key_a_passed_reset_is_read_before_the_plan_decision() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.candidates.retain(|m| m.name != n("credit"));
    c.candidates
        .push(Measured::new(n("console"), &Probed::platform()));
    c.overflow = vec![OverflowEntry::platform(n("console"))];
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert_eq!(v.decision, c.plan_decision());
}

#[test]
fn with_a_credit_login_and_the_api_key_marked_a_passed_reset_is_named() {
    let mut c = Case::issue(0, -4 * MINUTE);
    c.candidates
        .push(Measured::new(n("console"), &Probed::platform()));
    c.overflow.push(OverflowEntry::platform(n("console")));
    let v = c.verdict();
    assert_eq!(v.passed, vec![n("p6")]);
    assert_ne!(v.decision, overflow_in("console"));
}
