//! The named fallback through successive watch cycles, including the
//! confirming read of a plan login above the ceiling.
use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;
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
