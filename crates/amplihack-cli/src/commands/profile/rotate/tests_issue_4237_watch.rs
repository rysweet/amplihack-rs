//! The named fallback through successive watch cycles, including the
//! confirming read of a plan login above the ceiling.
use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;
use crate::commands::profile::rotate::step_block::note_limit;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use amplihack_utils::rotator_status::swap_record::SwapRecord;

#[test]
fn a_due_session_takes_confirmed_plan_room_before_credits() {
    let f = fleet(&["birch", "elm", "willow"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.credit_fallback = CreditFallback::of("elm");
        set("elm", rd(t, 10., 100.));
        refuse("willow");
        for who in ["birch", "spare"] {
            let mut old = rd(t - 1200, 11., 99.);
            old.observed_at = Some(t - 1200);
            old.passive = true;
            set(who, old);
        }
        // Only the gate can supply the session figure that must reach the swap record.
        c.reread = Some(|ctx, who, left| match who.as_str() {
            "birch" | "spare" => (rd(clock(), 16., 99.), None),
            _ => reread(ctx, who, left),
        });
        for (at, session, week) in [(t, 73., 49.), (t + 60, 83., 50.)] {
            set("work", rd(t, session, week));
            cycle(&mut c, at, Mode::Watch);
            assert!(f.live_is("work"), "{}", f.log());
        }
        set("work", rd(t, 93., 50.));
        let out = cycle(&mut c, t + 120, Mode::Watch);
        let log = f.log();
        assert_eq!(out, CycleOutcome::Swapped, "{log}");
        assert!(f.live_is("birch") || f.live_is("spare"), "{log}");
        let raw = std::fs::read(f.e.rs.dir.join("swap.json")).unwrap();
        let swap: SwapRecord = serde_json::from_slice(&raw).unwrap();
        assert_eq!((swap.reading.session, swap.reading.week), (16, 99), "{log}");
        assert!(swap.overflow.is_none(), "{log}");
    });
}

#[test]
fn a_due_session_can_take_fresh_room_without_a_marked_credit_tier() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings.credit_fallback = CreditFallback::of("elm");
        set("elm", rd(t, 10., 100.));
        set("spare", rd(t, 16., 97.));
        for (at, session) in [(t, 73.), (t + 60, 83.), (t + 120, 93.)] {
            set("work", rd(t, session, 50.));
            cycle(&mut c, at, Mode::Watch);
        }
        assert!(f.live_is("spare"), "{}", f.log());
    });
}

#[test]
fn a_fallback_at_the_ceiling_does_not_swap_back_and_forth() {
    for (ceiling, margin, week) in [(95, 3, 98.), (95, 1, 97.), (80, 5, 90.)] {
        let f = fleet(&[], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            c.settings.credit_fallback = CreditFallback::of("spare");
            c.settings.target_week_max = ceiling;
            c.settings.margin = margin;
            set("work", rd(t, 20., week));
            set("spare", rd(t, 10., ceiling.into()));
            for i in 0..4 {
                cycle(&mut c, t + 60 * i, Mode::Watch);
            }
            assert!(swaps().is_empty(), "{}", f.log());
            assert!(f.live_is("work"), "{}", f.log());
        });
    }
}

/// A watch over `work`, the named fallback `elm` and the other plan logins.
fn watching(f: &Fleet) -> Ctx {
    let mut c = watch(f);
    c.settings.credit_fallback = CreditFallback::of("elm");
    c
}

#[test]
fn a_rising_week_above_the_ceiling_does_not_move_onto_the_fallback_and_back() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        let (mut work, mut elm) = ((20., 97.), (10., 96.));
        set("spare", rd(t, 0., 100.));
        for i in 0..5 {
            set("work", rd(t, work.0, work.1));
            set("elm", rd(t, elm.0, elm.1));
            cycle(&mut c, t + 60 * i, Mode::Watch);
            // Whichever login is live is the one being used.
            let used = if f.live_is("elm") {
                &mut elm
            } else {
                &mut work
            };
            *used = (used.0 + 1., used.1 + 0.5);
        }
        assert!(swaps().is_empty(), "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

#[test]
fn a_rising_week_spends_no_credits_until_the_live_window_is_full() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 100.));
        set("spare", rd(t, 0., 100.));
        for (i, week) in [97., 97.5, 98., 98.5, 99.].into_iter().enumerate() {
            let i = i as i64;
            set("work", rd(t, 20. + i as f64, week));
            cycle(&mut c, t + 60 * i, Mode::Watch);
            assert!(f.live_is("work"), "{}", f.log());
        }
        set("work", rd(t, 25., 100.));
        cycle(&mut c, t + 300, Mode::Watch);
        assert!(f.live_is("elm"), "{}", f.log());
    });
}

#[test]
fn a_rising_forecast_spends_no_credits_while_a_plan_login_has_room() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 100.));
        set("spare", rd(t, 16., 97.));
        for (at, session, week) in [(t, 34., 50.), (t + 60, 57., 52.), (t + 120, 80., 54.)] {
            set("work", rd(t, session, week));
            cycle(&mut c, at, Mode::Watch);
            assert!(f.live_is("work"), "{}", f.log());
        }
        set("work", rd(t, 90., 56.));
        cycle(&mut c, t + 180, Mode::Watch);
        assert!(f.live_is("spare"), "{}", f.log());
    });
}

#[test]
fn a_login_under_the_ceiling_is_taken_before_one_above_it_despite_the_forecast() {
    let f = fleet(&["elm", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 100.));
        set("spare", rd(t, 16., 97.));
        set("birch", rd(t, 79., 40.));
        for (at, session) in [(t, 50.), (t + 60, 73.), (t + 120, 96.)] {
            set("work", rd(t, session, 50.));
            cycle(&mut c, at, Mode::Watch);
        }
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

#[test]
fn a_rising_session_does_not_move_onto_a_fallback_at_the_ceiling_and_back() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 95.));
        set("spare", rd(t, 0., 100.));
        for (at, session) in [(t, 34.), (t + 60, 57.), (t + 120, 80.), (t + 180, 81.)] {
            set("work", rd(t, session, 50.));
            cycle(&mut c, at, Mode::Watch);
        }
        assert!(swaps().is_empty(), "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

/// Three watch cycles a minute apart in which `work`, at week 50, reads the
/// `sessions` given, so that its session cannot last at the third. `elm` is
/// the fallback; `spare` has no week left.
fn rising_past(c: &mut Ctx, t: i64, sessions: [f64; 3], before_third: impl FnOnce()) {
    set("spare", rd(t, 0., 100.));
    let mut before_third = Some(before_third);
    for (i, session) in sessions.into_iter().enumerate() {
        if i == 2 {
            before_third.take().expect("once")();
        }
        set("work", rd(t, session, 50.));
        cycle(c, t + 60 * i as i64, Mode::Watch);
    }
}

#[test]
fn a_forecast_does_not_move_onto_a_fallback_that_met_a_limit() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 50.));
        rising_past(&mut c, t, [34., 57., 80.], || {
            let until = Some(t + 3600);
            note_limit(&f.e.root, &name("elm"), t + 110, until, LimitKind::Session);
        });
        assert!(swaps().is_empty(), "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

#[test]
fn a_forecast_does_not_move_onto_a_fallback_that_cannot_last_either() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 75., 50.));
        rising_past(&mut c, t, [10., 40., 70.], || {});
        assert!(swaps().is_empty(), "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

/// `elm` has 11 points of week left, too few for the plan decision to take
/// it off a login with 12, so the fallback hook makes the forecast's move.
#[test]
fn a_forecast_move_onto_the_fallback_is_logged_and_recorded_as_plan_room() {
    let f = fleet(&["elm"], &[]);
    private_run(&f, |t| {
        let mut c = watching(&f);
        set("elm", rd(t, 10., 89.));
        rising_past(&mut c, t, [48., 68., 88.], || {});
        let log = f.log();
        assert!(f.live_is("elm"), "{log}");
        assert_eq!(swaps(), [Reason::Projected], "{log}");
        assert!(
            log.contains("credit fallback elm taken on its own plan room"),
            "{log}"
        );
        assert!(!log.contains("moving onto credit fallback"), "{log}");
        let raw = std::fs::read(f.e.rs.dir.join("swap.json")).unwrap();
        let swap: SwapRecord = serde_json::from_slice(&raw).unwrap();
        assert!(swap.overflow.is_none(), "{log}");
    });
}
