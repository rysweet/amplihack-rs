//! Issue #3716: a watch does not read a login again while its stored reading
//! shows a week spent until a stated reset. Wired from `spent_read.rs`.
//!
//! Each test runs the real `run_cycle` of a watch (`Mode::Watch`) several
//! times on one context, as the watch loop does, so the readings the watch
//! keeps (`Ctx::stored`) carry from cycle to cycle. The profile root, the
//! swap, the ledger and the log are the real ones under a temporary HOME
//! (`tests_issue_2910_fixture::fleet`: `work` live, `spare` stored, and the
//! invented logins a test adds). The measure step is the real
//! `measure_and_decide_by` with a stand-in reader that counts the reads of
//! each login and answers from the test's table, so no login is read, no
//! `claude` starts and no request is made. The decision clock is synthetic.
//! `HOME` and the profile root point at the test's folder, and
//! `CLAUDE_CONFIG_DIR`, `AMPLIHACK_HOME`, `CODEX_HOME` and every credential
//! variable are removed for the run.
//!
//! The tests assert on read counts, the decision's probes (`carried`,
//! `observed_at`), the cycle line's `Shown::cached`, `Stored::kept` and the
//! `wake_msg::stored` line. None compares a sentence. The issue #3717 cycle
//! test (`tests_issue_3717_cycle.rs`) shares this fixture.

use super::super::measure_and_decide_by;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::{Ctx, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter, set_clock,
};
use crate::commands::profile::rotate::decide::{ModelAccount, Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::log::{Shown, cycle_shown, wake_msg};
use crate::commands::profile::rotate::measure::{Gathered, Live, ProbeLabel};
use crate::commands::profile::rotate::observe::{Measurement, Snap};
use crate::commands::profile::rotate::settings::{ModelSet, Settings};
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of};
use crate::commands::profile::rotate::tests_swap::{CREDS, login, private};
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::profile::usage_parse::UsageWindow;
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub(super) const DAY: i64 = 86_400;
pub(super) const STEP: i64 = 60;

thread_local! {
    /// What each login gives when it is read.
    static TABLE: RefCell<BTreeMap<String, Probed>> = const { RefCell::new(BTreeMap::new()) };
    /// How many times each login was read.
    static READS: RefCell<BTreeMap<String, usize>> = const { RefCell::new(BTreeMap::new()) };
    /// The candidates' probes the last decision was made on.
    static DECIDED: RefCell<Vec<(ProfileName, Probed)>> = const { RefCell::new(Vec::new()) };
    /// The candidates' entries of the last cycle line.
    static SHOWN: RefCell<Vec<(ProfileName, Shown)>> = const { RefCell::new(Vec::new()) };
}

/// A reading taken in its cycle: the session at `session` percent of a
/// window resetting at the given time, or no session window (an idle login,
/// whose session the parser drops), and the all-models week at `week`
/// percent resetting at `week_reset`.
pub(super) fn reading(session: Option<(f64, i64)>, week: f64, week_reset: Option<i64>) -> Probed {
    let used = session.map_or(0.0, |(u, _)| u);
    let reading = if used >= 100.0 || week >= 100.0 {
        Reading::Exhausted {
            session: Some(used),
            week: Some(week),
        }
    } else {
        Reading::Measured {
            session: used,
            week,
        }
    };
    Probed {
        reading,
        windows: Windows {
            session: session.map(|(used, r)| Win {
                used,
                resets_at: Some(r),
            }),
            week: Some(Win {
                used: week,
                resets_at: week_reset,
            }),
            week_models: Vec::new(),
            model_account: None,
            no_session_limit: session.is_none(),
        },
        spend_limit: false,
        unknown: false,
        still_running: false,
        observed_at: None,
        carried: false,
        passive: false,
        text: false,
    }
}

/// An idle login with its all-models week at `week` percent until `reset`.
pub(super) fn week_at(week: f64, reset: i64) -> Probed {
    reading(None, week, Some(reset))
}

/// An idle login with room in its all-models week and its `Fable` week at
/// 100% until `reset`.
fn fable_spent(reset: i64) -> Probed {
    let mut p = week_at(40.0, clock() + 7 * DAY);
    p.set_model_weeks(vec![UsageWindow {
        label: "Fable".into(),
        used_percentage: 100.0,
        resets_text: None,
        resets_at: Some(reset),
        observed_at: None,
    }]);
    p
}

pub(super) fn set(who: &str, p: Probed) {
    TABLE.with(|t| t.borrow_mut().insert(who.into(), p));
}

pub(super) fn reads(who: &str) -> usize {
    READS.with(|r| r.borrow().get(who).copied().unwrap_or(0))
}

fn answer(who: &str, snap: &Snap) -> Probed {
    READS.with(|r| *r.borrow_mut().entry(who.into()).or_default() += 1);
    let mut p = TABLE
        .with(|t| t.borrow().get(who).cloned())
        .unwrap_or_else(|| panic!("no reading for {who}"));
    // As the reader does: model weeks belong to the account read.
    if !p.windows.week_models.is_empty() {
        let key = snap.measured_account(&name(who)).map(|a| a.usage_key());
        p.windows.model_account =
            Some(key.map_or(ModelAccount::Unverified, ModelAccount::Verified));
    }
    p
}

/// The stand-in for `measure::measure_ordered`: one read of the live login
/// and of each candidate given, from the table.
fn read(
    _: &Ctx,
    snap: &Snap,
    live: Live<'_>,
    (candidates, _): (&[ProfileName], &[ProfileName]),
    _: i64,
    _: Instant,
) -> Gathered {
    let live = match live {
        Live::Profile(who) => answer(who.as_str(), snap),
        // Issue #3728: a later read of a watch cycle's walk, whose live
        // reading is not used.
        Live::Done => Probed::platform(),
        _ => panic!("the live login is a profile in these tests"),
    };
    let others: Vec<_> = candidates
        .iter()
        .map(|who| (who.clone(), answer(who.as_str(), snap)))
        .collect();
    // Issue #4031: a read that failed answered HTTP 429.
    let labels = others
        .iter()
        .filter(|(_, p)| p.reading == Reading::Failed)
        .map(|(who, _)| (who.clone(), ProbeLabel::Http429))
        .collect();
    (live, None, others, labels)
}

/// The freshness gate's read of a target, counted as a read.
fn reread(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    READS.with(|r| *r.borrow_mut().entry(who.to_string()).or_default() += 1);
    let p = TABLE.with(|t| t.borrow().get(who.as_str()).cloned());
    (p.expect("a reading for the target"), None)
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let m = measure_and_decide_by(ctx, snap, read)?;
    let (_, others) = cycle_shown(ctx, snap, &m, (ctx.now)());
    SHOWN.with(|s| *s.borrow_mut() = others);
    let probes = m
        .probed
        .as_ref()
        .map(|(_, p)| p.clone())
        .unwrap_or_default();
    DECIDED.with(|d| *d.borrow_mut() = probes);
    Ok(m)
}

/// The probe the last decision had for `who`.
pub(super) fn decided(who: &str) -> Probed {
    DECIDED.with(|d| {
        d.borrow()
            .iter()
            .find(|(n, _)| n.as_str() == who)
            .map(|(_, p)| p.clone())
            .unwrap_or_else(|| panic!("{who} was not decided on"))
    })
}

/// The age the last cycle line gave `who`'s figures.
fn cached(who: &str) -> Option<u64> {
    SHOWN.with(|s| {
        s.borrow()
            .iter()
            .find(|(n, _)| n.as_str() == who)
            .map(|(_, shown)| shown.cached)
            .unwrap_or_else(|| panic!("{who} is not on the cycle line"))
    })
}

/// A watch on `f` with the settings `s`: one context for every cycle.
pub(super) fn watch(f: &Fleet, s: Settings) -> Ctx {
    let mut c = ctx_with(&f.e, measure);
    c.settings = s;
    c.now = clock;
    c.reread = Some(reread);
    c
}

/// One cycle of the watch at the clock `t`, woken by an event or not.
pub(super) fn cycle(c: &mut Ctx, t: i64, event: bool) {
    set_clock(t);
    c.event = event;
    run_cycle(c, Mode::Watch).expect("the cycle runs");
}

/// Runs `body` with the test's private environment: `HOME` and the profile
/// root in the test's folder, and no inherited configuration or credential
/// variable. The live login `work` and `spare` have room.
pub(super) fn private_run(f: &Fleet, body: impl FnOnce(i64)) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
    ]);
    for var in ["CLAUDE_CONFIG_DIR", "AMPLIHACK_HOME", "CODEX_HOME"] {
        g.clear(var);
    }
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    TABLE.with(|t| t.borrow_mut().clear());
    READS.with(|r| r.borrow_mut().clear());
    let t0 = clock();
    set(
        "work",
        reading(Some((10.0, t0 + 3600)), 20.0, Some(t0 + 3 * DAY)),
    );
    set(
        "spare",
        reading(Some((10.0, t0 + 3600)), 30.0, Some(t0 + 3 * DAY)),
    );
    body(t0);
}

#[test]
fn a_spent_login_keeps_its_stored_reading_while_no_read_of_it_answers() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let spent = week_at(99.0, t0 + 3 * DAY);
        set("alder", spent.clone());
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        assert_eq!(reads("alder"), 1, "a login with no stored reading is read");
        assert_eq!(cached("alder"), None, "read in its own cycle");
        // Issue #4031: each cycle reads the one kept login. No read answers.
        set("alder", Probed::failed());
        for (i, event) in [false, true, false, true].into_iter().enumerate() {
            let t = t0 + STEP * (i as i64 + 1);
            cycle(&mut c, t, event);
            assert_eq!(reads("alder"), i + 2, "cycle {i}: read once more");
            let p = decided("alder");
            assert!(p.carried, "cycle {i}: the stored reading, marked as stored");
            assert_eq!(p.observed_at, Some(t0), "cycle {i}: dated when it was read");
            assert_eq!(p.windows.week, spent.windows.week, "cycle {i}");
            assert_eq!(cached("alder"), Some((t - t0) as u64), "cycle {i}");
            assert_eq!(c.stored.kept(&name("alder")).map(|k| k.0), Some(t0));
        }
        assert!(reads("work") >= 5, "the live login is read every cycle");
        let log = log_of(&f.e);
        // Interval cycles have figures of the live login and `spare` alone.
        assert!(
            log.lines().any(|l| l.ends_with(&wake_msg::stored(2, 3))),
            "{log}"
        );
    });
}

#[test]
fn the_first_cycle_at_the_reset_reads_the_login_once_and_keeps_the_new_reading() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let reset = t0 + 5 * STEP;
        set("alder", week_at(100.0, reset));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        cycle(&mut c, t0 + 2 * STEP, true);
        assert_eq!(reads("alder"), 3, "the one kept login, once a cycle");
        let fresh = week_at(3.0, reset + 7 * DAY);
        set("alder", fresh.clone());
        cycle(&mut c, reset, false);
        assert_eq!(reads("alder"), 4, "read once at its reset");
        let (at, kept) = c.stored.kept(&name("alder")).expect("a stored reading");
        assert_eq!(at, reset, "the new reading replaces the stored one");
        assert_eq!(kept.windows.week, fresh.windows.week);
        assert!(!decided("alder").carried);
        assert_eq!(cached("alder"), None);
    });
}

#[test]
fn the_live_login_is_read_in_every_cycle_when_its_week_is_spent() {
    let f = fleet(&[], &[]);
    private_run(&f, |t0| {
        set("work", week_at(100.0, t0 + 3 * DAY));
        // Issue #3860: at 100%, not above the ceiling with room, which the
        // last resort would take off the spent live login.
        set("spare", week_at(100.0, t0 + 3 * DAY));
        let mut c = watch(&f, reporter());
        for (i, event) in [false, false, true, false].into_iter().enumerate() {
            cycle(&mut c, t0 + STEP * i as i64, event);
            assert_eq!(reads("work"), i + 1, "cycle {i}: the live login is read");
        }
        // Issue #4031: the one kept login is read once a cycle.
        assert_eq!(reads("spare"), 4);
    });
}

#[test]
fn a_login_with_no_stored_reading_is_read_after_a_restart() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t0| {
        set("alder", week_at(99.0, t0 + 3 * DAY));
        set("birch", week_at(99.0, t0 + 3 * DAY));
        let both = || (reads("alder"), reads("birch"));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(both(), (2, 1), "one kept login a cycle (#4031)");
        // A watch that starts again holds no stored reading.
        let mut restarted = watch(&f, reporter());
        cycle(&mut restarted, t0 + 2 * STEP, false);
        assert_eq!(both(), (3, 2), "both in one cycle");
        cycle(&mut restarted, t0 + 3 * STEP, false);
        assert_eq!(both(), (4, 2));
    });
}

/// Issue #3728: `spare` here is past `--session-at` until its session
/// resets, so after its first read it is read in its turn only (issue
/// #4031), and no candidate stops the walk before the login the test is
/// about.
fn spare_busy(t0: i64) {
    set(
        "spare",
        reading(Some((90.0, t0 + 3600)), 30.0, Some(t0 + 3 * DAY)),
    );
}

#[test]
fn a_spent_week_with_no_stated_reset_is_read_in_every_cycle() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        spare_busy(t0);
        set("alder", reading(None, 99.0, None));
        let mut c = watch(&f, reporter());
        for i in 0..3 {
            cycle(&mut c, t0 + STEP * i as i64, false);
        }
        assert_eq!(reads("alder"), 3);
    });
}

#[test]
fn a_spent_model_week_is_skipped_until_its_reset_unless_the_model_is_named() {
    let f = fleet(&["birch"], &[]);
    private_run(&f, |t0| {
        spare_busy(t0);
        let reset = t0 + 4 * STEP;
        set("birch", fable_spent(reset));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        cycle(&mut c, t0 + 2 * STEP, true);
        // Issue #4031: of the two kept logins the second cycle read `birch`
        // and the third `spare`.
        assert_eq!(reads("birch"), 2, "its Fable week is spent until {reset}");
        assert!(decided("birch").carried);
        cycle(&mut c, reset, false);
        assert_eq!(reads("birch"), 3, "read once its Fable week resets");

        // A model named in --overflow-ignores-model-week does not count.
        let mut s = reporter();
        s.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
        set("birch", fable_spent(reset + 7 * DAY));
        let mut named = watch(&f, s);
        for i in 0..3 {
            cycle(&mut named, reset + STEP * (i + 1), false);
        }
        assert_eq!(reads("birch"), 6);
    });
}

/// A login whose week is exactly at `--target-week-max` can still be chosen,
/// so the spent rule does not skip it: the walk reads it in each cycle.
#[test]
fn a_login_at_the_ceiling_is_read_in_each_cycle() {
    let f = fleet(&["cedar"], &[]);
    private_run(&f, |t0| {
        let s = reporter();
        spare_busy(t0);
        set("cedar", week_at(f64::from(s.target_week_max), t0 + 3 * DAY));
        let mut c = watch(&f, s);
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(reads("cedar"), 2);
    });
}

/// A credit login is never skipped by the spent rule, whatever its plan
/// week shows: each cycle that needs a credit login reads it. `work` is at
/// its session threshold with no plan room, and a plan reset inside
/// `--overflow-wait` keeps the move onto credits from being made, so each
/// cycle ends in the ALERT after reading `damson`.
#[test]
fn a_credit_login_with_a_spent_week_is_read_when_the_cycle_needs_one() {
    let f = fleet(&["damson"], &[]);
    f.mark_overflow("damson");
    private_run(&f, |t0| {
        set(
            "work",
            reading(Some((90.0, t0 + 3600)), 20.0, Some(t0 + 3 * DAY)),
        );
        set(
            "spare",
            reading(Some((100.0, t0 + 600)), 30.0, Some(t0 + 3 * DAY)),
        );
        set("damson", week_at(100.0, t0 + 3 * DAY));
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(reads("damson"), 2);
        assert_eq!(reads("spare"), 2, "the one kept login (#4031)");
        assert!(f.live_is("work"));
    });
}

/// A spent login logged in again under another account is read again, once,
/// and its new reading is kept under the new account.
#[test]
fn a_login_with_a_new_account_is_read_again() {
    let f = fleet(&["elm", "fir"], &[]);
    private_run(&f, |t0| {
        spare_busy(t0);
        // Issue #4031: the cycles after the first read `elm`, `fir` and
        // `spare` in turn as the oldest kept reading.
        for who in ["elm", "fir"] {
            set(who, week_at(99.0, t0 + 3 * DAY));
        }
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(reads("elm"), 2);
        // `elm` is logged in again under another account.
        let slot = f.e.root.join("elm");
        let account = serde_json::json!({"oauthAccount": {
            "accountUuid": "u-elm-replacement",
            "emailAddress": "elm-replacement@example.com",
        }});
        private(&slot.join(".claude.json"), &account.to_string());
        login(&slot.join(CREDS));
        cycle(&mut c, t0 + 2 * STEP, false);
        assert_eq!((reads("elm"), reads("fir")), (3, 2));
        cycle(&mut c, t0 + 3 * STEP, false);
        assert_eq!(reads("elm"), 3, "kept again under the new account");
    });
}

#[test]
fn an_open_session_window_ends_the_skip_at_its_reset_once() {
    let f = fleet(&["alder"], &[]);
    private_run(&f, |t0| {
        let session_reset = t0 + 3 * STEP;
        let week_reset = t0 + 3 * DAY;
        set(
            "alder",
            reading(Some((30.0, session_reset)), 99.0, Some(week_reset)),
        );
        let mut c = watch(&f, reporter());
        cycle(&mut c, t0, false);
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(reads("alder"), 2, "the one kept login (#4031)");
        let next = session_reset + 5 * 3600;
        set("alder", reading(Some((2.0, next)), 99.0, Some(week_reset)));
        cycle(&mut c, session_reset, false);
        assert_eq!(reads("alder"), 3, "read once at its session's reset");
        assert_eq!(
            c.stored.kept(&name("alder")).map(|k| k.0),
            Some(session_reset)
        );
        set("alder", Probed::failed());
        cycle(&mut c, session_reset + STEP, true);
        cycle(&mut c, session_reset + 2 * STEP, false);
        let p = decided("alder");
        assert!(p.carried, "the new reading stands again");
        assert_eq!(p.observed_at, Some(session_reset));
    });
}

#[test]
fn issue_4153_a_watch_keeps_reading_a_login_with_only_an_omitted_week_spent() {
    use crate::commands::profile::auto_switch::kit::State;
    use crate::commands::profile::rotate::observe::snapshot;
    use crate::commands::profile::rotate::settings::HostModels;
    use amplihack_utils::limit_model::LimitModel::Opus;

    let f = fleet(&[], &[]);
    private_run(&f, |t0| {
        set("spare", fable_spent(t0 + DAY));
        let mut s = reporter();
        s.models = HostModels::of(&[Opus]);
        let mut c = watch(&f, s);
        cycle(&mut c, t0, false);

        // Check the ordinary read list before the watch can rescue a login
        // marked spent with its one extra recheck (#4031).
        let snap = snapshot(&c, &State::new(&f.e.root).unwrap()).unwrap();
        let candidates = [name("spare")];
        let (read, spent) = super::split(&c, &snap, &candidates, t0 + STEP);
        assert!(spent.is_empty());
        assert_eq!(read, candidates);
        set("spare", week_at(45.0, t0 + 7 * DAY));
        cycle(&mut c, t0 + STEP, false);
        assert_eq!(decided("spare").windows.week.unwrap().used, 45.0);
    });
}
