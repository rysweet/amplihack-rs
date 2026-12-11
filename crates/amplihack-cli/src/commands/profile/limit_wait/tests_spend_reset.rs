//! Issue #2882, as #2911 leaves it: what a spend limit that also states a
//! reset earns.
//!
//! The three promotions this file used to pin (`upgrade`,
//! `upgrade_passed_reset`, `upgrade_spend`) are gone. `wait_for_message`
//! decides each row outright, so the questions those promotions asked -
//! could another login take over *now*, is a rotator running, is this a
//! refused re-entry - no longer stand between a spend limit and its wait.
//! The rows themselves are unchanged in effect, except that the two that
//! used to end the step now wait.
//!
//! Wired from `limit_wait/mod.rs` with `#[cfg(test)] mod tests_spend_reset;`.

use super::super::rotate::ledger::MAX_BLOCK_SECS;
use super::plan::{WaitFor, Waiting, credit_login_wait, wait_for_message};
use crate::commands::recipe::run::limit_patterns::{self, Harness, LimitKind, LimitModel};

/// 2026-10-18 08:00:00 -07:00.
const NOW: i64 = 1_792_335_600;
const SPEND_WEEKLY: &str = "You've hit your individual spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your weekly limit resets Oct 24, 2pm (America/Los_Angeles)";
const SPEND_SESSION: &str = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your session limit resets 1pm (America/Los_Angeles)";
const SPEND_NO_RESET: &str = "You've hit your org's monthly spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage";
/// The line that ended run `amp-auto-drive-to-merge-repo-e-20261121-213610`
/// on host-c at 21:45Z on 21 November 2026, quoted in #2911 by the owner's
/// deputy: Claude Code 2.1.33x's per-member spend cap, which names the
/// session window by its newer name. Kept here byte for byte, because both
/// halves of it have to be read correctly for the step to wait: the spend
/// phrase decides the kind, and "5-hour limit resets" is where the reset is.
const SPEND_FIVE_HOUR: &str = "You've hit your individual spend limit · run /usage-credits to ask your admin for a higher limit · your 5-hour limit resets 6:30pm (America/Los_Angeles)";

fn message(text: &str) -> limit_patterns::LimitMessage {
    message_at(text, NOW)
}

/// [`message`] read against another instant, for a line whose reset is a
/// time of day: what it means depends on where the clock stands.
fn message_at(text: &str, now: i64) -> limit_patterns::LimitMessage {
    limit_patterns::limit_message(text.as_bytes(), b"", now).expect("a limit message")
}

#[test]
fn a_spend_limit_with_a_weekly_reset_reads_as_spend_with_a_far_reset() {
    let m = message(SPEND_WEEKLY);
    assert!(m.spend());
    assert_eq!(m.kind, LimitKind::Spend, "spend wins over the window named");
    let reset = m.reset.expect("a stated reset");
    assert!(reset > NOW + 5 * 3600, "far: {reset}");
}

#[test]
fn issue_2911_a_far_spend_reset_waits_for_capacity_with_nothing_asked_first() {
    // Before #2911 this was a capacity wait only when another login had room
    // at that instant, and `skipped reason=reset_too_far` otherwise. A login
    // can gain room *during* a wait, and the wait's own wake conditions see
    // that, so the question is not asked.
    let m = message(SPEND_WEEKLY);
    assert_eq!(
        wait_for_message(Some(m), NOW),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: m.reset,
            why: Waiting::ResetTooFar,
            limit: Some(LimitKind::Spend),
        }
    );
}

#[test]
fn a_spend_limit_stating_a_near_reset_waits_that_window_out() {
    let m = message(SPEND_SESSION);
    let reset = m.reset.expect("a stated session reset");
    assert_eq!(
        wait_for_message(Some(m), NOW),
        WaitFor::Reset {
            harness: Harness::Claude,
            reset,
            limit: Some(LimitKind::Spend),
        },
        "the session window is what stops work first"
    );
}

#[test]
fn issue_2911_a_spend_reset_already_behind_the_clock_waits_for_capacity() {
    // #2857 used to send this row to `skipped reason=already_waited` on a
    // re-entry, which ended the step. A reset behind the clock shows that the
    // stated reset cannot be relied on; it does not show that no wait is
    // owed, so the step waits for a reading instead.
    let m = message(SPEND_SESSION);
    let late = m.reset.expect("a stated session reset") + 60;
    assert_eq!(
        wait_for_message(Some(m), late),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: m.reset,
            why: Waiting::PassedReset,
            limit: Some(LimitKind::Spend),
        }
    );
}

#[test]
fn a_spend_limit_with_no_reset_still_waits_for_the_login_to_change() {
    let none = message(SPEND_NO_RESET);
    assert_eq!(none.reset, None);
    assert_eq!(
        wait_for_message(Some(none), NOW),
        WaitFor::LoginChange {
            harness: Harness::Claude
        },
        "no usage window's reset lifts a spend limit, so no reading can"
    );
}

/// Issue #2911, the deputy's case 1: the message's own words name the
/// session window as "5-hour limit", and the reset after that phrase is the
/// one the step waits for. Read at 15:00, so the stated 6:30pm is 3.5 hours
/// ahead and inside the five-hour ceiling.
#[test]
fn issue_2911_an_individual_spend_cap_states_its_five_hour_reset() {
    // 2026-10-18 15:00:00 -07:00, seven hours after NOW.
    let at = NOW + 7 * 3600;
    let m = message_at(SPEND_FIVE_HOUR, at);
    assert_eq!(
        m.kind,
        LimitKind::Spend,
        "the spend phrase decides the kind, not the window named"
    );
    let reset = m.reset.expect("the reset after \"5-hour limit resets\"");
    assert!(
        reset > at && reset <= at + 5 * 3600,
        "3.5 hours ahead of {at}: {reset}"
    );
    assert_eq!(
        wait_for_message(Some(m), at),
        WaitFor::Reset {
            harness: Harness::Claude,
            reset,
            limit: Some(LimitKind::Spend),
        },
        "a reset the step can sleep to is slept to, spend limit or not"
    );
}

/// The same line read before that reset is more than five hours away: still
/// a wait, for capacity, and never an ending (#2911).
#[test]
fn issue_2911_an_individual_spend_cap_with_a_far_reset_waits_for_capacity() {
    let m = message(SPEND_FIVE_HOUR);
    assert_eq!(
        wait_for_message(Some(m), NOW),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: m.reset,
            why: Waiting::ResetTooFar,
            limit: Some(LimitKind::Spend),
        }
    );
}

#[test]
fn issue_2911_no_shape_of_spend_limit_ends_the_step() {
    for text in [SPEND_WEEKLY, SPEND_SESSION, SPEND_NO_RESET, SPEND_FIVE_HOUR] {
        let m = message(text);
        for now in [NOW, NOW + 86_400, NOW + 40 * 86_400] {
            let got = wait_for_message(Some(m), now);
            assert!(
                !matches!(got, WaitFor::Skip(_)),
                "{text:?} at {now} gave {got:?}"
            );
        }
    }
}

// --- issue #3627: an attempt that started on a credit login ---------------

/// The login-change wait a credit login's spend limit earns, with no
/// deadline: the message's reset plays no part in it.
fn login_change() -> Option<WaitFor> {
    Some(WaitFor::LoginChange {
        harness: Harness::Claude,
    })
}

/// The 30 November message (`rotate/tests_issue_3537.rs`): a spend limit
/// that names the Fable limit, read at [`NOW`] as 49 days away.
const FABLE: &str = "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets Dec 6, 5pm (UTC). Switch to another model to continue.";
/// A spend limit whose weekly reset, read at [`NOW`], is 67 days away:
/// beyond the 62 days a block may cover.
const SPEND_BEYOND_SPAN: &str = "You've hit your individual spend limit · run /usage-credits to raise it, or visit claude.ai/admin-settings/usage · your weekly limit resets Dec 24, 2pm (America/Los_Angeles)";

/// Every spend limit met on a credit login that writes a block there waits
/// for the login to change, whatever reset its message states: six days
/// ahead, within five hours, ten hours ahead, or none. No step waits for the
/// date in the message, and no reading of room ends the wait.
#[test]
fn issue_3627_a_credit_logins_spend_limit_that_writes_a_block_waits_for_the_login_to_change() {
    for text in [SPEND_WEEKLY, SPEND_SESSION, SPEND_FIVE_HOUR, SPEND_NO_RESET] {
        assert_eq!(
            credit_login_wait(Some(message(text)), None, NOW),
            login_change(),
            "{text}"
        );
    }
}

/// Crusty's finding on #3634 (`credit-spend-wait-chosen-with-no-block`): a
/// spend limit that writes no block on the credit login has no block whose
/// end could end a login-change wait, so it takes no credit wait (`None`),
/// and the step takes the plan login's wait: one that its reset or a
/// reading of room ends. The three cases the writer refuses: a limit naming
/// a model, a stated reset already reached, and one beyond 62 days.
#[test]
fn issue_3627_a_credit_logins_spend_limit_that_writes_no_block_takes_the_plan_login_wait() {
    // The Fable limit: the message names the model, and it is that alone
    // that decides, since the same message naming no model writes a block.
    let fable = message(FABLE);
    assert!(fable.spend());
    assert_eq!(
        limit_patterns::limit_model(FABLE.as_bytes(), b""),
        Some(LimitModel::Fable)
    );
    assert_eq!(
        credit_login_wait(Some(fable), Some(LimitModel::Fable), NOW),
        None
    );
    assert_eq!(credit_login_wait(Some(fable), None, NOW), login_change());
    assert_eq!(
        wait_for_message(Some(fable), NOW),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: fable.reset,
            why: Waiting::ResetTooFar,
            limit: Some(LimitKind::Spend),
        },
        "a capacity wait that ends at the Fable reset, or on room"
    );

    // A stated reset already reached: the reader keeps one up to ten minutes
    // behind the clock.
    let m = message(SPEND_SESSION);
    let late = m.reset.expect("a stated session reset") + 60;
    let passed = message_at(SPEND_SESSION, late);
    assert!(passed.reset.is_some_and(|r| r < late), "{passed:?}");
    assert_eq!(credit_login_wait(Some(passed), None, late), None);
    assert_eq!(
        wait_for_message(Some(passed), late),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: passed.reset,
            why: Waiting::PassedReset,
            limit: Some(LimitKind::Spend),
        },
        "a capacity wait that a reading of room ends"
    );

    // A stated reset beyond the span a block may cover.
    let far = message(SPEND_BEYOND_SPAN);
    assert!(
        far.reset.is_some_and(|r| r > NOW + MAX_BLOCK_SECS),
        "{far:?}"
    );
    assert_eq!(credit_login_wait(Some(far), None, NOW), None);
    assert_eq!(
        wait_for_message(Some(far), NOW),
        WaitFor::Capacity {
            harness: Harness::Claude,
            reset: Some(NOW + MAX_BLOCK_SECS),
            why: Waiting::ResetTooFar,
            limit: Some(LimitKind::Spend),
        },
        "a capacity wait held to the 62-day span, that room also ends"
    );
}

/// The same lines met on a plan login keep their capacity and reset waits:
/// plan logins are unchanged by #3627.
#[test]
fn issue_3627_a_plan_logins_spend_limit_keeps_its_capacity_wait() {
    let m = message(SPEND_WEEKLY);
    assert!(matches!(
        wait_for_message(Some(m), NOW),
        WaitFor::Capacity {
            why: Waiting::ResetTooFar,
            ..
        }
    ));
}

/// A limit that is not a spend limit takes no credit wait: it is routed the
/// same on a credit login as on a plan login.
#[test]
fn issue_3627_a_credit_logins_other_limits_are_routed_as_before() {
    for text in [
        "You've hit your limit · resets 1pm (America/Los_Angeles)",
        "You've hit your weekly limit · resets Oct 24, 2pm (America/Los_Angeles)",
    ] {
        let m = limit_patterns::limit_message(text.as_bytes(), b"", NOW);
        assert!(m.is_some_and(|m| !m.spend()), "{text}");
        assert_eq!(credit_login_wait(m, None, NOW), None, "{text}");
    }
    assert_eq!(credit_login_wait(None, None, NOW), None, "no limit message");
}
