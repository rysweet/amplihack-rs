//! Issue #4031: a login whose allowance its owner resets in the middle of a
//! window comes back into use before the window's stated end. Wired from
//! `spent_read.rs`.
//!
//! The tests run the real `run_cycle` of a watch several times on one
//! context with the fixture of `tests_issue_3716_cycle.rs`: a stand-in
//! reader answers from the test's table and counts the reads of each login,
//! so no login is read, no `claude` starts and no request is made. The
//! logins, the readings and the clock are invented.

use super::super::Ctx;
use super::tests::{DAY, STEP, cycle, decided, private_run, reading, reads, set, watch, week_at};
use crate::commands::profile::auto_switch::{self, Observation, Taken};
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, fleet, name, reporter, reporter_deployed,
};
use crate::commands::profile::rotate::spend_blocks::SESSION_LIMIT;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_passive;

const HOUR: i64 = 3600;

/// Dates the reading the watch keeps of `who` `secs` seconds earlier.
fn age(c: &mut Ctx, who: &str, secs: i64) {
    c.stored.probes.get_mut(&name(who)).expect("kept").0 -= secs;
}

/// The highest figure the ledger holds for `who` in `window`.
fn peak(f: &Fleet, who: &str, window: &str) -> Option<f64> {
    let raw = std::fs::read_to_string(&f.e.rs.ledger).expect("a ledger");
    let ledger: serde_json::Value = serde_json::from_str(&raw).unwrap();
    ledger["high_water"][who][window]["used"].as_f64()
}

/// The log lines that say the allowance of `who` was reset.
fn reset_lines(f: &Fleet, who: &str) -> Vec<String> {
    let log = f.log();
    let of = |l: &&str| l.contains(&format!(" reset: {who} "));
    log.lines().filter(of).map(str::to_string).collect()
}

#[test]
fn each_cycle_reads_one_spent_login_the_oldest_reading_first() {
    let five = ["ash", "birch", "cedar", "damson", "elm"];
    let f = fleet(&five, &[]);
    private_run(&f, |t0| {
        for who in five {
            set(who, week_at(100.0, t0 + 3 * DAY));
        }
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        assert_eq!(five.map(reads), [1; 5], "no kept reading: each is read");
        for (who, secs) in [("cedar", 50), ("elm", 40), ("ash", 30), ("damson", 20)] {
            age(&mut c, who, secs);
        }
        let mut want = five.map(reads);
        let order = ["cedar", "elm", "ash", "damson", "birch", "cedar"];
        for (i, who) in order.into_iter().enumerate() {
            cycle(&mut c, t0 + STEP * (i as i64 + 1), i % 2 == 1);
            want[five.iter().position(|n| *n == who).unwrap()] += 1;
            assert_eq!(five.map(reads), want, "cycle {i} reads {who} alone");
        }
    });
}

/// `work` is at its session threshold and `spare` has no room, so the cycle
/// that reads the reset login moves to it.
#[test]
fn a_login_kept_at_100_that_reads_0_is_a_target_in_that_cycle() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let end = t0 + 3 * DAY;
        set("work", reading(Some((90.0, t0 + HOUR)), 20.0, Some(end)));
        set("spare", week_at(100.0, end));
        set("alder", week_at(100.0, end));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        assert!(f.live_is("work"), "no login has room");
        set("alder", week_at(0.0, end));
        cycle(&mut c, t0 + STEP, false);
        assert!(f.live_is("alder"), "{}", f.log());
        let kept = peak(&f, "alder", "aggregate_week");
        assert_eq!(kept, Some(100.0), "one low reading does not end the peak");
        cycle(&mut c, t0 + 2 * STEP, false);
        assert_eq!(peak(&f, "alder", "aggregate_week"), Some(0.0));
        assert!(f.live_is("alder"));
    });
}

#[test]
fn a_failed_read_leaves_the_kept_reading_and_the_next_cycle_reads_the_next_login() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        let spent = week_at(100.0, t0 + 3 * DAY);
        set("alder", spent.clone());
        set("birch", spent.clone());
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        // The stand-in reader labels a failed read HTTP 429.
        set("alder", Probed::failed());
        cycle(&mut c, t0 + STEP, false);
        assert_eq!([reads("alder"), reads("birch")], [2, 1]);
        let p = decided("alder");
        assert!(p.carried, "decided on the kept reading");
        assert_eq!(p.observed_at, Some(t0));
        assert_eq!(p.windows.week, spent.windows.week);
        cycle(&mut c, t0 + 2 * STEP, false);
        assert_eq!([reads("alder"), reads("birch")], [2, 2]);
    });
}

/// Issue #4045: a limit event on the live login makes a swap due, which does
/// not wait for the read of `alder`, whose turn it is and who gives no answer.
/// The next cycle makes that read.
#[test]
fn a_swap_after_a_limit_event_does_not_wait_for_the_additional_read() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        set("alder", week_at(100.0, t0 + 3 * DAY));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        set("alder", Probed::failed());
        f.limit("work", SESSION_LIMIT, t0 + HOUR);
        cycle(&mut c, t0 + STEP, true);
        assert!(f.live_is("spare"), "{}", f.log());
        assert_eq!(reads("alder"), 1, "{}", f.log());
        cycle(&mut c, t0 + 2 * STEP, false);
        assert_eq!(reads("alder"), 2, "{}", f.log());
    });
}

/// `alder` at `session` percent of its session, with its Fable week at 60%
/// when `fable`; `spare` is spent, so the walk reads `alder` in every cycle.
fn alder_at(t0: i64, session: f64, week: f64, fable: bool) {
    let mut p = reading(Some((session, t0 + 4 * HOUR)), week, Some(t0 + 3 * DAY));
    if fable {
        p.set_model_weeks(vec![UsageWindow {
            label: "Fable".into(),
            used_percentage: 60.0,
            resets_text: None,
            resets_at: Some(t0 + 3 * DAY),
            observed_at: None,
        }]);
    }
    set("alder", p);
}

#[test]
fn a_second_low_reading_ends_a_peak_with_the_model_figures_from_before_it() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        set("spare", week_at(100.0, t0 + 3 * DAY));
        alder_at(t0, 87.0, 40.0, true);
        let mut c = watch(&f, reporter_deployed());
        cycle(&mut c, t0, false);
        alder_at(t0, 0.0, 0.0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(
            peak(&f, "alder", "session"),
            Some(87.0),
            "one is not enough"
        );
        assert_eq!(decided("alder").windows.week_models.len(), 1);
        assert_eq!(reset_lines(&f, "alder").len(), 0);
        cycle(&mut c, t0 + 2 * STEP, false);
        assert_eq!(peak(&f, "alder", "session"), Some(0.0));
        assert_eq!(peak(&f, "alder", "aggregate_week"), Some(0.0));
        cycle(&mut c, t0 + 3 * STEP, false);
        assert!(decided("alder").windows.week_models.is_empty());
        assert_eq!(reset_lines(&f, "alder").len(), 1, "{}", f.log());
    });
}

#[test]
fn a_reading_back_at_the_peak_means_the_low_one_was_old() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        set("spare", week_at(100.0, t0 + 3 * DAY));
        let mut c = watch(&f, reporter_deployed());
        for (i, session) in [87.0, 0.0, 87.0, 0.0].into_iter().enumerate() {
            alder_at(t0, session, 40.0, false);
            cycle(&mut c, t0 + STEP * i as i64, false);
            assert_eq!(peak(&f, "alder", "session"), Some(87.0), "cycle {i}");
        }
        cycle(&mut c, t0 + 4 * STEP, false);
        assert_eq!(peak(&f, "alder", "session"), Some(0.0), "two in a row");
    });
}

/// `work` is left at 90% of its session for `spare`. In the next cycle `spare`
/// is at 90% and `work` reads 40% in the same window. That may be an old
/// answer (#3392), so the host stays; the second such reading brings it back.
#[test]
fn a_login_left_while_full_waits_for_the_second_low_reading() {
    let f = fleet(&[], &[]);
    private_run(&f, |t0| {
        let at = |session| reading(Some((session, t0 + 4 * HOUR)), 20.0, Some(t0 + 3 * DAY));
        set("work", at(90.0));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        assert!(f.live_is("spare"), "{}", f.log());
        set("spare", at(90.0));
        set("work", at(40.0));
        cycle(&mut c, t0 + STEP, false);
        assert!(f.live_is("spare"), "{}", f.log());
        cycle(&mut c, t0 + 2 * STEP, false);
        assert!(f.live_is("work"), "{}", f.log());
    });
}

/// With more logins than the ledger keeps peaks for, `alder`, whose week ends
/// last, has none. The watch holds its Fable week when it is reset.
#[test]
fn a_login_without_a_peak_loses_the_model_figures_from_before_a_reset() {
    let others: Vec<String> = (10..28).map(|i| format!("elm-{i}")).collect();
    let mut others: Vec<&str> = others.iter().map(String::as_str).collect();
    let f = fleet(&[&["alder"], &others[..]].concat(), &[]);
    private_run(&f, |t0| {
        others.push("spare");
        for who in &others {
            set(who, week_at(100.0, t0 + 3 * DAY));
        }
        let end = t0 + 4 * DAY;
        let mut spent = week_at(60.0, end);
        spent.set_model_weeks(vec![UsageWindow {
            label: "Fable".into(),
            used_percentage: 100.0,
            resets_text: None,
            resets_at: Some(end),
            observed_at: None,
        }]);
        set("alder", spent);
        let mut c = watch(&f, reporter_deployed());
        cycle(&mut c, t0, false);
        assert_eq!(decided("alder").windows.week_models.len(), 1);
        assert_eq!(peak(&f, "alder", "aggregate_week"), None);
        set("alder", week_at(0.0, end));
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(reads("alder"), 2, "{}", f.log());
        assert_eq!(decided("alder").windows.week_models, []);
        set(
            "work",
            reading(Some((96.0, t0 + HOUR)), 20.0, Some(t0 + 3 * DAY)),
        );
        cycle(&mut c, t0 + 2 * STEP, false);
        assert!(f.live_is("alder"), "{}", f.log());
        assert_eq!(reset_lines(&f, "alder").len(), 1, "{}", f.log());
    });
}

/// Takes the highest readings of `who` out of the ledger, as a ledger with
/// more logins than it keeps does.
fn drop_peaks(f: &Fleet, who: &str) {
    let raw = std::fs::read_to_string(&f.e.rs.ledger).expect("a ledger");
    let mut ledger: serde_json::Value = serde_json::from_str(&raw).unwrap();
    let peaks = ledger["high_water"].as_object_mut().unwrap();
    assert!(peaks.remove(who).is_some());
    std::fs::write(&f.e.rs.ledger, ledger.to_string()).unwrap();
}

/// The live login's session and week, a cycle each half interval, so that only
/// the whole series spans an interval. The rise after a reset is projected
/// from the readings after it. The last reading of each row is the first that
/// has a rate, and with it a figure projected past its threshold.
#[test]
fn the_live_login_is_projected_from_the_readings_after_its_reset() {
    let week = [(10.0, 80.0), (10.0, 5.0), (10.0, 35.0), (10.0, 65.0)];
    let session = [
        (60.0, 40.0),
        (5.0, 1.0),
        (20.0, 1.0),
        (40.0, 1.0),
        (60.0, 1.0),
    ];
    for (shown, peaks) in [(&week[..], true), (&week[..], false), (&session[..], false)] {
        let f = fleet(&[], &[]);
        private_run(&f, |t0| {
            let mut c = watch(&f, reporter());
            c.settings.upgrade_margin = 99;
            for (i, (session, week)) in shown.iter().enumerate() {
                let ends = Some((*session, t0 + 4 * HOUR));
                set("work", reading(ends, *week, Some(t0 + 3 * DAY)));
                assert!(f.live_is("work"), "{shown:?} {peaks} {i}: {}", f.log());
                cycle(&mut c, t0 + STEP / 2 * i as i64, false);
                if i == 0 && !peaks {
                    drop_peaks(&f, "work");
                }
            }
            assert!(f.live_is("spare"), "{shown:?} {peaks}: {}", f.log());
            assert_eq!(reset_lines(&f, "work").len(), 1, "{}", f.log());
        });
    }
}

/// One window of a report, at `used` percent until `end`.
fn shown(label: &str, used: f64, end: Option<i64>) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage: used,
        resets_text: None,
        resets_at: end,
        observed_at: None,
    }
}

/// Issue #4125: another process reads `alder` at `at`, directly or by its
/// `/usage` text: the all-models week and the Fable week, if it shows one.
fn store(f: &Fleet, end: i64, at: i64, direct: bool, (week, fable): (f64, Option<f64>)) {
    let fable = fable.map(|used| shown("Fable", used, Some(end)));
    let report = UsageReport {
        week_all: Some(shown("all models", week, Some(end))),
        week_models: fable.into_iter().collect(),
        session_limit: false,
        ..UsageReport::empty(UsageState::Ok)
    };
    store_report(f, at, direct, report);
}

/// The same for a text with a session, `(used, resets)`, and the window `fable`.
fn store_text(f: &Fleet, end: i64, at: i64, (s, week): ((f64, i64), f64), fable: UsageWindow) {
    let report = UsageReport {
        session: Some(shown("session", s.0, Some(s.1))),
        week_all: Some(shown("all models", week, Some(end))),
        week_models: vec![fable],
        ..UsageReport::empty(UsageState::Ok)
    };
    store_report(f, at, false, report);
}

/// Stores `report` in `usage.json`, which serves the watch's reads from then on.
fn store_report(f: &Fleet, at: i64, direct: bool, report: UsageReport) {
    let root = &f.e.root;
    let view = auto_switch::lease_view(root).unwrap().unwrap_or_default();
    let read = Observation {
        profile: "alder".into(),
        account: view.account_in("alder").to_string(),
        report,
    };
    let taken = Taken {
        direct,
        at: Some(at),
        ..Taken::default()
    };
    auto_switch::record_taken(root, [(&read, taken)], at).unwrap();
    let served = usage_passive::fresh(root, &name("alder"), 300, at).expect("stored");
    assert_eq!(served.observed_at, Some(at));
    set("alder", Probed::from_report(&served));
}

/// The Fable week `alder` was last decided on, if any.
fn fable() -> Option<f64> {
    let weeks = decided("alder").windows.week_models;
    weeks.first().map(|w| w.used_percentage)
}

/// Runs `body` on a watch that holds 77% of the all-models week of `alder` and
/// 86% of its Fable week, with the end of both. `spare` is spent, so that the
/// walk reads `alder` in every cycle.
fn holding_77(body: impl FnOnce(&Fleet, &mut Ctx, i64, i64)) {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let end = t0 + 3 * DAY;
        set("spare", week_at(100.0, end));
        store(&f, end, t0, false, (77.0, Some(86.0)));
        let mut c = watch(&f, reporter_deployed());
        cycle(&mut c, t0, false);
        assert_eq!(fable(), Some(86.0));
        body(&f, &mut c, t0, end);
    });
}

/// The watch that starts after the reading finds the Fable week in
/// `usage.json`: the ledger still held a highest reading when it was stored.
#[test]
fn a_reset_another_process_read_ends_the_model_figures_from_before_it() {
    for restarted in [false, true] {
        holding_77(|f, c, t0, end| {
            if restarted {
                store(f, end, t0 + 30, true, (0.0, None));
                drop_peaks(f, "alder");
                *c = watch(f, reporter_deployed());
            } else {
                drop_peaks(f, "alder");
                store(f, end, t0 + 30, true, (0.0, None));
            }
            cycle(c, t0 + STEP, false);
            assert_eq!(fable(), None, "{restarted}: {}", f.log());
            assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
        });
    }
}

/// The stored reading that is served in two cycles is one reading.
#[test]
fn a_reading_of_another_process_is_one_of_the_two_that_end_a_peak() {
    holding_77(|f, c, t0, end| {
        store(f, end, t0 + 30, true, (0.0, None));
        for i in 1..3 {
            cycle(c, t0 + STEP * i, false);
            assert_eq!(fable(), Some(86.0), "{i}: {}", f.log());
        }
        store(f, end, t0 + 150, true, (0.0, None));
        cycle(c, t0 + 3 * STEP, false);
        assert_eq!(peak(f, "alder", "aggregate_week"), Some(0.0));
        assert_eq!(fable(), None, "{}", f.log());
        assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
    });
}

/// A direct reading from before the watch's own, and a stored one that was not
/// direct.
#[test]
fn an_older_or_a_passive_stored_reading_ends_no_model_figure() {
    for direct in [true, false] {
        holding_77(|f, c, t0, end| {
            alder_at(t0, 0.0, 77.0, true);
            cycle(c, t0 + STEP, false);
            drop_peaks(f, "alder");
            store(f, end, t0 + 30, true, (0.0, None));
            if !direct {
                store(f, end, t0 + 90, false, (0.0, None));
            }
            cycle(c, t0 + 2 * STEP, false);
            assert_eq!(fable(), Some(60.0), "{direct}: {}", f.log());
            assert_eq!(reset_lines(f, "alder").len(), 0, "{}", f.log());
        });
    }
}

/// Its text was read between two direct readings that show the reset.
#[test]
fn a_model_figure_read_after_the_reset_stays() {
    holding_77(|f, c, t0, end| {
        drop_peaks(f, "alder");
        store(f, end, t0 + 10, true, (0.0, None));
        store(f, end, t0 + 20, false, (2.0, Some(5.0)));
        store(f, end, t0 + 30, true, (2.0, None));
        for i in 1..3 {
            cycle(c, t0 + STEP * i, false);
            assert_eq!(fable(), Some(5.0), "{i}: {}", f.log());
            assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
        }
    });
}

/// A text read after the reset does not replace the Fable week of 86%, for the
/// login's highest reading or for want of a reset time, and leaves its own
/// all-models week of 1% beside it (issue #4035). The watch then reads 1%.
#[test]
fn a_model_figure_kept_beside_the_new_week_is_from_before_the_reset() {
    for (peaks, restarted) in [(true, false), (false, false), (false, true)] {
        holding_77(|f, c, t0, end| {
            let text = |at, session, week, fable| {
                store_text(f, end, at, ((session, t0 + 4 * HOUR), week), fable);
            };
            text(t0 + 5, 10.0, 77.0, shown("Fable", 86.0, Some(end)));
            if !peaks {
                drop_peaks(f, "alder");
            }
            text(
                t0 + 20,
                12.0,
                1.0,
                shown("Fable", 0.0, peaks.then_some(end)),
            );
            set(
                "alder",
                reading(Some((12.0, t0 + 4 * HOUR)), 1.0, Some(end)),
            );
            if restarted {
                *c = watch(f, reporter_deployed());
            }
            let ends = if peaks { 2 } else { 1 };
            for i in 1..4 {
                cycle(c, t0 + STEP * i, false);
                let (fable_left, lines) = if i < ends { (Some(86.0), 0) } else { (None, 1) };
                let form = format!("{peaks} {restarted} {i}: {}", f.log());
                assert_eq!(fable(), fable_left, "{form}");
                assert_eq!(reset_lines(f, "alder").len(), lines, "{form}");
            }
            let line = reset_lines(f, "alder").remove(0);
            assert!(line.contains("stored model figures"), "{line}");
            // Read again at 86%, which the reset left as it was, it stays.
            let at = t0 + 3 * STEP + 10;
            text(at, 13.0, 1.0, shown("Fable", 86.0, Some(end)));
            for i in 4..6 {
                let session = Some((13.0, t0 + 4 * HOUR));
                set("alder", reading(session, 1.0, Some(end)));
                cycle(c, t0 + STEP * i, false);
                assert_eq!(fable(), Some(86.0), "{i}: {}", f.log());
                assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
            }
        });
    }
}

/// The first direct reading of a watch that has just started ends nothing: the
/// ledger still holds the highest week, which it then drops for the logins
/// whose windows reset first, or the reading gives no reset time.
#[test]
fn a_first_reading_that_cannot_show_a_reset_leaves_it_to_the_next() {
    for dated in [true, false] {
        holding_77(|f, c, t0, end| {
            store(f, end, t0 + 30, true, (0.0, None));
            *c = watch(f, reporter_deployed());
            if !dated {
                drop_peaks(f, "alder");
                set("alder", reading(None, 0.0, None));
            }
            cycle(c, t0 + STEP, false);
            assert_eq!(fable(), Some(86.0), "{dated}: {}", f.log());
            assert_eq!(reset_lines(f, "alder").len(), 0, "{}", f.log());
            if dated {
                drop_peaks(f, "alder");
            }
            for i in 2..4 {
                set("alder", reading(None, 0.0, Some(end)));
                cycle(c, t0 + STEP * i, false);
                assert_eq!(fable(), None, "{dated} {i}: {}", f.log());
                assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
            }
        });
    }
}

/// A text shows the reset to a watch that has just started. Another one, stored
/// after it, gives the Fable week at 86% again, as the reset left it. The direct
/// reading after them does not end that one.
#[test]
fn a_model_figure_of_the_text_that_shows_a_reset_stays() {
    holding_77(|f, c, t0, end| {
        let [old, new] = [10.0, 12.0].map(|used| (used, t0 + 4 * HOUR));
        let fable_86 = || shown("Fable", 86.0, Some(end));
        store_text(f, end, t0 + 5, (old, 77.0), fable_86());
        set("alder", reading(Some(old), 77.0, Some(end)));
        cycle(c, t0 + STEP, false);
        *c = watch(f, reporter_deployed());
        let mut text = reading(Some(new), 1.0, Some(end));
        text.text = true;
        text.set_model_weeks(vec![fable_86()]);
        set("alder", text);
        cycle(c, t0 + 2 * STEP, false);
        assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
        store_text(f, end, t0 + 2 * STEP + 5, (new, 1.0), fable_86());
        set("alder", reading(Some(new), 1.0, Some(end)));
        for i in 3..5 {
            cycle(c, t0 + STEP * i, false);
            assert_eq!(fable(), Some(86.0), "{i}: {}", f.log());
            assert_eq!(reset_lines(f, "alder").len(), 1, "{i}: {}", f.log());
        }
    });
}

/// The `/usage` text answers for `alder`, with a higher session and a lower week.
#[test]
fn a_text_ends_the_model_figures_of_a_login_without_a_highest_week() {
    holding_77(|f, c, t0, end| {
        drop_peaks(f, "alder");
        for (i, (session, week, text)) in [(30.0, 77.0, false), (31.0, 0.0, true)]
            .into_iter()
            .enumerate()
        {
            let mut p = reading(Some((session, t0 + 4 * HOUR)), week, Some(end));
            p.text = text;
            set("alder", p);
            cycle(c, t0 + STEP * (i as i64 + 1), false);
            drop_peaks(f, "alder");
        }
        assert_eq!(reset_lines(f, "alder").len(), 1, "{}", f.log());
        cycle(c, t0 + 3 * STEP, false);
        assert_eq!(fable(), None, "{}", f.log());
    });
}
