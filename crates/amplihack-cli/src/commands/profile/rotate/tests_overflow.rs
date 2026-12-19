//! `rotate::overflow`: the credit-backed overflow policy (issue #1606).
//!
//! Contract (pure; no I/O):
//! - `decide::Win { used: f64, resets_at: Option<i64> }` and
//!   `decide::Windows { session: Option<Win>, week: Option<Win> }`
//!   (`Default` = both `None`).
//! - `decide::Probed { reading: Reading, windows: Windows, spend_limit: bool,
//!   unknown: bool }` with `Probed::from_report(&UsageReport)`. `reading` is
//!   exactly `Reading::from_report` (a spend limit still reads `Failed`);
//!   `windows` keeps `used_percentage` and `resets_at` for every state,
//!   exhausted ones included; `spend_limit` is `state == SpendLimit`;
//!   `unknown` is `state` `timeout` or `error` (issue #1698).
//! - `decide::Measured { name, reading, windows, spend_limit, unknown }`.
//! - `decide::Reason::{OverflowIn, OverflowOut}`, `as_str` `overflow-in`
//!   and `overflow-out`.
//! - `overflow::Tag::{In, Out, On}` with `as_str` `in`, `out`, `on`.
//! - `profile::overflow::Gate { wait, unknown_reset, session_at, week_at }`,
//!   built by `overflow::gate(&Settings)`: `plan_capacity(session, week)` is
//!   both below their thresholds; `far(earliest, now)` is
//!   `earliest - now > wait`, and `None` (no reset known) is far only with
//!   `unknown_reset` (`--overflow-unknown-reset 1`; default off).
//! - `overflow::decide_overflow(&OverflowInput) -> Verdict` where
//!   `OverflowInput { settings, live_name: Option<&ProfileName>, live:
//!   &Probed, candidates: &[Measured], refused: &[ProfileName], overflow:
//!   &[OverflowEntry], blocks: &BTreeMap<String, OverflowBlock>, swapped_at,
//!   now }` and
//!   `Verdict { decision: Decision, tag: Option<Tag>, new_blocks:
//!   Vec<ProfileName> }`.
//!
//! Policy (docs/reference/profile-command.md, "Overflow"):
//! - A plan login has capacity when its probe read `ok` and its session and
//!   week use are below `session_at` and `week_at`. Margins and the hold play
//!   no part in that test.
//! - Onto credits only when the live plan login is at a threshold, no plan
//!   login has capacity, and the earliest plan reset is more than
//!   `overflow_wait` away (unknown: only with the opt-in). A failed live
//!   probe never moves onto overflow, and neither does a plan candidate's
//!   unknown probe or a plan profile skipped as `directory refused` (issue
//!   #1698). This replaces the ALERT and also a
//!   threshold swap onto a plan login without capacity; that swap stands
//!   when the gate does not allow overflow.
//! - Overflow profiles are tried by tier, then by the order given.
//! - Off credits as soon as a plan login has capacity, ignoring hold, margin
//!   and upgrade margin.
//! - A spend-limit reading on an overflow profile blocks it once.
//!
//! "Hold" here is `--hold`, the minimum time after a rotator swap. A
//! `profile switch` pin wins over every rule above, because the cycle stops
//! on it before this policy runs; that needs a cycle, not this pure
//! function, so its tests are in `tests_pin_overflow.rs`.

use super::decide::{Decision, Measured, Probed, Reading, Reason, Win, Windows, decide};
use super::ledger::OverflowBlock;
use super::measure::reading;
use super::overflow::{Hold, OverflowInput, Tag, Verdict, decide_overflow, gate};
use super::settings::Settings;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{Gate, OverflowEntry};
use crate::commands::profile::usage_cmd::{ErrorReason, Probe};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use std::collections::BTreeMap;

const NOW: i64 = 1_760_000_000;
const HOUR: i64 = 3600;
const WAIT: u64 = 1800;
/// A plan reset well beyond the wait.
const FAR: Option<i64> = Some(NOW + 4 * HOUR);

fn settings() -> Settings {
    Settings {
        session_at: 85,
        week_at: 90,
        margin: 5,
        upgrade_margin: 30,
        hold: 3600,
        interval: 600,
        overflow_wait: WAIT,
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

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn win(used: f64, resets_at: Option<i64>) -> Option<Win> {
    Some(Win { used, resets_at })
}

/// A measured plan reading with reset times.
fn measured(session: f64, week: f64, s_reset: Option<i64>, w_reset: Option<i64>) -> Probed {
    Probed {
        reading: Reading::Measured { session, week },
        windows: Windows {
            session: win(session, s_reset),
            week: win(week, w_reset),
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

/// An exhausted reading (session at 100%) with reset times.
fn exhausted(s_reset: Option<i64>, w_reset: Option<i64>) -> Probed {
    Probed {
        reading: Reading::EXHAUSTED,
        windows: Windows {
            session: win(100.0, s_reset),
            week: win(100.0, w_reset),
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

/// A probe that read a lasting state (`not_logged_in`, `unparsed`): failed,
/// but not unknown.
fn failed() -> Probed {
    Probed {
        reading: Reading::Failed,
        windows: Windows::default(),
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
    }
}

/// A probe that timed out (issue #1698): unknown.
fn timed_out() -> Probed {
    Probed::from_report(&UsageReport::empty(UsageState::Timeout))
}

fn spend_limited() -> Probed {
    Probed {
        reading: Reading::Failed,
        windows: Windows::default(),
        spend_limit: true,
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

fn swap(to: &str, reason: Reason) -> Decision {
    Decision::Swap { to: n(to), reason }
}

fn block(at: i64, until: i64) -> OverflowBlock {
    OverflowBlock {
        model: None,
        at,
        until,
        reason: "spend_limit".into(),
        kind: None,
    }
}

struct Case<'a> {
    live_name: &'a str,
    live: Probed,
    candidates: Vec<Measured>,
    refused: Vec<ProfileName>,
    unmeasured: Vec<ProfileName>,
    overflow: Vec<&'a str>,
    blocks: BTreeMap<String, OverflowBlock>,
    swapped_at: Option<i64>,
    s: Settings,
}

impl<'a> Case<'a> {
    fn new(live_name: &'a str, live: Probed) -> Self {
        Self {
            live_name,
            live,
            candidates: Vec::new(),
            refused: Vec::new(),
            unmeasured: Vec::new(),
            overflow: Vec::new(),
            blocks: BTreeMap::new(),
            swapped_at: None,
            s: settings(),
        }
    }

    fn cand(mut self, name: &str, p: Probed) -> Self {
        self.candidates.push(cand(name, &p));
        self
    }

    fn refused(mut self, names: &[&str]) -> Self {
        self.refused = names.iter().map(|x| n(x)).collect();
        self
    }

    /// Plan logins skipped unmeasured this cycle, as busy ones are.
    fn unmeasured(mut self, names: &[&str]) -> Self {
        self.unmeasured = names.iter().map(|x| n(x)).collect();
        self
    }

    fn overflow(mut self, names: &[&'a str]) -> Self {
        self.overflow = names.to_vec();
        self
    }

    /// Issue #3627: a block a declined call wrote on `name`, the only thing
    /// that blocks a credit login.
    fn spent(mut self, name: &str) -> Self {
        let b = block(NOW - HOUR, NOW + 24 * HOUR);
        self.blocks.insert(name.into(), b);
        self
    }

    /// `name` or `name:tier`, as in `.auto-switch`.
    fn run(&self) -> Verdict {
        let live_name = n(self.live_name);
        let overflow: Vec<OverflowEntry> = self
            .overflow
            .iter()
            .map(|o| {
                let (name, tier) =
                    amplihack_utils::rotator_status::parse_overflow_entry(o).unwrap();
                OverflowEntry::new(n(&name), tier)
            })
            .collect();
        decide_overflow(&OverflowInput {
            settings: &self.s,
            live_name: Some(&live_name),
            live: &self.live,
            candidates: &self.candidates,
            refused: &self.refused,
            overflow: &overflow,
            blocks: &self.blocks,
            platform_block: None,
            unmeasured_plan: &self.unmeasured,
            live_projected: None,
            regains_first: None,
            live_counted: false,
            swapped_at: self.swapped_at,
            now: NOW,
        })
    }
}

// --- Probed ----------------------------------------------------------------

fn uw(label: &str, used: f64, resets_at: Option<i64>) -> UsageWindow {
    UsageWindow {
        observed_at: None,
        label: label.into(),
        used_percentage: used,
        resets_text: resets_at.map(|_| "3pm (UTC)".into()),
        resets_at,
    }
}

fn report(
    state: UsageState,
    s: Option<(f64, Option<i64>)>,
    w: Option<(f64, Option<i64>)>,
) -> UsageReport {
    UsageReport {
        state,
        session: s.map(|(u, r)| uw("session", u, r)),
        week_all: w.map(|(u, r)| uw("all models", u, r)),
        week_models: Vec::new(),
        session_limit: true,
        observed_at: None,
    }
}

#[test]
fn probed_keeps_reset_times_for_exhausted_readings() {
    let p = Probed::from_report(&report(
        UsageState::SessionExhausted,
        Some((100.0, Some(NOW + HOUR))),
        Some((40.0, Some(NOW + 50 * HOUR))),
    ));
    assert!(matches!(
        p.reading,
        Reading::Exhausted {
            session: Some(s),
            week: Some(w),
        } if s == 100.0 && w == 40.0
    ));
    assert!(!p.spend_limit);
    assert_eq!(p.windows.session, win(100.0, Some(NOW + HOUR)));
    assert_eq!(p.windows.week, win(40.0, Some(NOW + 50 * HOUR)));
}

#[test]
fn probed_reading_matches_reading_from_report_for_every_state() {
    for state in [
        UsageState::Ok,
        UsageState::SessionExhausted,
        UsageState::WeeklyExhausted,
        UsageState::SpendLimit,
        UsageState::NotLoggedIn,
        UsageState::Timeout,
        UsageState::Unparsed,
        UsageState::Error,
    ] {
        let r = report(state, Some((10.0, None)), Some((20.0, None)));
        let p = Probed::from_report(&r);
        assert_eq!(p.reading, Reading::from_report(&r), "{state:?}");
        assert_eq!(p.spend_limit, state == UsageState::SpendLimit, "{state:?}");
    }
}

#[test]
fn a_spend_limit_still_reads_failed() {
    let p = Probed::from_report(&report(UsageState::SpendLimit, None, None));
    assert_eq!(
        p.reading,
        Reading::Failed,
        "non-overflow paths stay as today"
    );
    assert!(p.spend_limit);
}

#[test]
fn new_reasons_and_tags_have_stable_names() {
    assert_eq!(Reason::OverflowIn.as_str(), "overflow-in");
    assert_eq!(Reason::OverflowOut.as_str(), "overflow-out");
    assert_eq!(Tag::In.as_str(), "in");
    assert_eq!(Tag::Out.as_str(), "out");
    assert_eq!(Tag::On.as_str(), "on");
}

// --- The shared gate --------------------------------------------------------

#[test]
fn the_gate_is_strictly_beyond_the_wait() {
    let g = gate(&settings());
    assert_eq!(
        g,
        Gate {
            wait: 1800,
            unknown_reset: false,
            session_at: 85,
            week_at: 90,
        }
    );
    assert!(!g.far(Some(NOW + 1800), NOW), "== wait stays");
    assert!(g.far(Some(NOW + 1801), NOW));
    assert!(!g.far(Some(NOW + 60), NOW));
    assert!(!g.far(Some(NOW - 60), NOW), "a past reset");
    let zero = Gate { wait: 0, ..g };
    assert!(zero.far(Some(NOW + 1), NOW), "wait 0");
    assert!(!zero.far(Some(NOW), NOW));
}

#[test]
fn an_unknown_reset_is_far_only_with_the_opt_in() {
    let g = gate(&settings());
    assert!(
        !g.far(None, NOW),
        "the default never spends on an unknown reset"
    );
    let opt_in = Gate {
        unknown_reset: true,
        ..g
    };
    assert!(opt_in.far(None, NOW));
}

// --- P1: no overflow profiles means today's decide() -----------------------

#[test]
fn p1_without_overflow_profiles_the_verdict_is_decide() {
    let far = Some(NOW + 50 * HOUR);
    let cases: Vec<Case> = vec![
        Case::new("work", measured(90.0, 40.0, far, far))
            .cand("spare", measured(10.0, 20.0, far, far)),
        Case::new("work", measured(90.0, 40.0, far, far)).cand("spare", exhausted(far, far)),
        Case::new("work", measured(90.0, 40.0, far, far)).cand("spare", failed()),
        Case::new("work", measured(10.0, 10.0, far, far))
            .cand("spare", measured(0.0, 0.0, far, far)),
        Case::new("work", measured(10.0, 10.0, far, far))
            .cand("spare", measured(5.0, 5.0, far, far)),
        Case::new("work", exhausted(far, far)).cand("spare", measured(50.0, 50.0, far, far)),
        Case::new("work", exhausted(FAR, FAR)).cand("spare", exhausted(None, None)),
        Case::new("work", failed()).cand("spare", measured(10.0, 10.0, far, far)),
        Case::new("work", spend_limited()).cand("spare", measured(10.0, 10.0, far, far)),
        Case::new("work", measured(85.0, 0.0, far, far))
            .cand("spare", measured(100.0, 0.0, far, far)),
        Case::new("work", measured(90.0, 40.0, far, far)),
        Case {
            swapped_at: Some(NOW - 10),
            ..Case::new("work", measured(10.0, 10.0, far, far))
                .cand("spare", measured(0.0, 0.0, far, far))
        },
    ];
    for (i, c) in cases.iter().enumerate() {
        let v = c.run();
        let want = decide(&c.s, &c.live.reading, &c.candidates, c.swapped_at, NOW);
        assert_eq!(v.decision, want, "case {i}");
        assert_eq!(v.tag, None, "case {i}");
        assert!(v.new_blocks.is_empty(), "case {i}");
    }
}

#[test]
fn p1_an_unmarked_profile_with_a_spend_limit_is_not_blocked() {
    let v = Case::new("work", measured(90.0, 40.0, None, None))
        .cand("spare", spend_limited())
        .run();
    assert!(v.new_blocks.is_empty());
    assert_eq!(v.decision, Decision::Alert);
}

// --- Onto credits ----------------------------------------------------------

fn all_exhausted_far() -> Case<'static> {
    let far = Some(NOW + 5 * HOUR);
    Case::new("work", exhausted(far, far))
        .cand("spare", exhausted(far, far))
        .cand(
            "cred",
            exhausted(Some(NOW + 10 * HOUR), Some(NOW + 100 * HOUR)),
        )
        .overflow(&["cred"])
}

#[test]
fn moves_onto_overflow_when_every_plan_login_is_out_and_the_reset_is_far() {
    let v = all_exhausted_far().run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
    assert!(v.new_blocks.is_empty());
}

#[test]
fn never_moves_onto_overflow_while_a_plan_login_has_capacity() {
    let far = Some(NOW + 5 * HOUR);
    let v = Case::new("work", measured(90.0, 40.0, far, far))
        .cand("spare", measured(10.0, 20.0, far, far))
        .cand("cred", measured(0.0, 0.0, far, far))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("spare", Reason::Threshold));
    assert_eq!(v.tag, None);
}

#[test]
fn never_upgrades_onto_overflow_below_the_thresholds() {
    let far = Some(NOW + 5 * HOUR);
    let v = Case::new("work", measured(60.0, 60.0, far, far))
        .cand("cred", measured(0.0, 0.0, far, far))
        .overflow(&["cred"])
        .run();
    assert_eq!(
        v.decision,
        Decision::Stay,
        "an overflow profile is never an upgrade"
    );
    assert_eq!(v.tag, None);
}

#[test]
fn a_plan_login_short_of_the_margin_is_neither_a_target_nor_a_reason_for_overflow() {
    // work at the session threshold (room 15); spare below both thresholds
    // (room 16) but only 1 point better. Issue #2910 changed this expectation
    // (ruling D1): a live login with room moves only for --margin more, so
    // the rotator stays. Spare has room, so no credits are spent.
    let far = Some(NOW + 5 * HOUR);
    let v = Case::new("work", measured(85.0, 0.0, far, far))
        .cand("spare", measured(84.0, 0.0, far, far))
        .cand("cred", exhausted(far, far))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
}

#[test]
fn a_reset_exactly_at_the_wait_stays_on_the_plan() {
    let at_wait = Some(NOW + WAIT as i64);
    let v = Case::new("work", exhausted(at_wait, at_wait))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert, "today's no-capacity behaviour");
    assert_eq!(v.tag, None);
}

#[test]
fn a_reset_one_second_past_the_wait_moves_onto_overflow() {
    let past = Some(NOW + WAIT as i64 + 1);
    let v = Case::new("work", exhausted(past, past))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

#[test]
fn the_earliest_plan_reset_decides_the_wait() {
    // work resets far away, but spare's session resets in ten minutes.
    // spare at 100% has no room, so plan room gives no swap (issue #1804).
    let far = Some(NOW + 50 * HOUR);
    let v = Case::new("work", exhausted(far, far))
        .cand("spare", measured(100.0, 10.0, Some(NOW + 600), far))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.tag, None, "a plan login is back within the wait");
    assert_eq!(v.decision, Decision::Alert);
}

#[test]
fn only_the_windows_at_the_threshold_set_the_regain_time() {
    // Session at the threshold resets in 10 minutes; the week is at 40% and
    // its far reset does not matter.
    let v = Case::new(
        "work",
        measured(90.0, 40.0, Some(NOW + 600), Some(NOW + 100 * HOUR)),
    )
    .cand("cred", exhausted(None, None))
    .overflow(&["cred"])
    .run();
    assert_eq!(v.tag, None);
    assert_eq!(v.decision, Decision::Alert);
}

#[test]
fn with_both_windows_at_the_threshold_the_later_reset_counts() {
    let v = Case::new(
        "work",
        measured(100.0, 95.0, Some(NOW + 600), Some(NOW + 100 * HOUR)),
    )
    .cand("cred", exhausted(None, None))
    .overflow(&["cred"])
    .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

#[test]
fn an_unknown_reset_never_moves_onto_overflow_by_default() {
    // No plan login reports a reset time: the default is to stay on the
    // plan and alert, not to spend.
    let v = Case::new("work", exhausted(None, None))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
}

#[test]
fn an_unknown_reset_moves_onto_overflow_with_the_opt_in() {
    let mut c = Case::new("work", exhausted(None, None))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"]);
    c.s.overflow_unknown_reset = true;
    let v = c.run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.next_plan_reset, None, "the log line says unknown");
}

#[test]
fn one_known_reset_is_enough_and_unknown_ones_never_shorten_the_wait() {
    // work's reset is unknown; spare's is known and far: the gate uses it.
    let v = Case::new("work", exhausted(None, None))
        .cand("spare", exhausted(FAR, FAR))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.next_plan_reset, FAR);
}

#[test]
fn a_failed_plan_candidate_never_shortens_the_wait() {
    // work resets soon; spare failed (no reset known). The earliest known
    // reset is work's, inside the wait.
    let soon = Some(NOW + 600);
    let v = Case::new("work", exhausted(soon, soon))
        .cand("spare", failed())
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.tag, None);
    assert_eq!(v.decision, Decision::Alert);
    // With work's reset far, a spare whose probe timed out holds overflow
    // back: it may have capacity (issue #1698).
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("spare", timed_out())
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.tag, None);
    assert_eq!(v.decision, Decision::Alert);
    // A lasting failure adds nothing, so overflow starts.
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("spare", failed())
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

// --- Issue #1698: an unknown plan probe blocks the move onto overflow -----

#[test]
fn every_plan_probe_unknown_gives_the_decide_result_not_overflow() {
    // The defect: the plan logins' probes timed out under load, and the
    // rotator moved work onto credits although they may have capacity.
    let run = |live: Probed, opt_in: bool| {
        let mut c = Case::new("work", live)
            .cand("spare", timed_out())
            .cand("extra", timed_out())
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"]);
        c.s.overflow_unknown_reset = opt_in;
        let v = c.run();
        let want = decide(&c.s, &c.live.reading, &c.candidates[..2], c.swapped_at, NOW);
        (v, want)
    };
    for (live, opt_in) in [
        (exhausted(None, None), true),
        (exhausted(FAR, FAR), false),
        (exhausted(FAR, FAR), true),
        (measured(90.0, 40.0, FAR, FAR), false),
    ] {
        let (v, want) = run(live, opt_in);
        assert_eq!(v.decision, Decision::Alert);
        assert_eq!(v.decision, want);
        assert_eq!(v.tag, None);
        assert_eq!(v.next_plan_reset, None);
        assert!(v.new_blocks.is_empty());
    }
}

#[test]
fn one_unknown_plan_probe_among_exhausted_ones_blocks_overflow() {
    let case = |extra: Probed| {
        Case::new("work", exhausted(FAR, FAR))
            .cand("spare", exhausted(FAR, FAR))
            .cand("extra", extra)
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
            .run()
    };
    let v = case(timed_out());
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
    let v = case(exhausted(FAR, FAR));
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

/// Issue #2910 changed this test's expectation and kept it (ruling D1,
/// reversing #2857 behind the margin): spare (86/10, room 14) has --margin
/// more room than work (95/40, room 5). Issue #1906 changed it again: spare
/// is past `--session-at` (85), and work can still run, so there is no swap.
/// With `extra` unknown, and spare still counted as plan room, nothing is
/// spent either.
#[test]
fn an_unknown_plan_probe_keeps_a_threshold_swap_off_overflow() {
    let v = Case::new("work", measured(95.0, 40.0, FAR, FAR))
        .cand("spare", measured(86.0, 10.0, FAR, FAR))
        .cand("extra", timed_out())
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert, "{v:?}");
    assert_eq!(
        v.tag, None,
        "no overflow while a plan login is unknown or has room"
    );
}

#[test]
fn a_lasting_plan_failure_does_not_block_overflow() {
    // Logged out, unreadable or at the spend limit: Failed, but what the
    // login reported, so overflow is not held back on every cycle.
    for state in [
        UsageState::NotLoggedIn,
        UsageState::Unparsed,
        UsageState::SpendLimit,
    ] {
        let spare = Probed::from_report(&UsageReport::empty(state));
        assert_eq!(spare.reading, Reading::Failed, "{state:?}");
        assert!(!spare.unknown, "{state:?}");
        let v = Case::new("work", exhausted(FAR, FAR))
            .cand("spare", spare)
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
            .run();
        assert_eq!(v.decision, swap("cred", Reason::OverflowIn), "{state:?}");
        assert_eq!(v.tag, Some(Tag::In));
    }
}

/// Issue #2271: a plan profile with no login is read without starting
/// `claude`. It is a known `not_logged_in`, as the `claude` fallback read
/// it before, so it does not hold the move onto credits; a timed-out plan
/// probe still does.
#[test]
fn a_not_signed_in_plan_profile_does_not_hold_overflow() {
    use crate::commands::profile::usage_direct::reason;
    let case = |spare: Probed| {
        Case::new("work", exhausted(FAR, FAR))
            .cand("spare", spare)
            .cand("extra", exhausted(FAR, FAR))
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
            .run()
    };
    for why in [reason::NO_TOKEN, reason::NO_REFRESH_TOKEN, reason::NO_FILE] {
        let spare = reading("spare", &Probe::not_signed_in(why));
        assert!(!spare.unknown, "{why}");
        let v = case(spare);
        assert_eq!(v.decision, swap("cred", Reason::OverflowIn), "{why}");
        assert_eq!(v.tag, Some(Tag::In), "{why}");
    }
    let v = case(timed_out());
    assert_eq!(v.decision, Decision::Alert, "a timed-out probe still holds");
    assert_eq!(v.tag, None);
}

/// A plan profile whose credentials file could not be read (not JSON, a
/// format change, a rejected token) is not "not signed in": under the
/// `direct` probe it is a failed probe, so it is unknown and holds the move
/// onto credits. Its `rotate.err` warning is checked in
/// `measure::tests_issue_2271_measure`. In the default order it falls back
/// to `claude`, which reads it as before #2271.
#[test]
fn an_unreadable_credentials_file_holds_overflow() {
    use crate::commands::profile::usage_direct::reason;
    let spare = reading("spare", &Probe::direct_error(reason::UNREADABLE_CREDS));
    assert!(spare.unknown);
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("spare", spare)
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
    assert!(v.new_blocks.is_empty());
}

#[test]
fn a_refused_plan_profile_directory_blocks_overflow() {
    // A directory refused just before the spawn reads `error`; that login
    // may have capacity, so the move onto credits is held in this cycle.
    let refused = Probe {
        report: UsageReport::empty(UsageState::Error),
        error: Some(ErrorReason::ProfileRefused),
        raw: None,
        source: None,
        direct_failure: None,
        retry_until_ms: None,
        retry_held: false,
        spend: crate::commands::profile::usage_source::Spend::Unknown,
        extra_shape: None,
        model_login: None,
    };
    let spare = reading("spare", &refused);
    assert!(spare.unknown);
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("spare", spare)
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
    assert!(v.new_blocks.is_empty());
}

#[test]
fn a_plan_profile_skipped_as_directory_refused_blocks_overflow() {
    // Its login cannot be checked, so it may have capacity. The skip comes
    // back every cycle until the directory is fixed, and so does the hold.
    let case = || {
        Case::new("work", exhausted(FAR, FAR))
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
    };
    let v = case().refused(&["odd"]).run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
    assert!(v.new_blocks.is_empty());
    // Fixed (no longer skipped as refused): the move goes ahead.
    let v = case().run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

// --- Issue #3494: a blocked plan login is never unknown ---------------------

#[test]
fn a_blocked_plan_login_is_never_unknown_whatever_its_read_or_skip() {
    let base = || {
        Case::new("work", exhausted(FAR, FAR))
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
    };
    let blocked = |mut c: Case<'static>| {
        c.blocks.insert("odd".into(), block(NOW - HOUR, NOW + HOUR));
        c
    };
    // An unknown read, a declined directory and a skip as busy.
    let sources: [fn(Case<'static>) -> Case<'static>; 3] = [
        |c| c.cand("odd", timed_out()),
        |c| c.refused(&["odd"]),
        |c| c.unmeasured(&["odd"]),
    ];
    for (i, source) in sources.iter().enumerate() {
        let v = blocked(source(base())).run();
        assert_eq!(v.decision, swap("cred", Reason::OverflowIn), "{i}: {v:?}");
        assert!(!v.unknown_plan.contains(&n("odd")), "{i}: {v:?}");
        assert!(!v.overflow_held.iter().any(|(w, _)| w == &n("odd")), "{i}");
        let v = source(base()).run();
        assert!(v.unknown_plan.contains(&n("odd")), "{i}: {v:?}");
        if i < 2 {
            // Issue #1698: without a block it still holds the move.
            assert_eq!(v.decision, Decision::Alert, "{i}: {v:?}");
            assert!(v.overflow_held.contains(&(n("odd"), Hold::NotMeasured)));
        }
    }
}

#[test]
fn an_overflow_profile_skipped_as_directory_refused_holds_nothing() {
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred", "odd:2"])
        .refused(&["odd"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

#[test]
fn an_unknown_credit_probe_is_still_the_first_credit_target() {
    // Issue #3778: a credit login's failed probe never leaves it out; the
    // entry call decides, and passes it over for the next when declined.
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", timed_out())
        .cand("cred2", exhausted(None, None))
        .overflow(&["cred", "cred2"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

#[test]
fn a_blocked_live_overflow_moves_on_despite_an_unknown_plan_probe() {
    // Decision 7: only the move from a plan login onto credits is held; a
    // live overflow profile that cannot spend still moves to the next.
    let mut c = Case::new("cred", exhausted(None, None))
        .cand("cred2", exhausted(None, None))
        .cand("spare", exhausted(FAR, FAR))
        .cand("extra", timed_out())
        .overflow(&["cred", "cred2"]);
    c.blocks
        .insert("cred".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    let v = c.run();
    assert_eq!(v.decision, swap("cred2", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

#[test]
fn a_failed_live_probe_never_moves_onto_overflow() {
    for live in [failed(), spend_limited()] {
        let v = Case::new("work", live)
            .cand("cred", exhausted(None, None))
            .overflow(&["cred"])
            .run();
        assert_ne!(v.decision, swap("cred", Reason::OverflowIn));
        assert_eq!(v.tag, None);
        assert!(v.new_blocks.is_empty(), "work is not an overflow profile");
    }
}

#[test]
fn a_failed_credit_candidate_stays_eligible() {
    // Issue #3778: the entry call, not the failed probe, decides.
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", failed())
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

#[test]
fn an_overflow_profile_absent_from_the_candidates_is_not_chosen() {
    // Excluded, leased or parked profiles never reach the candidate list.
    let v = Case::new("work", exhausted(FAR, FAR))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Alert);
}

#[test]
fn a_lower_tier_is_tried_first_whatever_the_order_given() {
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("key", measured(0.0, 0.0, None, None))
        .cand("cred", measured(0.0, 0.0, None, None))
        .overflow(&["key:2", "cred"])
        .run();
    assert_eq!(
        v.decision,
        swap("cred", Reason::OverflowIn),
        "tier 1 before tier 2"
    );
    // With tier 1 blocked, tier 2 is used.
    let mut c = Case::new("work", exhausted(FAR, FAR))
        .cand("key", measured(0.0, 0.0, None, None))
        .cand("cred", measured(0.0, 0.0, None, None))
        .overflow(&["key:2", "cred"]);
    c.blocks
        .insert("cred".into(), block(NOW - 60, NOW + 86_400));
    assert_eq!(c.run().decision, swap("key", Reason::OverflowIn));
}

#[test]
fn config_order_ranks_overflow_profiles() {
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("alpha", measured(0.0, 0.0, None, None))
        .cand("zeta", measured(40.0, 10.0, None, None))
        .overflow(&["zeta", "alpha"])
        .run();
    assert_eq!(
        v.decision,
        swap("zeta", Reason::OverflowIn),
        "first eligible in config order"
    );
    // Issue #3728, point 12: config order ranks the credit logins below
    // `--session-at`; one at or above it comes after them all, and is taken
    // when it is the only one.
    let full = || {
        Case::new("work", exhausted(FAR, FAR))
            .cand("zeta", exhausted(None, None))
            .overflow(&["zeta", "alpha"])
    };
    let v = full().cand("alpha", measured(0.0, 0.0, None, None)).run();
    assert_eq!(
        v.decision,
        swap("alpha", Reason::OverflowIn),
        "below the line first"
    );
    let v = full().run();
    assert_eq!(
        v.decision,
        swap("zeta", Reason::OverflowIn),
        "else at or above it"
    );
}

#[test]
fn overflow_candidates_never_count_as_plan_capacity() {
    // cred reads well under the thresholds, but it is overflow: work must
    // still go onto credits by the overflow rule, not a plan threshold swap.
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", measured(0.0, 0.0, None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

// --- While on credits ------------------------------------------------------

#[test]
fn moves_off_overflow_as_soon_as_a_plan_login_has_capacity() {
    let v = Case {
        swapped_at: Some(NOW - 10),
        ..Case::new("cred", exhausted(None, None))
            .cand("spare", measured(10.0, 10.0, None, None))
            .overflow(&["cred"])
    }
    .run();
    assert_eq!(
        v.decision,
        swap("spare", Reason::OverflowOut),
        "the hold does not apply"
    );
    assert_eq!(v.tag, Some(Tag::Out));
}

#[test]
fn moving_off_overflow_ignores_margin_and_upgrade_margin() {
    // The overflow login reads only 5% used, so a plan login with 20 points
    // of headroom is a loss by headroom; it still wins because it is free.
    // Issue #1906, rule 1: `--margin` applies only through session room, so
    // the plan login is at 80%, at or below 85 minus the margin 5.
    let v = Case::new("cred", measured(5.0, 5.0, None, None))
        .cand("spare", measured(80.0, 0.0, None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut));
    assert_eq!(v.tag, Some(Tag::Out));
}

#[test]
fn moving_off_overflow_picks_the_best_plan_login_with_capacity() {
    let v = Case::new("cred", exhausted(None, None))
        .cand("spare", measured(60.0, 10.0, None, None))
        .cand("extra", measured(10.0, 10.0, None, None))
        .cand("over", measured(86.0, 0.0, None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("extra", Reason::OverflowOut));
}

#[test]
fn a_plan_login_at_a_threshold_is_no_reason_to_leave_overflow() {
    // Issue #3504: the live credit login is below a full session window,
    // which would block it.
    let v = Case::new("cred", measured(50.0, 50.0, None, None))
        .cand("spare", measured(100.0, 0.0, None, None))
        .cand("extra", measured(0.0, 100.0, None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, Decision::Stay);
    assert_eq!(v.tag, Some(Tag::On));
}

#[test]
fn stays_on_overflow_while_no_plan_login_has_capacity() {
    // Issue #3504: the live credit login is below a full session window.
    let v = Case::new("cred", measured(50.0, 50.0, None, None))
        .cand("spare", exhausted(Some(NOW + 600), None))
        .cand("extra", failed())
        .overflow(&["cred"])
        .run();
    assert_eq!(
        v.decision,
        Decision::Stay,
        "a near reset does not end credits early"
    );
    assert_eq!(v.tag, Some(Tag::On));
    assert!(v.new_blocks.is_empty());
}

#[test]
fn p2_no_flapping_after_moving_off_overflow() {
    // Cycle 1: on credits, spare has capacity -> out. Issue #1906: at 80%,
    // spare has session room (85 minus the margin 5).
    let v = Case::new("cred", exhausted(None, None))
        .cand("spare", measured(80.0, 0.0, None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut));
    // Cycle 2: spare is live and unchanged; cred reads idle. Below the
    // thresholds nothing moves onto credits.
    let v = Case {
        swapped_at: Some(NOW),
        ..Case::new("spare", measured(80.0, 0.0, None, None))
            .cand("cred", measured(0.0, 0.0, None, None))
            .overflow(&["cred"])
    }
    .run();
    assert_eq!(v.decision, Decision::Stay);
    assert_eq!(v.tag, None);
}

#[test]
fn p2_no_flapping_after_moving_onto_overflow() {
    // Cycle 1 moved onto cred because work and spare were exhausted.
    // Cycle 2 sees the same plan readings: stay on. Issue #3504: cred is
    // below a full session window, which would block it.
    let v = Case {
        swapped_at: Some(NOW - 600),
        ..Case::new("cred", measured(20.0, 20.0, None, None))
            .cand("work", exhausted(None, None))
            .cand("spare", exhausted(None, None))
            .overflow(&["cred"])
    }
    .run();
    assert_eq!(v.decision, Decision::Stay);
    assert_eq!(v.tag, Some(Tag::On));
}

// --- Spend limit -----------------------------------------------------------

#[test]
fn a_spend_limit_on_the_live_overflow_moves_to_the_next_overflow() {
    let v = Case::new("cred", spend_limited())
        .cand("cred2", exhausted(None, None))
        .cand("spare", exhausted(FAR, FAR))
        .overflow(&["cred", "cred2"])
        .spent("cred")
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_eq!(v.decision, swap("cred2", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
    // With no plan reset known, the next overflow profile is not started.
    let v = Case::new("cred", spend_limited())
        .cand("cred2", exhausted(None, None))
        .cand("spare", exhausted(None, None))
        .overflow(&["cred", "cred2"])
        .spent("cred")
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_ne!(v.decision, swap("cred2", Reason::OverflowIn));
}

// Issue #3504: a full session window on the live credit login.

#[test]
fn a_full_session_window_is_left_for_a_plan_target_without_a_block() {
    let v = Case::new("cred", exhausted(FAR, FAR))
        .cand("spare", measured(10.0, 10.0, None, None))
        .cand("cred2", measured(10.0, 10.0, None, None))
        .overflow(&["cred", "cred2"])
        .run();
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut));
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
}

#[test]
fn a_full_session_window_or_a_spend_reading_on_a_live_credit_login_blocks_nothing() {
    // Issue #3627: neither reading is a limit on a credit login, before or
    // after the session's stated reset. Issue #3728: a full session is a
    // threshold, so the live credit login is left for `cred2`; a spend
    // reading reads as failed and is left to the failed-probe rules.
    for (live, moves) in [
        (exhausted(FAR, FAR), true),
        (exhausted(Some(NOW), FAR), true),
        (spend_limited(), false),
    ] {
        let v = Case::new("cred", live)
            .cand("cred2", measured(10.0, 10.0, None, None))
            .cand("spare", exhausted(FAR, FAR))
            .overflow(&["cred", "cred2"])
            .run();
        assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
        assert_eq!(
            matches!(v.decision, Decision::Swap { .. }),
            moves,
            "{:?}",
            v.decision
        );
    }
}

/// Issue #1906, rule 1: the fallback is the best plan login with session
/// room (at or below 85 minus the margin 5). `extra` at 90% has none.
#[test]
fn a_spend_limit_on_the_live_overflow_falls_back_to_the_best_plan_login() {
    let v = Case::new("cred", spend_limited())
        .cand("spare", measured(78.0, 50.0, None, None))
        .cand("extra", measured(90.0, 10.0, None, None))
        .overflow(&["cred"])
        .spent("cred")
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    match &v.decision {
        Decision::Swap { to, .. } => assert_eq!(to.as_str(), "spare"),
        other => panic!("expected a swap to spare, got {other:?}"),
    }
    assert_eq!(v.tag, Some(Tag::Out));
}

/// Issue #3538 took a plan login at or above `--session-at` here. Issue
/// #1906, rule 1, held this way to session room, so the cycle raised the
/// ALERT. Issue #3758 changed this expectation back and kept the fixture: a
/// credit login that cannot spend declines every call, so with no plan
/// login with session room the best one below 100% of both windows, `spare`
/// at 95%, is the way off.
#[test]
fn a_spend_limit_on_the_live_overflow_falls_back_to_a_plan_login_without_session_room() {
    let v = Case::new("cred", spend_limited())
        .cand("spare", measured(95.0, 50.0, None, None))
        .cand("extra", measured(99.0, 50.0, None, None))
        .overflow(&["cred"])
        .spent("cred")
        .run();
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut), "{v:?}");
    assert_eq!(v.tag, Some(Tag::Out));
}

#[test]
fn a_spend_limit_on_the_live_overflow_with_nowhere_to_go_alerts() {
    let v = Case::new("cred", spend_limited())
        .cand("spare", exhausted(None, None))
        .overflow(&["cred"])
        .spent("cred")
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_eq!(v.decision, Decision::Alert);
}

#[test]
fn a_spend_reading_on_a_credit_candidate_neither_blocks_it_nor_skips_it() {
    // Issue #3627: the entry call, not the reading, decides.
    let v = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", spend_limited())
        .cand("cred2", exhausted(None, None))
        .overflow(&["cred", "cred2"])
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

#[test]
fn a_spend_reading_on_a_credit_candidate_is_not_blocked_when_no_move_happens() {
    let v = Case::new("work", measured(10.0, 10.0, None, None))
        .cand("cred", spend_limited())
        .overflow(&["cred"])
        .run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_eq!(v.tag, None);
}

#[test]
fn an_active_block_makes_the_profile_ineligible_and_is_not_repeated() {
    let mut c = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"]);
    c.blocks
        .insert("cred".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    let v = c.run();
    assert_eq!(v.decision, Decision::Alert);
    assert!(v.new_blocks.is_empty());

    // A still-blocked live overflow that reads the limit again: no new block.
    let mut c = Case::new("cred", spend_limited())
        .cand("spare", exhausted(None, None))
        .overflow(&["cred"]);
    c.blocks
        .insert("cred".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    let v = c.run();
    assert!(v.new_blocks.is_empty(), "alert once per block");
}

#[test]
fn a_blocked_live_overflow_moves_away_without_a_new_reading() {
    let mut c = Case::new("cred", exhausted(None, None))
        .cand("cred2", exhausted(None, None))
        .cand("spare", exhausted(FAR, FAR))
        .overflow(&["cred", "cred2"]);
    c.blocks
        .insert("cred".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    let v = c.run();
    assert_eq!(v.decision, swap("cred2", Reason::OverflowIn));
}

#[test]
fn an_expired_block_is_ignored() {
    let mut c = Case::new("work", exhausted(FAR, FAR))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"]);
    c.blocks
        .insert("cred".into(), block(NOW - 40 * 24 * HOUR, NOW));
    let v = c.run();
    assert_eq!(
        v.decision,
        swap("cred", Reason::OverflowIn),
        "until is exclusive"
    );
}

/// Issue #2890 supersedes the earlier row, which read "a block for an
/// unmarked profile changes nothing". A step now writes a block for the plan
/// login it met a spend limit on, and the `/usage` probe cannot see that
/// limit, so a blocked plan login reads as healthy and must still be left
/// alone. An expired block changes nothing, as it always did.
#[test]
fn a_block_on_an_unmarked_plan_login_takes_its_room_away() {
    let far = Some(NOW + 50 * HOUR);
    let case = || {
        Case::new("work", measured(90.0, 40.0, far, far))
            .cand("spare", measured(10.0, 20.0, far, far))
    };
    assert_eq!(case().run().decision, swap("spare", Reason::Threshold));

    let mut c = case();
    c.blocks
        .insert("spare".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    assert_eq!(
        c.run().decision,
        Decision::Alert,
        "the only candidate cannot be used"
    );

    let mut c = case();
    c.blocks.insert("spare".into(), block(NOW - HOUR, NOW));
    assert_eq!(c.run().decision, swap("spare", Reason::Threshold));
}

// --- Fail-closed and fallback cases (issue #1606, step 6) ------------------

#[test]
fn either_plan_limit_takes_away_capacity() {
    // `spare` is over the session threshold only, `extra` over the week
    // threshold only, and neither has enough more headroom than `work` for a
    // threshold swap: no plan login has capacity, so credits are used.
    let far = Some(NOW + 5 * HOUR);
    let v = Case::new("work", measured(100.0, 10.0, far, far))
        .cand("spare", measured(100.0, 10.0, far, far))
        .cand("extra", measured(10.0, 100.0, far, far))
        .cand("cred", exhausted(far, far))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
    assert_eq!(v.tag, Some(Tag::In));
}

/// Issue #2910 moved this case onto spare at 86% session (ruling D2). Issue
/// #3538 changed the expectation: spare is at or above `--session-at`, so it
/// is no room for the credit tier. With the plan resets far the move goes
/// onto credits. Issue #3728, point 12: the credit login is judged by the
/// same line. One below it (`cred` at 20%) takes the move. Issue #1906
/// changed the other two rows (11 December 00:29Z case): spare has no
/// session room, so it is never taken. With the resets inside
/// `--overflow-wait`, or with `cred` at 100%, the cycle stays with the
/// ALERT.
#[test]
fn a_plan_login_over_a_threshold_gives_way_to_overflow_while_the_plan_resets_are_far() {
    let below = |r| measured(20.0, 10.0, r, r);
    for (reset, cred, want, tag) in [
        (
            NOW + 5 * HOUR,
            below(Some(NOW + 5 * HOUR)),
            swap("cred", Reason::OverflowIn),
            Some(Tag::In),
        ),
        (NOW + 600, below(Some(NOW + 600)), Decision::Alert, None),
        (
            NOW + 5 * HOUR,
            exhausted(Some(NOW + 5 * HOUR), Some(NOW + 5 * HOUR)),
            Decision::Alert,
            None,
        ),
    ] {
        let reset = Some(reset);
        let v = Case::new("work", exhausted(reset, reset))
            .cand("spare", measured(86.0, 10.0, reset, reset))
            .cand("cred", cred)
            .overflow(&["cred"])
            .run();
        assert_eq!(v.decision, want, "{v:?}");
        assert_eq!(v.tag, tag, "{v:?}");
    }
}

/// The same cycle with the plan login under `--session-at` and its week past
/// `--week-at`: the free swap still happens (the cycle labels it plan-room,
/// D15). Issue #2910: the fixture's week moved from 97 to 94, under the week
/// ceiling (F1).
#[test]
fn a_plan_login_under_the_session_threshold_without_capacity_comes_before_overflow() {
    for reset in [Some(NOW + 5 * HOUR), Some(NOW + 600)] {
        let v = Case::new("work", exhausted(reset, reset))
            .cand("spare", measured(50.0, 94.0, reset, reset))
            .cand("cred", exhausted(reset, reset))
            .overflow(&["cred"])
            .run();
        assert_eq!(v.decision, swap("spare", Reason::Threshold), "{v:?}");
        assert_eq!(v.tag, None);
        // The fixture's old week, 97, is above the ceiling. Issue #3860: with
        // session room it is weekly room, so it keeps credits unused whatever
        // the reset. The overflow rule alone gives the ALERT; the cycle then
        // takes `spare` (`tests_issue_3860_cycle`).
        let v = Case::new("work", exhausted(reset, reset))
            .cand("spare", measured(50.0, 97.0, reset, reset))
            .cand("cred", exhausted(reset, reset))
            .overflow(&["cred"])
            .run();
        assert_eq!(v.decision, Decision::Alert, "{v:?}");
        assert_eq!(v.tag, None);
    }
}

/// Issue #1906 (the maintainer's ruling of 11 December 01:37Z, rule 1): a
/// failed live probe moves only to a plan login with session room, at or
/// below `--session-at` minus `--margin`. With `--session-at 95 --margin 3`, a target at 98%, 97%,
/// 96% or 93% is never taken, though its room is at least `--margin`; one at
/// exactly 92%, or 91%, is (the caller labels it `failed-probe` and damps
/// it).
#[test]
fn a_failed_probe_moves_only_to_a_target_with_session_room() {
    let far = Some(NOW + 5 * HOUR);
    for (session, want) in [
        (98.0, false),
        (97.0, false),
        (96.0, false),
        (93.0, false),
        (92.0, true),
        (91.0, true),
    ] {
        let mut case = Case::new("work", failed()).cand("spare", measured(session, 10.0, far, far));
        case.s.session_at = 95;
        case.s.margin = 3;
        let v = case.run();
        let moved = matches!(&v.decision, Decision::Swap { to, .. } if to == &n("spare"));
        assert_eq!(moved, want, "spare at {session}: {v:?}");
        if !want {
            assert!(!matches!(v.decision, Decision::Swap { .. }), "{v:?}");
        }
    }
}

/// Issue #1906 (rule 1, "every move onto a plan login, for any reason"): a
/// failed probe on a live credit login moves only to a plan login with
/// session room. With `--session-at 95 --margin 3`, the only plan target at
/// 98%, 96% or 95% of its session is never taken, and the cycle stays on
/// the credit login. A target below `--session-at` is the overflow-out way,
/// which comes first and is not this path.
#[test]
fn a_failed_probe_on_a_live_credit_login_never_moves_onto_a_full_plan_login() {
    let far = Some(NOW + 5 * HOUR);
    for session in [98.0, 96.0, 95.0] {
        let mut case = Case::new("cred", failed())
            .cand("spare", measured(session, 10.0, far, far))
            .overflow(&["cred"]);
        case.s.session_at = 95;
        case.s.margin = 3;
        let v = case.run();
        assert!(
            !matches!(&v.decision, Decision::Swap { to, .. } if to == &n("spare")),
            "spare at {session}: {v:?}"
        );
        assert_eq!(v.decision, Decision::Stay, "spare at {session}: {v:?}");
    }
}

/// Issue #1906: spare reads 80% of its session, not 84%, so it has session
/// room (80 is at or below 85 minus the margin 5).
#[test]
fn a_threshold_swap_onto_a_plan_login_with_capacity_is_never_replaced() {
    let far = Some(NOW + 5 * HOUR);
    let v = Case::new("work", exhausted(far, far))
        .cand("spare", measured(80.0, 10.0, far, far))
        .cand("cred", measured(0.0, 0.0, far, far))
        .overflow(&["cred"])
        .run();
    assert_eq!(v.decision, swap("spare", Reason::Threshold));
    assert_eq!(v.tag, None);
}

#[test]
fn every_overflow_profile_blocked_means_no_move_onto_overflow() {
    let mut c = Case::new("work", exhausted(FAR, FAR))
        .cand("spare", exhausted(None, None))
        .cand("cred", exhausted(None, None))
        .cand("cred2", exhausted(None, None))
        .overflow(&["cred", "cred2"]);
    for o in ["cred", "cred2"] {
        c.blocks
            .insert(o.into(), block(NOW - HOUR, NOW + 24 * HOUR));
    }
    let v = c.run();
    assert_eq!(v.decision, Decision::Alert);
    assert_eq!(v.tag, None);
    assert!(v.new_blocks.is_empty());
}

#[test]
fn a_blocked_overflow_profile_is_never_reselected() {
    // `cred` is live and just hit its spend limit; `cred2` is blocked
    // already. The fallback is the best plan login, never either of them.
    // Issue #1906: at 70%, spare has session room.
    let mut c = Case::new("cred", spend_limited())
        .cand("cred2", exhausted(None, None))
        .cand("spare", measured(70.0, 50.0, None, None))
        .overflow(&["cred", "cred2"])
        .spent("cred");
    c.blocks
        .insert("cred2".into(), block(NOW - HOUR, NOW + 24 * HOUR));
    let v = c.run();
    assert!(v.new_blocks.is_empty(), "{:?}", v.new_blocks);
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut));
    assert_eq!(v.tag, Some(Tag::Out));
}

#[test]
fn a_known_reset_inside_the_wait_keeps_the_plan_even_with_overflow_free() {
    // Only the session window is at its threshold, and it resets in ten
    // minutes.
    let soon = Some(NOW + 10 * 60);
    let v = Case::new("work", measured(90.0, 40.0, soon, Some(NOW + 50 * HOUR)))
        .cand(
            "spare",
            exhausted(Some(NOW + 50 * HOUR), Some(NOW + 50 * HOUR)),
        )
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"])
        .run();
    assert_eq!(
        v.decision,
        Decision::Alert,
        "ten minutes is inside the wait"
    );
    assert_eq!(v.tag, None);
}

#[test]
fn a_zero_wait_moves_onto_overflow_as_soon_as_capacity_is_gone() {
    let mut c = Case::new("work", exhausted(Some(NOW + 60), Some(NOW + 60)))
        .cand("spare", exhausted(Some(NOW + 60), Some(NOW + 60)))
        .cand("cred", exhausted(None, None))
        .overflow(&["cred"]);
    c.s.overflow_wait = 0;
    let v = c.run();
    assert_eq!(v.decision, swap("cred", Reason::OverflowIn));
}

#[test]
fn moving_back_off_overflow_ignores_a_recent_swap() {
    // Swapped onto credits a minute ago; the hold is an hour. A plan login
    // with capacity still wins at once.
    let mut c = Case::new("cred", exhausted(None, None))
        .cand("spare", measured(10.0, 10.0, None, None))
        .overflow(&["cred"]);
    c.swapped_at = Some(NOW - 60);
    let v = c.run();
    assert_eq!(v.decision, swap("spare", Reason::OverflowOut));
    assert_eq!(v.tag, Some(Tag::Out));
}

// `.default` (D7) is not tested here. The pointer is not an input to the
// policy, so a unit case cannot set it. The cycle-level test that writes
// `.default` and compares verdicts with and without it is
// `tests/profile_overflow.rs::the_default_pointer_does_not_change_the_rotators_verdict`.

/// The overflow exit ranks only the pool it is given (issue #2910: one pool,
/// `affinity_pool::pool`, which says which logins it holds; see its tests).
#[test]
fn issue_2136_blocked_overflow_room_fallback_ranks_only_its_pool() {
    for same_org in [false, true] {
        let case = Case::new("credits", spend_limited())
            .overflow(&["credits"])
            // Issue #1906: at 75% of its session, `plan` has session room.
            .cand("plan", measured(75.0, 95.0, FAR, FAR))
            .spent("credits");
        let live = n("credits");
        let overflow = vec![OverflowEntry::new(live.clone(), 1)];
        let permitted = if same_org { vec![n("plan")] } else { vec![] };
        let result = super::overflow::decide_restricted(
            &OverflowInput {
                settings: &case.s,
                live_name: Some(&live),
                live: &case.live,
                candidates: &case.candidates,
                refused: &[],
                overflow: &overflow,
                blocks: &case.blocks,
                platform_block: None,
                unmeasured_plan: &[],
                live_projected: None,
                regains_first: None,
                live_counted: false,
                swapped_at: None,
                now: NOW,
            },
            Some(&permitted),
        );
        if same_org {
            assert_eq!(result.decision, swap("plan", Reason::OverflowOut));
        } else {
            assert!(!matches!(result.decision, Decision::Swap { .. }));
        }
    }
}
