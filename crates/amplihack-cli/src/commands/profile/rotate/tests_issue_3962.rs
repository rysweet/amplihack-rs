//! Issue #3962, item 2: a live login whose usage read answers HTTP 429, and
//! whose last good reading is near `--session-at` and rising, is left for a
//! plan login with room. The move is made with no read of the target,
//! unconfirmed on the target's last good reading, since a stay is a stop on
//! a login about to run out.
//!
//! The test runs the real `run_cycle` of a watch on the fixture of
//! `tests_issue_3702_target.rs` (`work` live, `spare` and `late` stored),
//! under a temporary private HOME, with stand-in readings, a live probe that
//! answers 429, and a synthetic clock. It runs at the reporter's 85/90 and
//! at the deployed 95/98 (`BOTH`). It asserts the outcome, which login is
//! live, how often the target's confirming read ran and the room the
//! ledger records, never wording. Wired from `tests.rs`.

use super::super::cycle::CycleOutcome;
use super::super::decide::target_seen::tests_issue_2910_fixture::{BOTH, Fleet};
use super::tests_issue_3702_target::{CONFIRMS, INTERVAL, at, cycle, exercise};
use crate::commands::profile::auto_switch::kit::now;
use amplihack_utils::rotator_status::parse_cycle;
use std::cell::Cell;

/// Whether the ledger records room on the login live after the last cycle,
/// as a waiting step reads it. A move made unconfirmed records the target as
/// read nothing, so `Some(false)`; a confirmed move records `Some(true)`.
pub(super) fn live_room(f: &Fleet) -> Option<bool> {
    let raw = std::fs::read(&f.e.rs.ledger).expect("the cycle wrote a ledger");
    parse_cycle(&raw, now() + 1)
        .expect("the ledger parses")
        .live_room
}

/// The #3962 case: the live login read three and then two points below
/// `--session-at`, then its read answers 429. `spare` and `late` have room
/// on readings of this cycle. The host moves to a plan login, with no
/// confirming read, unconfirmed.
#[test]
fn a_live_429_near_the_session_line_moves_to_a_plan_login_unconfirmed() {
    for (label, settings) in BOTH {
        exercise(|f, ctx, start| {
            let s = settings();
            ctx.settings.session_at = s.session_at;
            ctx.settings.week_at = s.week_at;
            // No upgrade moves the live login while it reads.
            ctx.settings.upgrade_margin = 100;
            let line = f64::from(s.session_at);
            let rows = [
                ("spare", at(start, 20.0, 10.0)),
                ("late", at(start, 30.0, 20.0)),
            ];
            for (k, below) in [3.0, 2.0].into_iter().enumerate() {
                let t = start + k as i64 * INTERVAL;
                let got = cycle(ctx, t, at(start, line - below, 40.0), &rows, false);
                assert_eq!(got, CycleOutcome::Stayed, "{label} k={k}: {}", f.log());
            }
            CONFIRMS.with(|n| n.set(0));
            let t = start + 2 * INTERVAL;
            let got = cycle(ctx, t, super::super::decide::Probed::failed(), &rows, true);
            assert_eq!(got, CycleOutcome::Swapped, "{label}: {}", f.log());
            assert!(f.live_is("spare") || f.live_is("late"), "{label}");
            assert_eq!(
                CONFIRMS.with(Cell::get),
                0,
                "{label}: no read of the target"
            );
            assert_eq!(live_room(f), Some(false), "{label}: unconfirmed");
        });
    }
}
