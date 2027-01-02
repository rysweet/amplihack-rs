//! The credit fallback still competes for plan work. Above the ceiling it
//! takes that work only if no other plan login can.
use super::*;
use crate::commands::profile::rotate::settings::CreditFallback;

fn fallback(who: &'static str) -> Settings {
    Settings {
        credit_fallback: CreditFallback::of(who),
        ..credit_settings()
    }
}

#[test]
fn above_the_ceiling_the_fallback_loses_even_with_the_most_room() {
    for overflow in [false, true] {
        let f = fleet(&["third"], &[]);
        if overflow {
            f.mark_overflow("work");
        }
        let out = run_with(
            &f,
            fallback("spare"),
            exh(100.0, 99.0),
            &[
                ("spare", rd(1.0, 96.0, None)),
                ("third", rd(20.0, 99.0, None)),
            ],
            Mode::Watch,
        );
        assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("third"), "{}", f.log());
        assert_eq!(decided().1, Some(name("third")));
    }
}

#[test]
fn a_reachable_plan_login_beats_the_above_ceiling_fallback_in_the_live_organisation() {
    let f = fleet(
        &["third"],
        &[("work", "org-a"), ("spare", "org-a"), ("third", "org-b")],
    );
    let out = run_with(
        &f,
        fallback("spare"),
        exh(100.0, 99.0),
        &[
            ("spare", rd(1.0, 96.0, None)),
            ("third", rd(20.0, 99.0, None)),
        ],
        Mode::Watch,
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("third"), "{}", f.log());
}

#[test]
fn the_last_plan_room_above_the_ceiling_still_beats_credits() {
    let f = fleet(&["third", "credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        fallback("spare"),
        exh(100.0, 99.0),
        &[
            ("spare", rd(10.0, 99.0, None)),
            ("third", rd(84.0, 96.0, None)),
            ("credits", rd(1.0, 1.0, None)),
        ],
        Mode::Watch,
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("spare"), "{}", f.log());
    assert_eq!(decided().1, Some(name("spare")));
}

#[test]
fn the_live_fallback_leaves_at_the_ceiling_even_before_the_week_threshold() {
    for (week, other, org) in [
        (95.0, 94.0, "org-a"),
        (95.0, 97.0, "org-a"),
        (98.0, 99.0, "org-a"),
        (95.0, 94.0, "org-b"),
        (95.0, 97.0, "org-b"),
    ] {
        let f = fleet(&[], &[("work", "org-a"), ("spare", org)]);
        let s = Settings {
            week_at: 98,
            ..fallback("work")
        };
        let out = run_with(
            &f,
            s,
            rd(10.0, week, None),
            &[("spare", rd(20.0, other, None))],
            Mode::Watch,
        );
        // Below --week-at the move never leaves the organisation.
        let moves = org == "org-a";
        assert_eq!(out == CycleOutcome::Swapped, moves, "{}", f.log());
        assert!(
            f.live_is(if moves { "spare" } else { "work" }),
            "{}",
            f.log()
        );
        if moves {
            assert_eq!(decided().1, (other > 95.0).then(|| name("spare")));
        }
    }
}

/// `aa` is under the ceiling in another organisation, where the move off a
/// live fallback below `--week-at` may not go; `spare`, above the ceiling, is
/// in the live login's own. A login the move may not reach does not keep it
/// from the one above the ceiling.
#[test]
fn a_login_under_the_ceiling_out_of_reach_does_not_keep_the_live_fallback() {
    let orgs = [("work", "org-a"), ("aa", "org-b"), ("spare", "org-a")];
    let f = fleet(&["aa"], &orgs);
    let s = Settings {
        week_at: 98,
        ..fallback("work")
    };
    let out = run_with(
        &f,
        s,
        rd(10.0, 95.0, None),
        &[
            ("aa", rd(10.0, 50.0, None)),
            ("spare", rd(20.0, 97.0, None)),
        ],
        Mode::Watch,
    );
    assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("spare"), "{}", f.log());
}

#[test]
fn a_fallback_at_the_ceiling_is_deferred_only_when_it_could_yield_back() {
    for (org, moves) in [("org-a", false), ("org-b", true)] {
        let f = fleet(&[], &[("work", "org-a"), ("spare", org)]);
        let s = Settings {
            week_at: 98,
            ..fallback("spare")
        };
        let out = run_with(
            &f,
            s,
            rd(20.0, 98.0, None),
            &[("spare", rd(10.0, 95.0, None))],
            Mode::Watch,
        );
        assert_eq!(out == CycleOutcome::Swapped, moves, "{}", f.log());
    }
}

#[test]
fn the_live_fallback_keeps_its_plan_room_when_no_other_plan_can_serve() {
    let f = fleet(&["credits"], &[]);
    f.mark_overflow("credits");
    let out = run_with(
        &f,
        fallback("work"),
        rd(10.0, 98.0, None),
        &[
            ("spare", rd(84.0, 96.0, None)),
            ("credits", rd(1.0, 1.0, None)),
        ],
        Mode::Watch,
    );
    assert_ne!(out, CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("work"), "{}", f.log());
}

#[test]
fn the_fallback_competes_normally_up_to_the_inclusive_target_ceiling() {
    for week in [94.0, 95.0] {
        let f = fleet(&["third"], &[]);
        let out = run_with(
            &f,
            fallback("spare"),
            exh(100.0, 99.0),
            &[
                ("spare", rd(1.0, week, None)),
                ("third", rd(20.0, 95.0, None)),
            ],
            Mode::Watch,
        );
        assert_eq!(out, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("spare"), "{}", f.log());
        assert_eq!(decided().1, None);
    }
}
