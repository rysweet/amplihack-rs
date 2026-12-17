//! Issue #3734: which live plan logins can still run for the hold after a
//! usage read of the cycle answered HTTP 429, through the real watch cycle
//! and the fixture of `tests_issue_3728_walk_unread.rs`: the plan login
//! `aspen` answers HTTP 429, `spare` is spent, and the walk decides an
//! `overflow-in` move onto the credit login `damson`, which it did not read.
//!
//! - While the live login can still run, the cycle enters no unread credit
//!   login: it stays with no call. One model's week at 100% does not stop a
//!   live plan login, and nor does a read of it that failed. The real
//!   decision makes no move on a failed live reading, so that case is tested
//!   on the confirmation step itself.
//! - A live login that is blocked, whose all-models week is at 100%, or that
//!   is on the exclude list cannot still run, so issue #3778's rule stands:
//!   the unread `damson` is a target and its accepted entry call decides.
//!
//! The tests assert on the outcome, the decision, which login is live and
//! the calls.

use super::unread_logins::unread_credit_with;
use super::*;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::rotate::ledger::SPEND_LIMIT;
use crate::commands::profile::usage_parse::UsageWindow;

/// Puts the live login `work` on the exclude list, with the proof that lets
/// the cycle move it out (issue #2218, S4): the ledger names `work` and the
/// account in `~/.claude.json` is the one recorded for `work`.
pub(super) fn exclude_live(f: &Fleet) {
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::expected;
    use crate::commands::profile::rotate::account::Account;
    config::update(&f.e.root, ReadMode::Editable, |c| {
        c.exclude.push(name("work"));
        Ok(())
    })
    .unwrap();
    let raw = std::fs::read(f.e.home.join(".claude.json")).unwrap();
    let account = Account::from_claude_json(&raw).unwrap();
    expected::record(&State::new(&f.e.root).unwrap(), &name("work"), &account).unwrap();
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    l.live = Some("work".into());
    l.hand_suspect = None;
    f.e.rs.save_ledger(&l).unwrap();
}

/// [`rd`] with the all-models week at 20% and one model's week at 100%.
fn one_model_week_spent(t: i64, session: f64) -> Probed {
    let mut p = rd(t, session, 20.0);
    p.windows.week_models = vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 100.0,
        resets_at: Some(t + 2 * DAY),
        resets_text: None,
        observed_at: None,
    }];
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
}

/// Asserts a stay on `work` with no call and no overflow tag.
fn stays(kept: bool, (f, outcome, log): (Fleet, CycleOutcome, String)) {
    assert_ne!(outcome, CycleOutcome::Swapped, "kept={kept}: {log}");
    assert!(f.live_is("work"), "kept={kept}: {log}");
    assert!(calls().is_empty(), "kept={kept}: no entry call: {log}");
    assert_eq!(recorded_tag(&f), None, "kept={kept}: no overflow move");
}

/// Asserts the move onto `damson` on its one accepted entry call.
fn moves(kept: bool, (f, outcome, log): (Fleet, CycleOutcome, String)) {
    assert_eq!(outcome, CycleOutcome::Swapped, "kept={kept}: {log}");
    assert!(f.live_is("damson"), "kept={kept}: {log}");
    assert_eq!(calls(), ["damson"], "kept={kept}: one entry call");
}

/// `work` has its session at 50% and one model's week at 100%, which makes
/// its reading exhausted and a swap due, but does not stop it.
#[test]
fn a_live_plan_login_with_one_model_week_spent_can_still_run_so_the_cycle_stays() {
    for kept in [false, true] {
        let out = unread_credit_with(kept, |_, _, t| set("work", one_model_week_spent(t, 50.0)));
        stays(kept, out);
    }
}

/// What the confirmation step (`fresh::settle_timed`) makes of the move the
/// walk makes after a 429: `overflow-in` onto the credit login `damson`,
/// with `aspen`'s read refused, `work`'s read failed, or at 100% of its
/// session when `live_spent`, and `damson` read as `target`. The real decision makes no move on a failed live reading, so
/// the move is handed to the step as the walk would hand it.
fn settled(live_spent: bool, target: Probed) -> Decision {
    use crate::commands::profile::rotate::decide::target_seen::Extra;
    use crate::commands::profile::rotate::fresh::{self, Reread};
    use crate::commands::profile::rotate::observe::{decide_with, snapshot};
    let f = fleet(&["aspen", "damson"], &[]);
    let mut decided = Decision::Alert;
    private_run(&f, |t| {
        let c = watch(&f);
        f.mark_overflow("damson");
        let snap = snapshot(&c, &State::new(c.store.root()).unwrap()).unwrap();
        let mut extra = Extra::default();
        extra.labels.insert(name("aspen"), ProbeLabel::Http429);
        let probes = vec![
            (name("aspen"), unread()),
            (name("damson"), target),
            (name("spare"), rd(t, 50.0, 100.0)),
        ];
        let live = if live_spent {
            rd(t, 100.0, 20.0)
        } else {
            unread()
        };
        let mut m = decide_with(&c, &snap, live, probes, t, &extra).unwrap();
        m.decision = onto_damson();
        let again =
            |live, probes, extra: &Extra, at| decide_with(&c, &snap, live, probes, at, extra);
        let budget = Duration::from_secs(60);
        let m = fresh::settle_timed(
            &c,
            &snap,
            m,
            Reread::Allowed,
            budget,
            || Duration::ZERO,
            again,
        );
        decided = m.unwrap().decision;
    });
    decided
}

fn onto_damson() -> Decision {
    Decision::Swap {
        reason: Reason::OverflowIn,
        to: name("damson"),
    }
}

/// `work`'s own read fails. That is no evidence that it cannot serve, so the
/// move onto `damson`, whose read said nothing, becomes a stay. With `work`
/// at 100% of its session it stands.
#[test]
fn a_live_plan_login_whose_read_failed_can_still_run_so_the_move_is_held() {
    assert_eq!(settled(false, unread()), Decision::Stay);
    assert_eq!(settled(true, unread()), onto_damson());
}

/// `damson` was read in the cycle and the read showed no figures: a failed
/// reading that is not unknown. It counts as read, so the move stands while
/// `work` can still run.
#[test]
fn a_credit_login_read_with_no_figures_counts_as_read_so_the_move_stands() {
    let no_figures =
        crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::expired();
    assert_eq!(no_figures.reading, Reading::Failed);
    assert_eq!(settled(false, no_figures), onto_damson());
}

/// `work` reads 50% of its session and has a recorded block. The call that
/// checks whether the block has ended is declined, so the block holds.
#[test]
fn a_blocked_live_plan_login_cannot_run_so_the_unread_credit_login_is_entered_on_its_call() {
    for kept in [false, true] {
        let out = unread_credit_with(kept, |f, c, t| {
            c.call_check = Some(super::end::call_blocked_live);
            f.block("work", SPEND_LIMIT, t + 4 * 3600);
            set("work", rd(t, 50.0, 20.0));
        });
        moves(kept, out);
    }
}

/// `work` reads 50% of its session and 100% of its all-models week.
#[test]
fn a_live_plan_login_with_its_all_models_week_spent_cannot_run_so_the_move_is_made() {
    for kept in [false, true] {
        moves(
            kept,
            unread_credit_with(kept, |_, _, t| set("work", rd(t, 50.0, 100.0))),
        );
    }
}

/// `work` reads 50% of its session and is on the exclude list, which the
/// cycle leaves (issue #2218).
#[test]
fn an_excluded_live_plan_login_cannot_run_so_the_unread_credit_login_is_entered_on_its_call() {
    for kept in [false, true] {
        let out = unread_credit_with(kept, |f, _, t| {
            exclude_live(f);
            set("work", rd(t, 50.0, 20.0));
        });
        moves(kept, out);
    }
}

/// Round 6, finding 29: the live login `work` is a credit login with a
/// standing block, so it cannot run. The plan login `alder` answers HTTP 429
/// and has a reading kept from four minutes before with room. Issue #3962:
/// the walk reads on after that 429, and `birch` and `spare` answer 429 as
/// well. The cycle moves onto `alder` on its kept reading, unconfirmed, as
/// it would for a live plan login that cannot run. Each login is read once.
#[test]
fn a_blocked_live_credit_login_takes_the_unconfirmed_move_after_a_429() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.call_check = Some(super::end::call_blocked_live);
        f.mark_overflow("work");
        f.block("work", SPEND_LIMIT, t + 3600);
        set("work", rd(t, 40.0, 20.0));
        refuse("alder");
        refuse("spare");
        refuse("birch");
        f.history("alder", 240, 0, 13);
        keep(&mut c, "alder", rd(t - 240, 0.0, 13.0), t - 240);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("alder"), "{log}");
        assert_eq!((reads("work"), reads("alder")), (1, 1), "{log}");
        assert_eq!((reads("birch"), reads("spare")), (1, 1), "{log}");
        assert!(calls().is_empty(), "no call on a plan login: {log}");
    });
}
