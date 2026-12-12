//! Enabled margins include elapsed ends in real watch and one-shot cycles.
use super::*;
use crate::commands::profile::sign_in_end::utc;
use crate::commands::profile::tests_sign_in_end::StandIn;

const MARGIN: i64 = 7200;

fn ends(ctx: &mut Ctx, t: i64, live: i64, spare: Option<i64>) -> StandIn {
    let s = StandIn::new();
    s.answer("live", &utc(Some(t + live)));
    if let Some(end) = spare {
        s.answer("spare", &utc(Some(t + end)));
    }
    ctx.sign_in_claude = s.claude();
    ctx.settings.upgrade_margin = 100;
    s
}

#[test]
fn issue_3808_expiry_margin_filters_elapsed_exact_and_near_ends_in_both_modes() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for offset in [-DAY, -1, 0, 1, MARGIN, MARGIN + 1] {
            let f = fleet(&[], &[]);
            private_run(&f, |t| {
                let mut ctx = watch(&f);
                let _s = ends(&mut ctx, t, 30 * DAY, Some(offset));
                set("work", rd(t, 96.0, 20.0));
                set("spare", rd(t, 10.0, 10.0));
                let before = std::fs::read(f.e.live()).unwrap();
                let outcome = cycle(&mut ctx, t, mode);
                if offset <= MARGIN {
                    assert_ne!(outcome, CycleOutcome::Swapped, "{offset}: {}", f.log());
                    assert_eq!(reads("spare"), 0, "filtered before usage");
                    assert_eq!(std::fs::read(f.e.live()).unwrap(), before);
                    assert!(f.log().contains("spare"), "{}", f.log());
                } else {
                    assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
                    assert!(f.live_is("spare"), "{}", f.log());
                }
            });
        }
    }
}

#[test]
fn issue_3808_expiry_zero_disables_advance_margin_but_never_allows_elapsed_targets() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for offset in [Some(-DAY), Some(-1), Some(0), Some(1), None] {
            let f = fleet(&[], &[]);
            private_run(&f, |t| {
                let mut ctx = watch(&f);
                let _s = ends(&mut ctx, t, -DAY, offset);
                ctx.settings.sign_in_end_margin = 0;
                set("work", rd(t, 96.0, 20.0));
                set("spare", rd(t, 10.0, 10.0));
                let before = std::fs::read(f.e.live()).unwrap();
                let outcome = cycle(&mut ctx, t, mode);
                if offset.is_some_and(|end| end <= 0) {
                    assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
                    assert!(f.live_is("work"), "{}", f.log());
                    assert_eq!(reads("spare"), 0, "elapsed target excluded before usage");
                    assert_eq!(std::fs::read(f.e.live()).unwrap(), before);
                } else {
                    assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
                    assert!(f.live_is("spare"), "{}", f.log());
                }
            });
        }
    }
}

#[test]
fn issue_3808_expiry_proactive_swap_happens_in_detecting_cycle_below_thresholds() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for offset in [-DAY, -1, 0, 1, MARGIN, MARGIN + 1] {
            let f = fleet(&[], &[]);
            private_run(&f, |t| {
                let mut ctx = watch(&f);
                let _s = ends(&mut ctx, t, offset, Some(20 * DAY));
                set("work", rd(t, 10.0, 10.0));
                // Less room than live is fine: its sign-in is ending.
                set("spare", rd(t, 40.0, 40.0));
                let outcome = cycle(&mut ctx, t, mode);
                if offset <= MARGIN {
                    assert_eq!(outcome, CycleOutcome::Swapped, "{offset}: {}", f.log());
                    assert!(f.live_is("spare"), "{}", f.log());
                    assert!(f.log().contains("reason=sign-in-end"), "{}", f.log());
                } else {
                    assert_eq!(outcome, CycleOutcome::Stayed, "{}", f.log());
                    assert!(f.live_is("work"));
                }
            });
        }
    }
}

#[test]
fn issue_3808_expiry_zero_disables_proactive_rotation_and_no_target_is_explained() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for margin in [0, MARGIN as u64] {
            let f = fleet(&[], &[]);
            private_run(&f, |t| {
                let mut ctx = watch(&f);
                let _s = ends(&mut ctx, t, -DAY, Some(-DAY));
                ctx.settings.sign_in_end_margin = margin;
                set("work", rd(t, 10.0, 10.0));
                set("spare", rd(t, 40.0, 40.0));
                let before = std::fs::read(f.e.live()).unwrap();
                assert_eq!(
                    cycle(&mut ctx, t, mode),
                    CycleOutcome::Stayed,
                    "{}",
                    f.log()
                );
                assert_eq!(std::fs::read(f.e.live()).unwrap(), before);
                assert_eq!(
                    f.log().contains("no eligible target"),
                    margin != 0,
                    "{}",
                    f.log()
                );
                // An elapsed reported end is not ownership-authorized
                // ended-login evidence and creates no needs-sign-in marker.
                assert!(
                    f.e.rs
                        .load_ledger()
                        .unwrap()
                        .unwrap()
                        .needs_sign_in
                        .is_empty()
                );
            });
        }
    }
}
