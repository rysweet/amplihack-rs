//! A model check can refuse a plan target after the walk stopped early.

use super::*;
use crate::commands::profile::usage_cmd::CallReply;

/// The walk has no stored figures for the logins after the first target.
/// Refusing it before the swap must leave the rest of this walk available.
fn refused_first(event: bool, checks: impl FnOnce(&mut Ctx)) {
    use crate::commands::profile::rotate::settings::HostModels;
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;
    use amplihack_utils::limit_model::LimitModel;

    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.settings.models = HostModels::of(&[LimitModel::Fable]);
        c.event = event;
        if event {
            f.limit("work", SPEND_LIMIT, t + 3600);
        }
        set("work", rd(t, if event { 20.0 } else { 100.0 }, 20.0));
        for who in ["aspen", "birch", "spare"] {
            set(who, rd(t, 50.0, 30.0));
        }
        checks(&mut c);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(plan_reads(), (1, 1, 0), "{log}");
        assert_eq!(reads("work"), 1);
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        let starts = STARTS.with(|s| s.take());
        assert_eq!(starts[0], starts[1]);
        let lines = lines_with(&log, "wake: swap due");
        assert_eq!(lines.len(), 1, "{log}");
        assert!(lines[0].contains("read 2 of 3"), "{log}");
        assert!(lines[0].contains(Won::LiveBlocked.words()), "{log}");
    });
}

fn spent_model_week(c: &mut Ctx) {
    c.model_read = Some(|_, who, _| {
        let week = if who.as_str() == "aspen" { 100.0 } else { 20.0 };
        Some(model_week::fable(clock(), 50.0, 30.0, week))
    });
}

#[test]
fn a_limit_walk_continues_after_a_spent_model_week() {
    refused_first(true, spent_model_week);
}

#[test]
fn a_full_session_walk_continues_after_a_spent_model_week() {
    refused_first(false, spent_model_week);
}

#[test]
fn a_limit_walk_continues_after_an_entry_call_meets_a_limit() {
    refused_first(true, |c| {
        c.entry_check = Some(|_, who, _, _, _| match who.as_str() {
            "aspen" => CallReply::Limit {
                spend: false,
                reset: Some(clock() + 3600),
            },
            "birch" => CallReply::Accepted,
            other => panic!("unexpected entry call on {other}"),
        });
    });
}

#[test]
fn successive_refusals_exhaust_the_walk_and_report_no_room() {
    use crate::commands::profile::rotate::settings::HostModels;
    use amplihack_utils::limit_model::LimitModel;

    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.settings.models = HostModels::of(&[LimitModel::Fable]);
        set("work", rd(t, 100.0, 20.0));
        set("aspen", rd(t, 50.0, 30.0));
        set("birch", rd(t, 50.0, 30.0));
        set("spare", rd(t, 93.0, 30.0));
        c.model_read = Some(|_, who, _| match who.as_str() {
            "aspen" => Some(model_week::fable(clock(), 50.0, 30.0, 100.0)),
            "birch" => Some(Probed::failed()),
            other => panic!("unexpected model read on {other}"),
        });
        c.entry_check = Some(|_, who, _, _, _| {
            assert_eq!(who.as_str(), "birch");
            CallReply::Limit {
                spend: false,
                reset: Some(clock() + 3600),
            }
        });
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(plan_reads(), (1, 1, 1), "{log}");
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert!(f.live_is("work"), "{log}");
        let lines = lines_with(&log, "wake: swap due");
        assert_eq!(lines.len(), 1, "{log}");
        assert!(lines[0].contains("read 3 of 3"), "{log}");
        assert!(lines[0].contains(Won::NoRoom.words()), "{log}");
        assert!(lines[0].contains("0 with room"), "{log}");
    });
}
