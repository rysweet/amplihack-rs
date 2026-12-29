//! Issue #3707: a due swap onto a target that the cycle read with no
//! per-model week is not lost when the confirming reread answers HTTP 429.
//! Wired from `prelude.rs`.
//!
//! The logged sequence: the live login is at 100% of its session, so the
//! swap is due at its threshold. The target was left hours earlier and is
//! read in this cycle with room and with no per-model week at all, the usual
//! case for a login that has not used a separately limited model this week.
//! Its confirming reread answers HTTP 429. Issue #3848 withdraws the
//! acceptance this issue added: the gate rejects the target and the cycle
//! stays. A target whose per-model weeks cannot be
//! told, because its only reading failed and nothing is stored, stays
//! rejected (issue #3347), as does one whose per-model week is spent or that
//! a step recorded as limited on a model (issue #3706). A swap that is not
//! due is unchanged.
//!
//! Issue #3714: a step's record of a Fable limit on the target, standing
//! with or without a stated reset, keeps the swap off in two ways. With the
//! default settings, the record leaves the target no room, so the decision
//! does not choose it and nothing is read again. With
//! `--overflow-ignores-model-week Fable` and an overflow login, the decision
//! may take a login that lacks only Fable room (issue #3689), so it chooses
//! the target. The reread answers HTTP 429, the record keeps the target from
//! being taken on its reading, and the line that rejects it names the record.
//! Both hold when the cycle decides on the target's reading kept from a
//! recent cycle (issue #3709) in place of a read. A record that has ended
//! no longer counts: one past its stated reset, one with no stated reset
//! written seven days ago, and one whose stated reset is the cycle's own
//! second. The target is then taken on a confirming read with room.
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
use crate::commands::profile::rotate::settings::{ModelSet, Settings};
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

/// The gate's confirming reread: counted, and a fresh reading with room
/// and no per-model week.
fn reread_room(ctx: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    REREADS.with(|n| n.set(n.get() + 1));
    (rd(0.0, 68.0, Some((ctx.now)())), None)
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

/// Issue #3714: the same reading kept from a recent cycle, as
/// `Stored::usable` gives it: carried, and dated a minute before the cycle.
fn kept_no_model_week() -> Probed {
    Probed {
        carried: true,
        observed_at: Some(clock() - 60),
        ..measured_no_model_week()
    }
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
    cycle_with(f, s, live, &[("aa", target)], labels)
}

/// [`cycle`] with each other login read as `table` gives.
fn cycle_with(
    f: &Fleet,
    s: Settings,
    live: Probed,
    table: &[(&str, Probed)],
    labels: &[(&str, ProbeLabel)],
) -> (CycleOutcome, usize) {
    REREADS.with(|n| n.set(0));
    let out = run_tuned(f, s, live, table, labels, Mode::Watch, &|ctx| {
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

/// Issue #3714: the target's `reject:` lines name the Fable record.
fn assert_names_record(label: &str, log: &str) {
    let rejects: Vec<&str> = log.lines().filter(|l| l.contains("reject: aa ")).collect();
    assert!(!rejects.is_empty(), "{label}: {log}");
    assert!(
        rejects.iter().all(|l| l.contains("Fable")),
        "{label}: {log}"
    );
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
                    f.limit("work", "session", clock() + 3600);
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
/// stays. Issue #3714: the target has no room at all, so the decision does
/// not choose it and nothing is read again.
#[test]
fn a_due_swap_onto_a_target_with_a_model_limit_record_stays_and_is_not_read_again() {
    stays_unchosen_with_a_standing_record(measured_no_model_week);
}

/// Issue #3714: the same, with `--overflow-ignores-model-week Fable` and an
/// overflow login. The decision chooses the target, whose reread answers
/// HTTP 429. The record keeps it from being taken on its reading: the cycle
/// stays, and the line that rejects the target names the record.
#[test]
fn with_fable_named_a_due_swap_onto_a_target_with_a_model_limit_record_stays_on_its_429() {
    stays_rejected_with_a_standing_record(measured_no_model_week);
}

/// Issue #3714: the same two, where the cycle decides on the target's
/// reading kept from a recent cycle with no per-model week (issue #3709).
#[test]
fn a_due_swap_onto_a_kept_target_with_a_model_limit_record_stays_and_is_not_read_again() {
    stays_unchosen_with_a_standing_record(kept_no_model_week);
}

/// Issue #3714: as above, with `--overflow-ignores-model-week Fable`.
#[test]
fn with_fable_named_a_due_swap_onto_a_kept_target_with_a_model_limit_record_stays_on_its_429() {
    stays_rejected_with_a_standing_record(kept_no_model_week);
}

/// A standing record with and without a stated reset, each with and without
/// a recorded session block on `work`.
const STANDING: [(bool, bool); 4] = [(true, false), (true, true), (false, false), (false, true)];

/// Issue #3714: writes `rec`, a step's record of a Fable limit on `aa`, as
/// the step writes it at `rec.at`, and checks that the ledger keeps it: a
/// record that is not valid is dropped when the ledger loads.
fn record_fable(f: &Fleet, rec: ModelLimit) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    let written = model_limit::insert(&mut l, &name("aa"), LimitModel::Fable, rec, rec.at);
    assert_eq!(written, Ok(true), "{rec:?}");
    f.e.rs.save_ledger(&l).unwrap();
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.model_limits.get("aa", LimitModel::Fable), Some(&rec));
}

/// `aa`, left hours ago, with a Fable record that started ten minutes ago
/// and ends in three days, `stated` or not, and `work` blocked or not.
fn with_standing_record(f: &Fleet, stated: bool, blocked: bool) {
    left_hours_ago(f);
    if blocked {
        f.limit("work", "session", clock() + 3600);
    }
    record_fable(
        f,
        ModelLimit {
            at: clock() - 600,
            until: clock() + 3 * 86_400,
            stated,
            credit: false,
        },
    );
}

/// A due swap onto `aa`, read as `target`, with a standing Fable record and
/// the default settings: `aa` is the only other login, and the decision
/// reads its Fable week as full, so it does not choose `aa` and makes no
/// reread. The cycle line shows that week.
fn stays_unchosen_with_a_standing_record(target: fn() -> Probed) {
    for (label, s) in BOTH {
        for (stated, blocked) in STANDING {
            let f = fleet(&["aa"], &[]);
            with_standing_record(&f, stated, blocked);
            let (out, rereads) = cycle(&f, s(), exh(100.0, 66.0), target(), &[]);
            let case = format!("{label}, stated {stated}, blocked {blocked}");
            assert_stays(&case, &f, out);
            let log = f.log();
            assert_eq!(rereads, 0, "{case}: the target is not chosen: {log}");
            assert!(log.contains(" aa:s=0%,w=100%(Fable)"), "{case}: {log}");
        }
    }
}

/// The same with `--overflow-ignores-model-week Fable` and `credit`, an
/// overflow login with room: the decision chooses `aa`, which lacks only
/// Fable room, ahead of overflow, and reads it again once.
fn stays_rejected_with_a_standing_record(target: fn() -> Probed) {
    for (label, s) in BOTH {
        for (stated, blocked) in STANDING {
            let f = fleet(&["aa", "credit"], &[]);
            f.mark_overflow("credit");
            with_standing_record(&f, stated, blocked);
            let s = Settings {
                overflow_ignores_model_week: ModelSet::of(&["Fable"]),
                ..s()
            };
            let table = [("aa", target()), ("credit", rd(0.0, 0.0, None))];
            let (out, rereads) = cycle_with(&f, s, exh(100.0, 66.0), &table, &[]);
            let case = format!("{label}, stated {stated}, blocked {blocked}");
            assert_stays(&case, &f, out);
            let log = f.log();
            assert_eq!(rereads, 1, "{case}: the target is read again once: {log}");
            assert_names_record(&case, &log);
        }
    }
}

/// Issue #3714: the same due swap onto a target read in this cycle with no
/// per-model week, whose Fable record has ended. The record no longer
/// counts, so a confirming read with room takes the target (issue #3848: on
/// that read, not on the earlier one).
#[test]
fn a_due_swap_onto_a_target_whose_model_limit_record_ended_moves_on_its_confirming_read() {
    moves_past_an_ended_record(measured_no_model_week);
}

/// Issue #3714: the same, on the target's reading kept from a recent cycle.
#[test]
fn a_due_swap_onto_a_kept_target_whose_model_limit_record_ended_moves_on_its_confirming_read() {
    moves_past_an_ended_record(kept_no_model_week);
}

/// The `which`th record of a Fable limit that has ended by the fixture's
/// clock, which `fleet` sets: past its stated reset, written seven days ago
/// with no stated reset, or with its stated reset at the cycle's own second.
fn ended(which: usize) -> ModelLimit {
    let (day, now) = (86_400, clock());
    let unstated = now - 7 * day - 600;
    let records = [
        ModelLimit {
            at: now - 2 * day,
            until: now - 3600,
            stated: true,
            credit: false,
        },
        ModelLimit {
            at: unstated,
            until: unstated + 7 * day,
            stated: false,
            credit: false,
        },
        ModelLimit {
            at: now - 600,
            until: now,
            stated: true,
            credit: false,
        },
    ];
    records[which]
}

/// A due swap onto `aa`, read as `target`, with each [`ended`] record, made
/// after the fleet sets the clock. No block is written on `work`.
fn moves_past_an_ended_record(target: fn() -> Probed) {
    for (label, s) in BOTH {
        for which in 0..3 {
            let f = fleet(&["aa"], &[]);
            left_hours_ago(&f);
            let rec = ended(which);
            record_fable(&f, rec);
            REREADS.with(|n| n.set(0));
            let table = [("aa", target())];
            let out = run_tuned(
                &f,
                s(),
                exh(100.0, 66.0),
                &table,
                &[],
                Mode::Watch,
                &|ctx| ctx.reread = Some(reread_room),
            );
            let log = f.log();
            let case = format!("{label}, {rec:?}");
            assert_eq!(REREADS.with(Cell::get), 1, "{case}: read again once: {log}");
            assert_eq!(out, CycleOutcome::Swapped, "{case}: {log}");
            assert!(f.live_is("aa"), "{case}: {log}");
        }
    }
}

#[test]
fn issue_4153_only_an_omitted_week_counts_as_no_counted_week_after_a_429() {
    use crate::commands::profile::rotate::settings::HostModels;

    let f = fleet(&["aa"], &[]);
    left_hours_ago(&f);
    let mut s =
        crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter();
    s.models = HostModels::of(&[LimitModel::Opus]);
    let target = measured_with_model_week(100.0);
    let (out, _) = cycle(&f, s, exh(100.0, 66.0), target, &[]);
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("aa"), "{}", f.log());
    assert!(f.log().contains("unconfirmed ("), "{}", f.log());
}
