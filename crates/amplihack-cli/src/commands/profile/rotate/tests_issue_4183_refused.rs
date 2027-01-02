//! A model check can refuse a plan target after the walk stopped early.

use super::*;
use crate::commands::profile::rotate::settings::HostModels;
use crate::commands::profile::usage_cmd::CallReply;
use amplihack_utils::limit_model::LimitModel;

fn model_watch(f: &Fleet) -> Ctx {
    let mut c = watch(f);
    c.settings = reporter_deployed();
    c.settings.models = HostModels::of(&[LimitModel::Fable]);
    c
}

/// A limit event starts without held readings. On an interval, the gate
/// could choose a held login itself unless it hands the refusal straight back.
fn refused_first(event: bool, checks: impl FnOnce(&mut Ctx)) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;

    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
        c.event = event;
        if event {
            f.limit("work", SPEND_LIMIT, t + 3600);
        } else {
            for who in ["aspen", "birch", "spare"] {
                keep(&mut c, who, rd(t - 60, 50.0, 30.0), t - 60);
            }
            c.reread = Some(|_, who, _| panic!("the walk should read {who}"));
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
        assert_eq!(starts.len(), 2, "{log}");
        assert_eq!(starts[0], starts[1]);
        assert_eq!(lines_with(&log, "wake: read").len(), 1, "{log}");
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
fn a_refusal_returns_to_the_walk_before_the_gate_reads_a_held_login() {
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
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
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

fn take_aspen_after_measurement(c: &mut Ctx) -> tempfile::TempDir {
    use crate::commands::profile::rotate::prelude::shared_live::{self, SharedLive};

    let dir = tempfile::tempdir().unwrap();
    c.settings.shared_live = SharedLive::of(Some(dir.path()));
    c.measure = Some(|ctx, snap| {
        let m = measure(ctx, snap)?;
        let dir = ctx.settings.shared_live.dir().unwrap();
        shared_live::write(dir, "other.json", Some("aspen"), clock()).unwrap();
        Ok(m)
    });
    dir
}

/// Another rotator takes aspen after the walk pauses. The gate tries
/// birch on its held reading before it returns to aspen. Both are refused.
fn gate_tried_birch(birch: impl FnOnce(i64), count: usize) {
    use crate::commands::profile::rotate::prelude::shared_live;

    let f = fleet(&["aspen", "birch", "cedar"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
        let _dir = take_aspen_after_measurement(&mut c);
        keep(&mut c, "aspen", rd(t - 60, 10.0, 20.0), t - 60);
        keep(&mut c, "birch", rd(t - 60, 60.0, 30.0), t - 60);
        set("work", rd(t, 100.0, 20.0));
        set("aspen", rd(t, 10.0, 20.0));
        birch(t);
        set("cedar", rd(t, 50.0, 30.0));
        set("spare", rd(t, 50.0, 30.0));
        spent_model_week(&mut c);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(
            ["aspen", "birch", "cedar", "spare"].map(reads),
            [1, 1, 1, 0],
            "{log}"
        );
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("cedar"), "{log}");
        assert!(log.contains(shared_live::AGAIN), "{log}");
        assert_eq!(lines_with(&log, "wake: read").len(), 1, "{log}");
        assert!(
            log.contains(&format!("wake: swap due, read {count} of 4")),
            "{log}"
        );
    });
}

#[test]
fn a_resumed_walk_skips_a_login_the_gate_read_and_found_spent() {
    gate_tried_birch(|t| set("birch", model_week::fable(t, 60.0, 30.0, 100.0)), 3);
}

#[test]
fn a_resumed_walk_skips_a_login_that_refused_the_gate_read() {
    gate_tried_birch(|_| refuse("birch"), 2);
}

#[test]
fn a_resumed_event_walk_keeps_the_gate_read_of_a_carried_login() {
    carried_gate_read(|t| set("birch", rd(t, 96.0, 30.0)), 4);
}

/// The gate tries a carried reading for birch before the walk exhausts its queue.
pub(super) fn carried_gate_read(birch: impl FnOnce(i64), answered: usize) {
    use crate::commands::profile::rotate::spend_blocks::SPEND_LIMIT;

    let f = fleet(&["aspen", "birch", "cedar"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
        let _dir = take_aspen_after_measurement(&mut c);
        c.event = true;
        f.limit("work", SPEND_LIMIT, t + 3600);
        keep(&mut c, "birch", rd(t - 60, 20.0, 30.0), t - 60);
        set("work", rd(t, 20.0, 20.0));
        set("aspen", rd(t, 10.0, 20.0));
        birch(t);
        for who in ["cedar", "spare"] {
            set(who, rd(t, 96.0, 30.0));
        }
        spent_model_week(&mut c);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(
            ["aspen", "birch", "cedar", "spare"].map(reads),
            [1, 1, 1, 1],
            "{log}"
        );
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert!(
            log.contains(&format!("wake: swap due, read {answered} of 4 plan logins")),
            "{log}"
        );
    });
}

/// The batch reads birch and rechecks aspen. Aspen wins on room but
/// fails the model check. Birch already answered, so no more reads are due.
#[test]
fn a_refusal_can_take_the_other_login_confirmed_in_the_first_batch() {
    let f = fleet(&["aspen", "birch", "cedar"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
        failed_after_full_week(&f, t);
        keep(&mut c, "aspen", rd(t - 60, 93.5, 30.0), t - 60);
        set("aspen", rd(t, 10.0, 30.0));
        for who in ["birch", "cedar", "spare"] {
            set(who, rd(t, 50.0, 30.0));
        }
        spent_model_week(&mut c);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(
            ["aspen", "birch", "cedar", "spare"].map(reads),
            [1, 1, 0, 0],
            "{log}"
        );
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch"), "{log}");
        assert!(log.contains(Won::LiveBlocked.words()), "{log}");
    });
}

#[test]
fn a_refusal_after_the_walk_deadline_leaves_the_rest_unread() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = model_watch(&f);
        c.measure = Some(|ctx, snap| {
            let mut m = measure(ctx, snap)?;
            m.seen.extra.pending_walk.as_mut().unwrap().expire();
            Ok(m)
        });
        set("work", rd(t, 100.0, 20.0));
        for who in ["aspen", "birch", "spare"] {
            set(who, rd(t, 50.0, 30.0));
        }
        spent_model_week(&mut c);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(plan_reads(), (1, 0, 0), "{log}");
        assert_eq!(outcome, CycleOutcome::Alerted, "{log}");
        assert!(f.live_is("work"), "{log}");
        assert!(log.contains(ProbeLabel::NotReadDeadline.as_str()), "{log}");
    });
}

fn duplicate_spare(f: &Fleet) {
    use crate::commands::profile::rotate::tests_swap::{login, private};
    private(
        &f.e.root.join("aspen/.claude.json"),
        r#"{"oauthAccount":{"accountUuid":"u-spare","emailAddress":"spare@example.com"}}"#,
    );
    login(&f.e.slot("aspen"));
}

#[test]
fn a_repeat_refusal_does_not_repeat_the_alert() {
    use crate::commands::profile::rotate::cycle::attempt::{self, Attempt};
    use crate::commands::profile::rotate::log::{RotateLog, Sink};

    let f = fleet(&["aspen"], &[]);
    private_run(&f, |t| {
        let c = watch(&f);
        duplicate_spare(&f);
        set("work", rd(t, 100.0, 20.0));
        set("aspen", rd(t, 50.0, 30.0));
        set("spare", rd(t, 50.0, 30.0));
        let state = State::new(&f.e.root).unwrap();
        let mut ledger = c.rs.load_ledger().unwrap().unwrap();
        let log = RotateLog::open(&c.rs.log, &c.rs.log1).unwrap();
        let mut out = Sink::new(Some(log), false, true);
        // Replay the same choice directly. A normal second cycle would
        // omit both profiles before reaching swap authorization.
        let choice = measure(&c, &snapshot(&c, &state).unwrap()).unwrap();
        for _ in 0..2 {
            let mut snap = snapshot(&c, &state).unwrap();
            let result = attempt::run(&c, &state, &mut snap, &choice, &mut out, &mut ledger, t);
            assert!(matches!(result.unwrap(), Attempt::Claimed));
            assert_eq!(alerts(&f.log()).len(), 1, "{}", f.log());
        }
    });
}

#[test]
fn claimed_target_resumes_a_watch_that_stopped_at_the_first_plan() {
    use crate::commands::profile::rotate::settings::CreditFallback;
    for credits in [false, true] {
        let f = fleet(&["aspen", "birch"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            c.settings = reporter_deployed();
            duplicate_spare(&f);
            set("work", rd(t, 100.0, 20.0));
            set("aspen", rd(t, 50.0, 30.0));
            set("spare", rd(t, 50.0, 30.0));
            c.settings.credit_fallback = CreditFallback::of("birch");
            set("birch", rd(t, if credits { 100.0 } else { 50.0 }, 30.0));
            assert_eq!(
                cycle(&mut c, t, Mode::Watch),
                CycleOutcome::Swapped,
                "{}",
                f.log()
            );
            assert!(f.live_is("birch"), "{}", f.log());
            assert_eq!(calls().contains(&"birch".to_string()), credits);
        });
    }
}
