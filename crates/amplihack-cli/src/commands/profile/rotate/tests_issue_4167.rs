//! An old fallback must not send the watch back to the profile just left.
use super::*;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::reporter_deployed;

fn early(t: i64, session: f64, week: f64) -> Probed {
    let mut p = rd(t, session, week);
    p.windows.week.as_mut().unwrap().resets_at = Some(t + DAY);
    p
}

fn old_text(t: i64) -> Probed {
    let mut p = early(t, 0., 83.);
    p.text = true;
    p
}

// A rising session followed by a refusal moves the watch off its earliest
// renewal. The next event ranks that same profile on the reading it kept.
#[test]
fn old_confirmation_after_departure_takes_the_next_candidate_or_stays() {
    // At 100% the last resort applies, but not on a reading from before the
    // profile was left.
    for (other, used) in [(true, 94.), (false, 94.), (false, 100.)] {
        let f = fleet(if other { &["willow"] } else { &[] }, &[]);
        private_run(&f, |moved| {
            let t = moved - 225;
            let mut c = watch(&f);
            c.settings = reporter_deployed();
            c.settings.upgrade_margin = 100;
            // Leave room for the projected eight-point rise so the first
            // swap still takes spare before the later renewal.
            set("spare", rd(t, 85., 79.));
            let mut later = rd(t, 32., 85.);
            later.windows.week.as_mut().unwrap().resets_at = Some(t + 5 * DAY);
            set("willow", later);
            for (at, session) in [(t - 60, 76.), (t, 80.)] {
                set("work", early(t, session, 92.));
                assert_eq!(cycle(&mut c, at, Mode::Watch), CycleOutcome::Stayed);
            }
            refuse("work");
            cycle(&mut c, moved, Mode::Watch);
            assert!(f.live_is("spare"), "{}", f.log());

            c.event = true;
            set("spare", rd(t, used, 79.));
            let mut cached = early(t, 80., 92.);
            cached.passive = true;
            cached.observed_at = Some(t);
            set("work", cached);
            c.reread = Some(|ctx, who, left| {
                if who.as_str() == "work" {
                    (old_text(clock() - 285), None)
                } else {
                    reread(ctx, who, left)
                }
            });
            let outcome = cycle(&mut c, moved + 60, Mode::Watch);
            let log = f.log();
            assert!(!f.live_is("work"), "returned on stale text: {log}");
            if other {
                assert!(f.live_is("willow"), "{log}");
            } else {
                let stay = if used < 100. {
                    CycleOutcome::Stayed
                } else {
                    CycleOutcome::Alerted
                };
                assert_eq!(outcome, stay, "{log}");
                assert!(f.live_is("spare"), "{log}");
                assert!(
                    log.lines()
                        .any(|l| l.contains("reject: work") && l.contains("older")),
                    "{log}"
                );
            }
        });
    }
}

#[test]
fn old_walk_text_keeps_the_figures_and_their_original_age() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 10., 20.));
        keep(&mut c, "spare", early(t, 80., 92.), t);
        set("spare", old_text(t));
        for age in [60, 120] {
            cycle(&mut c, t + age, Mode::Watch);
            let log = f.log();
            let line = log.lines().rfind(|l| l.contains("cycle live=")).unwrap();
            assert!(
                line.contains(&format!("spare:s=80%,w=92%,cached={age}s")),
                "{log}"
            );
        }
    });
}

#[test]
fn a_direct_reset_or_current_or_first_text_can_confirm_a_move() {
    for event in [false, true] {
        for case in ["direct", "later", "higher", "first"] {
            let f = fleet(&[], &[]);
            private_run(&f, |t| {
                let mut c = watch(&f);
                c.settings = reporter_deployed();
                c.event = event;
                set("work", rd(t, 96., 79.));
                if case != "first" {
                    keep(&mut c, "spare", early(t, 80., 92.), t - 30);
                }
                let mut p = old_text(t);
                match case {
                    "direct" => p.text = false,
                    "later" => p.windows.session.as_mut().unwrap().resets_at = Some(t + 4 * 3600),
                    "higher" => {
                        p = early(t, 82., 83.);
                        p.text = true;
                    }
                    _ => {}
                }
                set("spare", p);
                cycle(&mut c, t, Mode::Watch);
                assert!(f.live_is("spare"), "{case} event={event}: {}", f.log());
            });
        }
    }
}

// Old text says as little as a failed read, so a live profile that cannot run
// still has its last resort, whether the walk or the gate read the text.
#[test]
fn a_spent_live_profile_moves_unconfirmed_when_the_only_candidate_gives_old_text() {
    for event in [false, true] {
        let f = fleet(&[], &[]);
        private_run(&f, |t| {
            let mut c = watch(&f);
            c.settings = reporter_deployed();
            c.event = event;
            set("work", rd(t, 100., 79.));
            keep(&mut c, "spare", early(t, 40., 50.), t - 30);
            set("spare", old_text(t));
            cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert!(f.live_is("spare"), "event={event}: {log}");
            assert!(
                log.lines()
                    .any(|l| l.contains("swap work->spare") && l.contains(" unconfirmed (")),
                "event={event}: {log}"
            );
        });
    }
}

#[test]
fn old_text_cannot_confirm_a_target_whose_read_is_still_running() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 96., 79.));
        keep(&mut c, "spare", early(t, 80., 92.), t - 30);
        f.history("spare", 30, 80, 92);
        let mut running = unread();
        running.still_running = true;
        TABLE.with(|table| {
            table
                .borrow_mut()
                .insert("spare".into(), (running, Some(ProbeLabel::StillRunning)))
        });
        c.reread = Some(|_, _, _| (old_text(clock()), None));

        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert!(!log.contains("ALERT"), "{log}");
        assert!(log.contains("reject: spare text reading older"), "{log}");
    });
}

#[test]
fn old_text_collected_from_an_earlier_cycle_keeps_the_held_age_and_cannot_confirm() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 96., 79.));
        keep(&mut c, "spare", early(t, 80., 92.), t - 30);
        let mut carried = old_text(t);
        carried.carried = true;
        set("spare", carried);
        c.reread = Some(|_, _, _| panic!("the walk already returned older text"));

        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert!(!log.contains("ALERT"), "{log}");
        assert!(log.contains("spare:s=80%,w=92%,cached=30s"), "{log}");
        assert!(log.contains("reject: spare text reading older"), "{log}");
    });
}

// The same profile name may belong to a different account on the next
// cycle. Neither the walk nor the gate may use its previous owner's figures.
#[test]
fn collected_text_can_confirm_after_the_profile_changes_accounts() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        let mut prior = snapshot(&c, &State::new(c.store.root()).unwrap()).unwrap();
        let spare = name("spare");
        let previous = prior
            .candidate_accounts
            .iter_mut()
            .find(|(n, _)| *n == spare)
            .unwrap();
        previous.1 = Some(prior.trusted_live.clone().unwrap());
        let probes = (unread(), vec![(spare, early(t, 80., 92.))]);
        c.stored.keep_cycle(&prior, Some(&probes), t - 30);

        set("work", rd(t, 96., 79.));
        set(
            "spare",
            Probed {
                carried: true,
                ..old_text(t)
            },
        );
        c.reread = Some(|_, _, _| (old_text(clock()), None));
        cycle(&mut c, t, Mode::Watch);
        assert!(f.live_is("spare"), "{}", f.log());
    });
}

// An overflow target remains eligible on its entry call. The log still
// explains why its fallback figures were discarded, in the walk or at entry.
fn check_credit_rejection(event: bool) {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        f.mark_overflow("spare");
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        c.event = event;
        if !event {
            c.reread = Some(|_, _, _| panic!("the walk already read the credit login"));
        }
        set("work", rd(t, 100., 100.));
        keep(&mut c, "spare", early(t, 80., 92.), t - 30);
        set("spare", old_text(t));
        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("spare"), "event={event}: {log}");
        assert!(
            log.contains("reject: spare text reading older"),
            "event={event}: {log}"
        );
    });
}

#[test]
fn older_credit_text_is_logged_when_the_walk_read_it() {
    check_credit_rejection(false);
}

#[test]
fn older_credit_text_is_logged_when_the_gate_read_it() {
    check_credit_rejection(true);
}

#[test]
fn older_walk_text_cannot_restore_a_held_reading_after_its_reset() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 96., 79.));
        let before = t - 3660;
        keep(&mut c, "spare", early(before, 80., 92.), before);
        set("spare", old_text(before));
        cycle(&mut c, t, Mode::Watch);
        assert!(unknown().contains(&name("spare")), "{}", f.log());
        assert!(f.live_is("work"), "{}", f.log());
    });
}

#[test]
fn older_text_from_a_passed_reset_reread_leaves_the_login_unknown() {
    let f = fleet(&[], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        c.settings = reporter_deployed();
        set("work", rd(t, 100., 79.));
        set("spare", early(t - 3660, 100., 92.));
        c.reread = Some(|_, _, _| (old_text(clock() - 3660), None));
        cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert!(f.live_is("work"), "{log}");
        assert!(log.contains("reject: spare text reading older"), "{log}");
    });
}
