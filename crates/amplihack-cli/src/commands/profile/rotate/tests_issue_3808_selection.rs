//! Synthetic credentials, injected usage and fake auth-status processes.
use super::*;
use crate::commands::profile::sign_in_end::utc;
use crate::commands::profile::tests_sign_in_end::StandIn;

fn ends(c: &mut Ctx, t: i64, answers: &[(&str, i64)]) -> StandIn {
    let s = StandIn::new();
    s.answer("live", &utc(Some(t + 30 * DAY)));
    for (name, offset) in answers {
        s.answer(name, &utc(Some(t + offset)));
    }
    c.sign_in_claude = s.claude();
    // Disable the advance margin to exercise lifetime preference separately.
    // An elapsed end still excludes a target, without authorizing recovery.
    c.settings.sign_in_end_margin = 0;
    s
}

#[test]
fn issue_3808_selection_prefers_known_later_over_unknown_past_and_more_room() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for threshold in [false, true] {
            let f = fleet(&["a-unknown", "b-past", "c-earlier", "z-later"], &[]);
            private_run(&f, |t| {
                let mut c = watch(&f);
                c.settings.hold = 0;
                c.settings.upgrade_margin = 0;
                let _s = ends(
                    &mut c,
                    t,
                    &[
                        ("b-past", -DAY),
                        ("c-earlier", 2 * DAY),
                        ("z-later", 10 * DAY),
                    ],
                );
                set("work", rd(t, if threshold { 96.0 } else { 60.0 }, 20.0));
                for who in ["spare", "a-unknown", "b-past", "c-earlier"] {
                    set(who, rd(t, 1.0, 1.0));
                }
                set("z-later", rd(t, 20.0, 20.0));
                assert_eq!(cycle(&mut c, t, mode), CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("z-later"), "{}", f.log());
                assert!(reads("z-later") >= 1);
                if mode == Mode::Watch && !threshold {
                    assert_eq!(reads("a-unknown"), 0, "later known target read first");
                    assert_eq!(reads("c-earlier"), 0);
                }
            });
        }
    }
}

#[test]
fn issue_3808_selection_applies_capacity_session_and_org_before_lifetime() {
    for mode in [Mode::Watch, Mode::OneShot] {
        for rejection in 0..5 {
            let org = if rejection == 4 { "other" } else { "source" };
            let f = fleet(
                &["z-later"],
                &[("work", "source"), ("spare", "source"), ("z-later", org)],
            );
            private_run(&f, |t| {
                let mut c = watch(&f);
                let _s = ends(&mut c, t, &[("spare", 5 * DAY), ("z-later", 10 * DAY)]);
                set("work", rd(t, 90.0, 20.0));
                set("spare", rd(t, 30.0, 30.0));
                let mut later = match rejection {
                    0 => rd(t, 100.0, 100.0),
                    1 => rd(t, 10.0, 99.0),
                    2 => rd(t, 83.0, 10.0), // above session room at 85 minus 3
                    _ => rd(t, 5.0, 5.0),
                };
                if rejection == 3 {
                    later.spend_limit = true;
                }
                set("z-later", later);
                assert_eq!(cycle(&mut c, t, mode), CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("spare"), "rejection {rejection}: {}", f.log());
            });
        }
    }
}

fn reject_later(ctx: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    let p = if who.as_str() == "z-later" {
        rd((ctx.now)(), 100.0, 100.0)
    } else {
        rd((ctx.now)(), 20.0, 20.0)
    };
    (p, None)
}

/// Issue #3848: after the confirming read rejects `z-later`, the decision
/// runs again but its one confirmation is spent, and no other candidate was
/// confirmed by a read for the swap, so the rotator stays. `c-earlier` and
/// `a-unknown` are not read again.
#[test]
fn issue_3808_selection_stays_after_confirmation_rejects_the_preferred_target() {
    let f = fleet(&["a-unknown", "c-earlier", "z-later"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        let _s = ends(&mut c, t, &[("c-earlier", 2 * DAY), ("z-later", 10 * DAY)]);
        c.reread = Some(reject_later);
        set("work", rd(t, 96.0, 20.0));
        for who in ["spare", "a-unknown", "c-earlier", "z-later"] {
            set(who, rd(t, 10.0, 10.0));
        }
        assert_ne!(
            cycle(&mut c, t, Mode::OneShot),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("work"), "{}", f.log());
        assert!(reads("z-later") >= 1, "{}", f.log());
    });
}

thread_local! {
    static TARGET_BUSY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn busy_after_measurement(
    _: &std::path::Path,
) -> crate::commands::profile::auto_switch::kit::Liveness {
    let running = if TARGET_BUSY.with(std::cell::Cell::get) {
        std::collections::BTreeSet::from(["z-later".to_string()])
    } else {
        std::collections::BTreeSet::new()
    };
    crate::commands::profile::auto_switch::kit::Liveness::Known(running)
}

fn target_changes(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let mut m = super::measure(ctx, snap)?;
    // Locked revalidation may reuse a confirmation, but cannot read a
    // replacement target itself. Confirm the alternative outside the lock
    // through the real gate, with the same synthetic direct reader.
    let (live, probes) = m.probed.as_ref().unwrap();
    let alternative = crate::commands::profile::rotate::observe::decide_with(
        ctx,
        snap,
        live.clone(),
        probes
            .iter()
            .filter(|(n, _)| n.as_str() == "c-earlier")
            .cloned()
            .collect(),
        m.measured_at,
        &m.seen.extra,
    )?;
    let alternative = crate::commands::profile::rotate::fresh::gate(
        ctx,
        snap,
        alternative,
        crate::commands::profile::rotate::fresh::Reread::Allowed,
    )?;
    assert!(
        alternative
            .seen
            .extra
            .confirmed
            .contains(&name("c-earlier"))
    );
    m.seen
        .extra
        .confirmed
        .extend(alternative.seen.extra.confirmed);
    TARGET_BUSY.with(|c| c.set(true));
    Ok(m)
}

#[test]
fn issue_3808_selection_a_session_started_on_the_target_keeps_the_target() {
    // Issue #3988: a session that starts on the target after measurement no
    // longer makes it ineligible; the move leaves a link in its folder, so
    // the cycle takes the target it chose and reconsiders nothing.
    let f = fleet(&["a-unknown", "c-earlier", "z-later"], &[]);
    private_run(&f, |t| {
        TARGET_BUSY.with(|c| c.set(false));
        let mut c = watch(&f);
        let _s = ends(&mut c, t, &[("c-earlier", 2 * DAY), ("z-later", 10 * DAY)]);
        c.scan = busy_after_measurement;
        c.measure = Some(target_changes);
        set("work", rd(t, 96.0, 20.0));
        for who in ["spare", "a-unknown", "c-earlier", "z-later"] {
            set(who, rd(t, 10.0, 10.0));
        }
        assert_eq!(
            cycle(&mut c, t, Mode::OneShot),
            CycleOutcome::Swapped,
            "{}",
            f.log()
        );
        assert!(f.live_is("z-later"), "{}", f.log());
        assert!(!f.log().contains("reconsidered"), "{}", f.log());
        assert!(
            crate::commands::profile::rotate::swap_check::credit_linked(
                &f.e.root.join("z-later").join(".credentials.json")
            ),
            "{}",
            f.log()
        );
    });
}

#[test]
fn issue_3808_selection_equal_ends_keep_capacity_rank_and_unknowns_still_work() {
    for known in [false, true] {
        let f = fleet(&["z-room"], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            let answers = if known {
                vec![("spare", 10 * DAY), ("z-room", 10 * DAY)]
            } else {
                vec![]
            };
            let _s = ends(&mut c, t, &answers);
            set("work", rd(t, 96.0, 20.0));
            set("spare", rd(t, 30.0, 30.0));
            set("z-room", rd(t, 10.0, 10.0));
            assert_eq!(
                cycle(&mut c, t, Mode::Watch),
                CycleOutcome::Swapped,
                "{}",
                f.log()
            );
            assert!(f.live_is("z-room"), "{}", f.log());
        });
    }
}
