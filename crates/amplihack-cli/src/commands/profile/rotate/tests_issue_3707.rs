//! Issue #3707: a due swap onto a target that the cycle read with no
//! per-model week is not lost when the confirming reread answers HTTP 429.
//! Wired from `prelude.rs`.
//!
//! The logged sequence: the live login is at 100% of its session, so the
//! swap is due at its threshold. The target was left hours earlier and is
//! read in this cycle with room and with no per-model week at all, the usual
//! case for a login that has not used a separately limited model this week.
//! Its confirming reread answers HTTP 429. Such a reading tells that no
//! per-model week is spent, so the gate takes the target on it and the swap
//! line says it was not confirmed. A target whose per-model weeks cannot be
//! told, because its only reading failed and nothing is stored, stays
//! rejected (issue #3347), as does one whose per-model week is spent or that
//! a step recorded as limited on a model (issue #3706). A swap that is not
//! due is unchanged.
//!
//! The fixture is `tests_issue_2910_fixture`: the real swap, ledger and log
//! under a temporary HOME and profile root, a stubbed measurement and a
//! synthetic decision clock. Nothing reads a login, starts `claude` or uses
//! the network.

use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_tuned, unread,
};
use crate::commands::profile::rotate::ledger::model_limit::{self, ModelLimit};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::tests_issue_1870::{exh, rd};
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;
use std::cell::Cell;
use std::time::Duration;

thread_local! {
    static REREADS: Cell<usize> = const { Cell::new(0) };
}

/// The gate's confirming reread: counted, and HTTP 429.
fn reread_429(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    REREADS.with(|n| n.set(n.get() + 1));
    (unread(), Some(ProbeLabel::Http429))
}

/// `aa` was left 4 hours 41 minutes before this cycle, as the target was
/// left at 02:19Z and the cycle ran at 07:00Z.
fn left_hours_ago(f: &Fleet) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.previous = Some("aa".into());
    l.swapped_at = Some(clock() - 16_860);
    f.e.rs.save_ledger(&l).unwrap();
}

/// The target's reading in this cycle: room, and no per-model week.
fn measured_no_model_week() -> Probed {
    rd(0.0, 68.0, None)
}

/// The same reading with a per-model week of `used` percent.
fn measured_with_model_week(used: f64) -> Probed {
    let mut p = measured_no_model_week();
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: used,
        resets_text: None,
        resets_at: Some(clock() + 3 * 86_400),
        observed_at: None,
    }];
    p
}

/// One cycle with `live` as the live login's reading, `aa` read as `target`
/// with `labels`, and every confirming reread answering HTTP 429. Returns
/// the outcome and the number of rereads made.
fn cycle(
    f: &Fleet,
    s: Settings,
    live: Probed,
    target: Probed,
    labels: &[(&str, ProbeLabel)],
) -> (CycleOutcome, usize) {
    REREADS.with(|n| n.set(0));
    let out = run_tuned(f, s, live, &[("aa", target)], labels, Mode::Watch, &|ctx| {
        ctx.reread = Some(reread_429)
    });
    (out, REREADS.with(Cell::get))
}

fn assert_stays(label: &str, f: &Fleet, out: CycleOutcome) {
    let log = f.log();
    assert_ne!(out, CycleOutcome::Swapped, "{label}: {log}");
    assert!(f.live_is("work"), "{label}: {log}");
    assert!(!log.contains("unconfirmed ("), "{label}: {log}");
}

/// The logged sequence: a due threshold swap, a target read in this cycle
/// with no per-model week, a reread that answers HTTP 429. The gate swaps on
/// the cycle's reading, and the swap line says it was not confirmed.
#[test]
fn a_due_swap_onto_a_target_read_with_no_model_week_moves_when_its_reread_answers_429() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        left_hours_ago(&f);
        let (out, rereads) = cycle(&f, s(), exh(100.0, 66.0), measured_no_model_week(), &[]);
        let log = f.log();
        assert_eq!(rereads, 1, "{label}: the target is read again once: {log}");
        assert_eq!(out, CycleOutcome::Swapped, "{label}: {log}");
        assert!(f.live_is("aa"), "{label}: {log}");
        assert!(
            log.contains(" unconfirmed (HTTP 429, reading 0s old)"),
            "{label}: {log}"
        );
    }
}

/// The same due swap, with a per-model week at `--week-at` in the target's
/// reading or in its stored reading only: never taken unread, so it stays.
/// With the target the only login, the decision may make the move a
/// plan-room one, which is not due; a recorded session block on the live
/// login keeps the swap due whatever the decision's reason.
#[test]
fn a_due_swap_onto_a_target_whose_model_week_is_spent_stays_when_its_reread_answers_429() {
    for (label, s) in BOTH {
        let week_at = f64::from(s().week_at);
        for (in_reading, used) in [(true, week_at), (true, 100.0), (false, week_at)] {
            for blocked in [false, true] {
                let f = fleet(&["aa"], &[]);
                left_hours_ago(&f);
                if blocked {
                    f.block("work", "session", clock() + 3600);
                }
                let target = if in_reading {
                    measured_with_model_week(used)
                } else {
                    f.model_week("aa", used);
                    measured_no_model_week()
                };
                let (out, _) = cycle(&f, s(), exh(100.0, 66.0), target, &[]);
                let case = format!("{label}, {used}, in reading {in_reading}, blocked {blocked}");
                assert_stays(&case, &f, out);
            }
        }
    }
}

/// The same due swap onto a target whose only reading in this cycle failed
/// with HTTP 429 and that has nothing stored: its per-model weeks cannot be
/// told, so it is rejected as unknown and the cycle stays (issue #3347). Its
/// last good reading has room, so the decision does choose it.
#[test]
fn a_due_swap_onto_a_target_whose_only_reading_failed_with_nothing_stored_stays() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        left_hours_ago(&f);
        f.history("aa", 1800, 0, 68);
        let labels = [("aa", ProbeLabel::Http429)];
        let (out, rereads) = cycle(&f, s(), exh(100.0, 66.0), unread(), &labels);
        assert_stays(label, &f, out);
        assert_eq!(rereads, 0, "{label}: a failed probe is not read again");
    }
}

/// The live login has room, so the move is an upgrade and not due. The
/// target is read in this cycle with no per-model week, its reread answers
/// HTTP 429, and it is rejected as before: the cycle stays.
#[test]
fn a_swap_that_is_not_due_stays_when_its_target_read_with_no_model_week_rereads_429() {
    for (label, s) in BOTH {
        let f = fleet(&["aa"], &[]);
        let (out, rereads) = cycle(&f, s(), rd(60.0, 60.0, None), rd(0.0, 0.0, None), &[]);
        assert_eq!(rereads, 1, "{label}: the upgrade's target is read again");
        assert_stays(label, &f, out);
    }
}

/// Issue #3706: the same due swap onto a target read in this cycle with no
/// per-model week, where a step recorded a Fable limit for the target, with
/// or without a stated reset. The record is no room for Fable, as a spent
/// per-model week is, so the target is never taken unread and the cycle
/// stays.
#[test]
fn a_due_swap_onto_a_target_with_a_model_limit_record_stays_when_its_reread_answers_429() {
    for (label, s) in BOTH {
        for (stated, blocked) in [(true, false), (true, true), (false, false), (false, true)] {
            let f = fleet(&["aa"], &[]);
            left_hours_ago(&f);
            if blocked {
                f.block("work", "session", clock() + 3600);
            }
            let mut l = f.e.rs.load_ledger().unwrap().unwrap();
            let rec = ModelLimit {
                at: clock() - 600,
                until: clock() + 3 * 86_400,
                stated,
            };
            assert!(
                model_limit::insert(&mut l, &name("aa"), LimitModel::Fable, rec, clock()).unwrap()
            );
            f.e.rs.save_ledger(&l).unwrap();
            let (out, _) = cycle(&f, s(), exh(100.0, 66.0), measured_no_model_week(), &[]);
            assert_stays(
                &format!("{label}, stated {stated}, blocked {blocked}"),
                &f,
                out,
            );
        }
    }
}
