//! Issue #4031, point 3: a recorded limit on one model ends when the
//! login's `/usage` text shows the model's week below `--week-at`. Wired from
//! `spent_read.rs`.
//!
//! The fixture is that of `tests_issue_4031_cycle.rs`, with a stand-in for
//! the `/usage` text that counts its runs by login. `work` is at its session
//! threshold and `spare` is spent, so a login with room for Fable is taken as
//! soon as there is one. The logins, the readings and the clock are invented.

use super::super::Ctx;
use super::tests::{DAY, STEP, cycle, private_run, reading, reads, set, watch, week_at};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, fleet, name, reporter_deployed,
};
use crate::commands::profile::rotate::ledger::model_limit::{self, ModelLimit};
use crate::commands::profile::rotate::settings::{HostModels, Settings};
use crate::commands::profile::rotate::spend_blocks::SESSION_LIMIT;
use crate::commands::profile::usage_parse::UsageWindow;
use amplihack_utils::limit_model::LimitModel;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::Duration;

const HOUR: i64 = 3600;

thread_local! {
    /// What the `/usage` text of each login shows.
    static TEXTS: RefCell<BTreeMap<String, Probed>> = const { RefCell::new(BTreeMap::new()) };
    /// How many times each login's text was run.
    static RUNS: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
}

fn text(_: &Ctx, who: &ProfileName, _: Duration) -> Option<Probed> {
    RUNS.with(|r| *r.borrow_mut().entry(who.to_string()).or_default() += 1);
    TEXTS.with(|t| t.borrow().get(who.as_str()).cloned())
}

fn runs(who: &str) -> usize {
    RUNS.with(|r| r.borrow().get(who).copied().unwrap_or(0))
}

/// Sets the text of `who`: its session, its all-models week and its Fable
/// week, if it shows one.
fn shows(who: &str, t0: i64, (session, week): (f64, f64), fable: Option<f64>) {
    let mut p = reading(Some((session, t0 + 4 * HOUR)), week, Some(t0 + 3 * DAY));
    p.text = true;
    let window = |used| UsageWindow {
        label: "Fable".into(),
        used_percentage: used,
        resets_text: None,
        resets_at: Some(t0 + 3 * DAY),
        observed_at: None,
    };
    p.set_model_weeks(fable.map(window).into_iter().collect());
    TEXTS.with(|t| t.borrow_mut().insert(who.into(), p));
}

/// Whether the ledger holds a Fable record of `who`.
fn recorded(f: &Fleet, who: &str) -> bool {
    let l = f.e.rs.load_ledger().unwrap().expect("a ledger");
    l.model_limits.get(who, LimitModel::Fable).is_some()
}

/// Runs `body` on a watch of a host whose sessions use Fable. Each login of
/// `limited` reads 30% of its session and 40% of its week, and has a Fable
/// record to a stated end.
fn with_records(spent: &[&str], limited: &[&str], body: impl FnOnce(&Fleet, &mut Ctx, i64)) {
    let f = fleet(&[spent, limited].concat(), &[]);
    private_run(&f, |t0| {
        TEXTS.with(|t| t.borrow_mut().clear());
        RUNS.with(|r| r.borrow_mut().clear());
        let end = t0 + 3 * DAY;
        set("work", reading(Some((96.0, t0 + HOUR)), 20.0, Some(end)));
        for who in spent.iter().chain(&["spare"]) {
            set(who, week_at(100.0, end));
        }
        let mut l = f.e.rs.load_ledger().unwrap().expect("a ledger");
        for who in limited {
            set(who, reading(Some((30.0, t0 + 4 * HOUR)), 40.0, Some(end)));
            let (at, until) = (t0 - 600, end);
            let rec = ModelLimit {
                at,
                until,
                stated: true,
                credit: false,
            };
            assert_eq!(
                model_limit::insert(&mut l, &name(who), LimitModel::Fable, rec, at),
                Ok(true)
            );
        }
        f.e.rs.save_ledger(&l).unwrap();
        let mut c = watch(
            &f,
            Settings {
                models: HostModels::of(&[LimitModel::Fable]),
                ..reporter_deployed()
            },
        );
        c.model_read = Some(text);
        cycle(&mut c, t0, false);
        body(&f, &mut c, t0);
    });
}

/// `birch` reads 0% directly in every cycle, which says nothing of Fable. Its
/// text is run after that of `alder`, whose Fable week is spent.
#[test]
fn a_record_ends_when_the_text_shows_the_week_of_the_model_reset() {
    with_records(&[], &["alder", "birch"], |f, c, t0| {
        set(
            "birch",
            reading(Some((0.0, t0 + 4 * HOUR)), 0.0, Some(t0 + 3 * DAY)),
        );
        shows("alder", t0, (30.0, 40.0), Some(100.0));
        shows("birch", t0, (30.0, 40.0), Some(0.0));
        cycle(c, t0 + STEP, false);
        assert_eq!([runs("alder"), runs("birch")], [1, 0], "{}", f.log());
        assert!(f.live_is("work") && recorded(f, "birch"), "{}", f.log());
        cycle(c, t0 + 2 * STEP, false);
        assert_eq!([runs("alder"), runs("birch")], [1, 1], "{}", f.log());
        assert!(!recorded(f, "birch") && recorded(f, "alder"), "{}", f.log());
        assert!(f.live_is("birch"), "{}", f.log());
    });
}

/// The text first shows the Fable week spent, which leaves `alder` unread as a
/// spent login. Once a text shows room it is read as any login with room is,
/// beside the one additional read of the cycle.
#[test]
fn a_login_spent_for_the_model_is_read_again_after_its_text_shows_room() {
    with_records(&[], &["alder"], |f, c, t0| {
        shows("alder", t0, (30.0, 40.0), Some(100.0));
        cycle(c, t0 + STEP, false);
        let live = reading(Some((20.0, t0 + 6 * HOUR)), 20.0, Some(t0 + 3 * DAY));
        set("work", live);
        shows("alder", t0, (30.0, 40.0), Some(0.0));
        let read = || [reads("alder"), reads("spare"), runs("alder")];
        let [alder, spare, _] = read();
        // The turn of `spare`, that of `alder` and again that of `spare`.
        cycle(c, t0 + 2 * STEP, false);
        assert_eq!(read(), [alder, spare + 1, 1], "{}", f.log());
        cycle(c, t0 + 3 * STEP, false);
        assert_eq!(read(), [alder, spare + 1, 2], "{}", f.log());
        assert!(!recorded(f, "alder"), "{}", f.log());
        cycle(c, t0 + 4 * STEP, false);
        assert_eq!(read(), [alder + 1, spare + 2, 2], "{}", f.log());
    });
}

/// Issue #4044: `alder` is reset in the middle of its week. The first text
/// after that is an old one, so its Fable week is held at 100% with no record
/// of a limit. A later text that shows room brings `alder` back, and one that
/// shows the week spent leaves it out. Each cycle makes one additional read.
#[test]
fn a_week_of_the_model_taken_from_an_old_text_ends_with_a_later_text() {
    for (fable, back) in [(0.0, true), (100.0, false)] {
        with_records(&["alder"], &[], |f, c, t0| {
            let end = Some(t0 + 3 * DAY);
            set("alder", reading(Some((0.0, t0 + 4 * HOUR)), 0.0, end));
            shows("alder", t0, (30.0, 40.0), Some(100.0));
            cycle(c, t0 + STEP, false);
            assert_eq!(runs("alder"), 1, "{}", f.log());
            assert!(!f.live_is("alder"), "{}", f.log());
            shows("alder", t0, (0.0, 0.0), Some(fable));
            for i in 2..8 {
                if f.live_is("alder") {
                    break;
                }
                let made = || reads("alder") + reads("spare") + runs("alder");
                let before = made();
                cycle(c, t0 + STEP * i, false);
                let more = made() - before;
                assert!(more == 1 || f.live_is("alder"), "{i} {more}: {}", f.log());
            }
            assert_eq!(f.live_is("alder"), back, "{fable}: {}", f.log());
        });
    }
}

/// 99% with `--week-at 98`, a text from before the last direct reading, and a
/// text with no week for the model.
#[test]
fn a_record_stands_when_the_text_does_not_show_room_for_the_model() {
    let texts = [
        ((30.0, 40.0), Some(99.0)),
        ((20.0, 40.0), Some(0.0)),
        ((30.0, 40.0), None),
    ];
    for (figures, fable) in texts {
        with_records(&[], &["alder"], |f, c, t0| {
            shows("alder", t0, figures, fable);
            cycle(c, t0 + STEP, false);
            assert_eq!(runs("alder"), 1, "{figures:?}: {}", f.log());
            assert!(recorded(f, "alder"), "{figures:?}: {}", f.log());
            assert!(f.live_is("work"), "{figures:?}: {}", f.log());
        });
    }
}

#[test]
fn spent_and_limited_logins_share_the_one_additional_read_of_a_cycle() {
    let (spent, limited) = (["ash", "birch", "spare"], ["cedar", "damson"]);
    with_records(&spent[..2], &limited, |f, c, t0| {
        for who in limited {
            shows(who, t0, (30.0, 40.0), None);
        }
        // The direct reads of the spent logins, then the texts of the others.
        let read = || [spent.map(reads).to_vec(), limited.map(runs).to_vec()].concat();
        let mut want = vec![1, 1, 1, 0, 0];
        assert_eq!(read(), want, "{}", f.log());
        // A login whose text was never run comes first.
        for (i, who) in [3, 4, 0, 1, 2, 3].into_iter().enumerate() {
            cycle(c, t0 + STEP * (i as i64 + 1), i % 2 == 1);
            want[who] += 1;
            assert_eq!(read(), want, "cycle {i}: {}", f.log());
        }
    });
}

/// Such an event makes a swap due, which does not wait for the text of
/// another login. That login's turn comes in the next cycle.
#[test]
fn no_text_is_run_in_the_cycle_of_a_limit_event_on_the_live_login() {
    with_records(&[], &["alder"], |f, c, t0| {
        shows("alder", t0, (30.0, 40.0), None);
        f.limit("work", SESSION_LIMIT, t0 + HOUR);
        cycle(c, t0 + STEP, true);
        assert_eq!(runs("alder"), 0, "{}", f.log());
        cycle(c, t0 + 2 * STEP, false);
        assert_eq!(runs("alder"), 1, "{}", f.log());
    });
}

/// The turns of `alder`, of `spare` and again of `alder`, whose second low
/// reading then comes in the cycle of the text that ends its record.
#[test]
fn the_reset_line_names_a_recorded_limit_that_ended_in_the_same_cycle() {
    with_records(&[], &["alder"], |f, c, t0| {
        shows("alder", t0, (30.0, 40.0), None);
        cycle(c, t0 + STEP, false);
        let (ends, end) = (Some((0.0, t0 + 4 * HOUR)), Some(t0 + 3 * DAY));
        set("alder", reading(ends, 0.0, end));
        shows("alder", t0, (0.0, 0.0), Some(0.0));
        cycle(c, t0 + 2 * STEP, false);
        assert!(recorded(f, "alder"), "{}", f.log());
        cycle(c, t0 + 3 * STEP, false);
        assert!(!recorded(f, "alder"), "{}", f.log());
        let log = f.log();
        let line = log.lines().find(|l| l.contains(" reset: alder "));
        assert!(line.is_some_and(|l| l.contains("Fable")), "{log}");
    });
}
