//! Issue #4026: every cycle reads the live login's week for the models
//! `--models` names, the next login is ranked on its room for them, and a
//! candidate whose read fails is passed over in the same cycle.
//!
//! The logins are invented. The live reading of the first test goes through
//! the production row reader, with a loopback stand-in for the usage
//! endpoint, whose body has no model's week, and a stand-in for the `/usage`
//! text. The other tests run the real cycle on the #2910 fixture.

use super::super::control::status_fields::model_room_line;
use super::super::cycle::event_read::measure_and_decide_by;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target::ranked;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter_deployed, run_tuned, set_clock, unread,
};
use super::super::decide::{Measured, Probed};
use super::super::measure::{self, Gathered, Live, ProbeLabel};
use super::super::observe::{Measurement, Snap, snapshot};
use super::super::settings::{HostModels, ModelSet, Settings};
use super::super::tests_issue_1870::rd;
use super::super::tests_issue_1886::{creds_doc, endpoints, fake_token, usage_body};
use super::super::tests_revalidate_cause::ctx_with;
use super::super::tests_swap::{CREDS, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::fresh_reading;
use crate::commands::profile::auto_switch::kit::{
    ModelWeek, Reading, ReadingSource, State, Window,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_cmd::{CallReply, ENV_CREDENTIAL_VARS, ErrorReason, Probe};
use crate::commands::profile::usage_direct::USAGE_PATH;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_source::{Source, SourceEnv};
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::limit_model::LimitModel;
use std::cell::{Cell, RefCell};
use std::os::unix::fs::PermissionsExt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Issue #4103: the login that the cycle's one confirming read answered for,
/// when that read puts another one first.
#[path = "tests_issue_4103.rs"]
mod issue_4103;

#[path = "tests_issue_4155.rs"]
mod issue_4155;

const DAY: i64 = 86_400;

/// A Fable week at `used` per cent.
fn fable(used: f64) -> UsageWindow {
    UsageWindow {
        label: "Fable".into(),
        used_percentage: used,
        resets_at: Some(clock() + 3 * DAY),
        resets_text: None,
        observed_at: None,
    }
}

/// A login at `session` and `week`, with its Fable week at `model`.
fn with_model(session: f64, week: f64, model: f64) -> Probed {
    let mut p = rd(session, week, None);
    p.set_model_weeks(vec![fable(model)]);
    p
}

/// The deployed thresholds of a host whose sessions use Fable.
fn settings() -> Settings {
    Settings {
        models: HostModels::of(&[LimitModel::Fable]),
        ..reporter_deployed()
    }
}

// --- The live login's figure, each cycle -----------------------------------------

thread_local! {
    static SOURCE: RefCell<Option<SourceEnv>> = const { RefCell::new(None) };
    /// What the `/usage` text shows for the session and for Fable. With
    /// `None` the text run fails.
    pub(super) static TEXT: Cell<Option<(f64, f64)>> = const { Cell::new(None) };
    static REFUSE_LIVE: Arc<AtomicBool> = Arc::default();
    static LIVE_SESSION: Arc<Mutex<f64>> = Arc::default();
    static SESSION_ENDS: Cell<i64> = const { Cell::new(0) };
    /// The all-models week and its reset, in the endpoint's answer and in
    /// the text.
    static WEEK: RefCell<Arc<Mutex<(f64, i64)>>> = RefCell::default();
    /// Issue #4045: with a count, the endpoint answers HTTP 503 for `spare`
    /// and adds one to it.
    static DOWN: RefCell<Arc<Mutex<Option<usize>>>> = RefCell::default();
    /// The `/usage` text runs, by login.
    pub(super) static TEXTS: RefCell<Vec<(String, ProbeMode)>> = const { RefCell::new(Vec::new()) };
}

/// Both answers show the all-models week at `used` per cent until `ends`.
pub(super) fn set_week(used: f64, ends: i64) {
    WEEK.with(|w| *w.borrow().lock().unwrap() = (used, ends));
}

/// The cycle's reads, by the production reader.
fn read(
    ctx: &Ctx,
    _: &Snap,
    _: Live<'_>,
    (candidates, _): (&[ProfileName], &[ProfileName]),
    now: i64,
    _: Instant,
) -> Gathered {
    let env = SOURCE.with(|s| s.borrow().clone().expect("a usage endpoint"));
    let reader = measure::reader(ctx, env, 1, now);
    let one = |who: &ProfileName, live: bool| {
        let mut p = reader.profile_with(who, live, |mode| {
            TEXTS.with(|t| t.borrow_mut().push((who.to_string(), mode)));
            let Some((session, model)) = TEXT.with(Cell::get) else {
                return Probe::failed(ErrorReason::ReadFailed, None);
            };
            let (week, ends) = WEEK.with(|w| *w.borrow().lock().unwrap());
            let report = UsageReport {
                // The text's own session figure is not taken.
                session: Some(UsageWindow {
                    label: "session".into(),
                    resets_at: Some(SESSION_ENDS.with(Cell::get)),
                    ..fable(session)
                }),
                week_all: Some(UsageWindow {
                    label: "all models".into(),
                    resets_at: Some(ends),
                    ..fable(week)
                }),
                week_models: vec![UsageWindow {
                    resets_at: Some(ends),
                    ..fable(model)
                }],
                ..UsageReport::empty(UsageState::Ok)
            };
            Probe::read(report, Source::Fallback)
        });
        let down = DOWN.with(|d| d.borrow().lock().unwrap().is_some());
        assert!(down || p.error.is_none(), "{who}: {:?}", p.error);
        for w in &mut p.report.week_models {
            w.observed_at.get_or_insert(now);
        }
        let read = measure::reading(who.as_str(), &p);
        let label = measure::probe_reading::gathered_label(&p, &read);
        (read, label)
    };
    let (live, label) = one(&name("work"), true);
    let others = candidates.iter().map(|c| (c.clone(), one(c, false).0));
    (live, label, others.collect(), Vec::new())
}

pub(super) fn measured(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, read)
}

/// Calls `run` with the production reader on a usage endpoint that gives a
/// session at `session`, an all-models week at `week` and no model's week.
/// `run` gets the time the fixture's clock starts at. Readings are recorded.
pub(super) fn on_the_reader(
    session: f64,
    week: f64,
    run: impl FnOnce(&Fleet, &mut Ctx, i64),
) -> Fleet {
    on_two_readers((session, week), None, run)
}

/// [`on_the_reader`], with a session and an all-models week of its own for
/// the other login, `spare`.
fn on_two_readers(
    (session, week): (f64, f64),
    spare: Option<(f64, f64)>,
    run: impl FnOnce(&Fleet, &mut Ctx, i64),
) -> Fleet {
    on_readers_in(&[], (session, week), spare, run)
}

fn on_readers_in(
    orgs: &[(&str, &str)],
    (session, week): (f64, f64),
    spare: Option<(f64, f64)>,
    run: impl FnOnce(&Fleet, &mut Ctx, i64),
) -> Fleet {
    let f = fleet(&[], orgs);
    std::fs::set_permissions(&f.e.root, std::fs::Permissions::from_mode(0o700)).unwrap();
    State::new(&f.e.root).unwrap().ensure().unwrap();
    let t0 = clock();
    set_week(week, t0 + 3 * DAY);
    let live_session = LIVE_SESSION.with(Arc::clone);
    *live_session.lock().unwrap() = session;
    let shown = WEEK.with(|w| w.borrow().clone());
    let down = DOWN.with(|d| d.borrow().clone());
    *down.lock().unwrap() = None;
    let tokens = sign_in(&f);
    let refuse = REFUSE_LIVE.with(Arc::clone);
    refuse.store(false, Ordering::Relaxed);
    let fake = FakeHttp::start(move |seen, _| {
        let (week, ends) = *shown.lock().unwrap();
        let sent = seen.header("authorization").unwrap_or_default();
        if refuse.load(Ordering::Relaxed) && sent.contains(&tokens[0]) {
            return Reply::json(429, &serde_json::json!({}));
        }
        let other = spare.filter(|_| sent.contains(&tokens[1]));
        if let Some(n) = down.lock().unwrap().as_mut().filter(|_| other.is_some()) {
            *n += 1;
            return Reply::json(503, &serde_json::json!({}));
        }
        let (session, week) = other.unwrap_or_else(|| (*live_session.lock().unwrap(), week));
        let mut body = usage_body(t0 + 3 * 3600, ends);
        body["five_hour"]["utilization"] = session.into();
        body["seven_day"]["utilization"] = week.into();
        match seen.path.as_str() {
            USAGE_PATH => Reply::json(200, &body),
            _ => Reply::json(404, &serde_json::json!({})),
        }
    });
    SESSION_ENDS.with(|e| e.set(t0 + 3 * 3600));
    SOURCE.with(|s| {
        *s.borrow_mut() = Some(SourceEnv {
            mode: ProbeMode::Ordered,
            passive_max_age: 0,
            spend_probe: false,
            kept: false,
            endpoints: endpoints(&fake),
            timeout: Duration::from_secs(5),
        });
    });
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let mut ctx = ctx_with(&f.e, measured);
    // No upgrade move: only the model's week can make this login leave.
    ctx.settings = Settings {
        upgrade_margin: 99,
        ..settings()
    };
    ctx.now = clock;
    TEXTS.with(|t| t.borrow_mut().clear());
    run(&f, &mut ctx, t0);
    f
}

/// Runs one watch cycle a minute for a login with a session at `session`.
/// The all-models week rises 5 points a cycle, so each cycle reads the week
/// of the model (issue #4035). `texts` is what the `/usage` text shows in
/// each cycle: the session and Fable's week. `check` gets each cycle's
/// outcome and the log.
fn cycles(session: f64, texts: &[(f64, f64)], check: impl Fn(usize, &CycleOutcome, &str)) -> Fleet {
    on_the_reader(session, 20.0, |f, ctx, t0| {
        for (i, text) in texts.iter().enumerate() {
            set_clock(t0 + 60 * i as i64);
            TEXT.with(|t| t.set(Some(*text)));
            set_week(20.0 + 5.0 * i as f64, t0 + 3 * DAY);
            TEXTS.with(|t| t.borrow_mut().clear());
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            let texts = TEXTS.with(|t| t.borrow().clone());
            assert_eq!(texts, [("work".to_string(), ProbeMode::Text)], "{text:?}");
            check(i, &out, &f.log());
        }
    })
}

/// The endpoint gives the live login's session and all-models week and no
/// model's week. The text form gives Fable's, 56% and a cycle later 97%, so
/// the second cycle moves before the week is spent. The text form is run
/// once a cycle, for the live login alone.
#[test]
fn a_live_login_at_56_then_97_for_the_model_moves_before_100() {
    let texts = [(77.0, 56.0), (77.0, 97.0)];
    let f = cycles(10.0, &texts, |i, out, log| {
        assert_eq!(*out == CycleOutcome::Swapped, i == 1, "{log}");
        let used = texts[i].1;
        assert!(log.contains(&format!("w={used}%(Fable)")), "{log}");
    });
    assert!(f.live_is("spare"), "{}", f.log());
}

/// Issue #3431: a text run with a lower session than the direct reading is
/// old, so its 36% for the model is not read now and the earlier 60% stands
/// with its age. A text run as new as the direct reading is taken.
#[test]
fn an_old_text_run_does_not_lower_the_week_of_the_model() {
    for (second, shows) in [
        ((40.0, 36.0), "w=60%(Fable),model-cached="),
        ((60.0, 62.0), "w=62%(Fable)"),
    ] {
        cycles(60.0, &[(60.0, 60.0), second], |i, out, log| {
            assert_ne!(*out, CycleOutcome::Swapped, "{log}");
            if i == 1 {
                assert!(log.contains(shows), "{second:?}: {log}");
                let aged = log.contains("model-cached");
                assert_eq!(aged, shows.contains("model-cached"), "{log}");
            }
        });
    }
}

/// The owner resets a login's allowance in mid-week: the figures go to 0 and
/// the week keeps its end. The login holds 80% for all models and 97% for
/// Fable from a stored reading. The direct reading and the text that
/// completes it then show 0%, so Fable's 0% is taken in that cycle and the
/// login ranks with its full room. The rotate ledger holds no peak of the
/// login: one above the new figures still keeps the 97% (issue #4031).
#[test]
fn an_allowance_reset_in_mid_week_lowers_the_week_of_the_model_at_once() {
    on_the_reader(0.0, 0.0, |f, ctx, t0| {
        let state = hold(f, "work", t0);
        let shown = fresh_reading(&f.e.root, "work", DAY, t0).expect("the held reading");
        assert_eq!(shown.week_models[0].used_percentage, 97.0);
        TEXT.with(|t| t.set(Some((0.0, 0.0))));

        assert!(
            f.e.rs
                .load_ledger()
                .unwrap()
                .is_none_or(|l| l.high_water.is_empty())
        );
        let snap = snapshot(ctx, &state).unwrap();
        let (work, _) = measured(ctx, &snap).unwrap().probed.expect("a reading");
        let weeks = &work.windows.week_models;
        let used: Vec<f64> = weeks.iter().map(|w| w.used_percentage).collect();
        assert_eq!(used, [0.0], "{weeks:?}");
        let logins = [
            Measured::new(name("other"), &with_model(0.0, 0.0, 40.0)),
            Measured::new(name("work"), &work),
        ];
        let order = ranked(&ctx.settings, &logins, 0, t0);
        assert_eq!(order[0], (&name("work"), 100), "{order:?}");
    });
}

/// Stores a reading of `who` from a minute before `t0`: 80% for all models
/// and 97% for Fable.
fn hold(f: &Fleet, who: &str, t0: i64) -> State {
    let ends = t0 + 3 * DAY;
    let held = Reading {
        five_hour: None,
        seven_day: Some(Window {
            used_percentage: 80.0,
            resets_at: ends,
        }),
        week_models: vec![ModelWeek {
            label: "Fable".into(),
            used_percentage: 97.0,
            resets_at: Some(ends),
            observed_at: t0 - 60,
            login: None,
            all_models: None,
        }],
        observed_at: t0 - 60,
        source: ReadingSource::Direct,
    };
    let state = State::new(&f.e.root).unwrap();
    let mut file = state.try_load_usage().unwrap();
    file.accounts.insert(who.into(), held);
    state.save_usage(&file).unwrap();
    state
}

/// Issue #4031, point 7: a direct reading with the all-models week below the
/// stored one drops the stored figure of the model, so the candidate has no
/// figure and its text is read before it is taken. A reading that is not
/// lower leaves the 97%, which keeps the candidate out.
#[test]
fn a_direct_reading_after_a_reset_drops_the_stored_week_of_the_model() {
    for (week, asked) in [(80.0, &[][..]), (0.0, &["spare"])] {
        ASKED.with(|a| a.borrow_mut().clear());
        let f = on_two_readers((96.0, 20.0), Some((0.0, week)), |f, ctx, t0| {
            hold(f, "spare", t0);
            TEXT.with(|t| t.set(Some((96.0, 20.0))));
            ctx.reread = Some(|_, _, _| (rd(0.0, 0.0, None), None));
            ctx.model_read = Some(|_, who, _| {
                ASKED.with(|a| a.borrow_mut().push(who.to_string()));
                Some(with_model(0.0, 0.0, 0.0))
            });
            run_cycle(ctx, Mode::Watch).unwrap();
        });
        assert_eq!(ASKED.with(|a| a.borrow().clone()), asked, "{}", f.log());
        assert_eq!(f.live_is("spare"), !asked.is_empty(), "{}", f.log());
    }
}

/// Issue #4045: the additional read of a cycle is one request in all. `spare`,
/// spent and left unread for it, answers HTTP 503 in its turn, and no text is
/// run after that.
#[test]
fn the_additional_read_of_a_cycle_is_one_request() {
    on_two_readers((10.0, 20.0), Some((0.0, 100.0)), |f, ctx, t0| {
        TEXT.with(|t| t.set(Some((10.0, 20.0))));
        run_cycle(ctx, Mode::Watch).unwrap();
        DOWN.with(|d| *d.borrow().lock().unwrap() = Some(0));
        TEXTS.with(|t| t.borrow_mut().clear());
        set_clock(t0 + 60);
        run_cycle(ctx, Mode::Watch).unwrap();
        let requests = DOWN.with(|d| *d.borrow().lock().unwrap());
        let texts = TEXTS.with(|t| t.borrow().clone());
        let texts: Vec<_> = texts.iter().filter(|(who, _)| who == "spare").collect();
        assert_eq!((requests, texts), (Some(1), vec![]), "{}", f.log());
    });
}

/// Gives each fixture login a token the direct read can send, and returns
/// them: `work`'s and `spare`'s.
fn sign_in(f: &Fleet) -> [String; 2] {
    [f.e.live(), f.e.root.join("spare").join(CREDS)].map(|path| {
        let token = fake_token();
        let old: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut new: serde_json::Value =
            serde_json::from_str(&creds_doc(&token, 8 * 3_600_000)).unwrap();
        new["task1753FakeIdentity"] = old["task1753FakeIdentity"].clone();
        private(&path, &new.to_string());
        token
    })
}

// --- The next login, ranked on the model -----------------------------------------

/// One figure ranks the logins (issue #4046): the room left by the session,
/// the all-models week or the model's week, whichever is fullest. A login
/// with no figure for the model ranks beside those with one, on the other
/// two. One whose week for the model is spent ranks last. With no model
/// named, the week of every model counts, so `cc-other` ranks after `dd-less`
/// on its week for a model the host does not use.
#[test]
fn a_target_is_ranked_on_its_room_for_the_model() {
    set_clock(crate::commands::profile::auto_switch::kit::now());
    let mut other = rd(10.0, 20.0, None);
    let opus = UsageWindow {
        label: "Opus".into(),
        ..fable(80.0)
    };
    other.set_model_weeks(vec![fable(60.0), opus]);
    let logins: Vec<Measured> = [
        ("aa-spent", with_model(0.0, 20.0, 98.0)),
        ("bb-unknown", rd(0.0, 5.0, None)),
        ("cc-other", other),
        ("dd-less", with_model(70.0, 20.0, 20.0)),
    ]
    .iter()
    .map(|(n, p)| Measured::new(name(n), p))
    .collect();
    let order = |s: Settings| -> Vec<String> {
        let s = Settings {
            target_week_max: 99,
            ..s
        };
        let found = ranked(&s, &logins, 0, clock());
        found.iter().map(|(n, _)| n.to_string()).collect()
    };
    let named = ["bb-unknown", "cc-other", "dd-less", "aa-spent"];
    assert_eq!(order(settings()), named);
    let unnamed = ["bb-unknown", "dd-less", "cc-other", "aa-spent"];
    assert_eq!(order(reporter_deployed()), unnamed);
}

// --- A candidate whose read fails -------------------------------------------------

/// The confirming read: `rr` answers HTTP 429 and `bb` has room.
fn refused_then_room(_: &Ctx, who: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    match who.as_str() {
        "rr" => (unread(), Some(ProbeLabel::Http429)),
        _ => (rd(30.0, 30.0, None), None),
    }
}

/// The two cycles of the issue: the first candidate's read answers 429, and
/// the same cycle takes the second, at a live session of 98% as at 100%.
#[test]
fn a_429_on_the_first_candidate_takes_the_second_at_98_as_at_100() {
    for session in [98.0, 100.0] {
        let f = fleet(&["rr", "bb"], &[]);
        let table = [("rr", rd(10.0, 10.0, None)), ("bb", rd(30.0, 30.0, None))];
        let live = rd(session, 50.0, None);
        let out = run_tuned(
            &f,
            reporter_deployed(),
            live,
            &table,
            &[],
            Mode::Watch,
            &|ctx| ctx.reread = Some(refused_then_room),
        );
        assert_eq!(out, CycleOutcome::Swapped, "{session}: {}", f.log());
        assert!(f.live_is("bb"), "{session}: {}", f.log());
    }
}

/// The `/usage` text of a target: `rr`'s Fable week is spent, `bb`'s text
/// shows no named model.
fn text_of(_: &Ctx, who: &ProfileName, _: Duration) -> Option<Probed> {
    Some(match who.as_str() {
        "rr" => with_model(10.0, 10.0, 99.0),
        _ => rd(30.0, 30.0, None),
    })
}

/// A target is read for the model before it is taken. A spent week passes it
/// over in the same cycle; a text with no figure does not, and has a line.
#[test]
fn a_target_is_read_for_the_model_before_it_is_taken() {
    let f = fleet(&["rr", "bb"], &[]);
    let table = [("rr", rd(10.0, 10.0, None)), ("bb", rd(30.0, 30.0, None))];
    let live = with_model(98.0, 50.0, 50.0);
    let out = run_tuned(&f, settings(), live, &table, &[], Mode::Watch, &|ctx| {
        ctx.reread = Some(|_, who, _| match who.as_str() {
            "rr" => (rd(10.0, 10.0, None), None),
            _ => (rd(30.0, 30.0, None), None),
        });
        ctx.model_read = Some(text_of);
    });
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("bb"), "{log}");
    assert!(log.contains("reread: rr model week read; w=99%(Fable)"));
    assert!(log.contains("reread: bb gave no week for Fable in this cycle"));
}

thread_local! {
    /// The Fable week the known login shows, and the text of the unknown one.
    static KNOWN: Cell<f64> = const { Cell::new(0.0) };
    static UNKNOWN: RefCell<Option<Probed>> = const { RefCell::new(None) };
    static READS: Cell<usize> = const { Cell::new(0) };
}

/// The login taken when `known` has Fable at that figure and `unknown`, at 5%
/// of its all-models week and with no figure, gives `text` when it is read.
/// It is read once for the model, whatever the read gives. `text` is built on
/// the fixture's clock, which `fleet` starts.
fn taken(known: f64, text: impl Fn() -> Probed) -> (String, String) {
    let f = fleet(&["known", "unknown"], &[]);
    KNOWN.with(|k| k.set(known));
    UNKNOWN.with(|u| *u.borrow_mut() = Some(text()));
    READS.with(|r| r.set(0));
    let table = [
        ("known", with_model(10.0, 40.0, known)),
        ("unknown", rd(10.0, 5.0, None)),
    ];
    let live = with_model(98.0, 50.0, 50.0);
    let out = run_tuned(&f, settings(), live, &table, &[], Mode::Watch, &|ctx| {
        ctx.reread = Some(|_, who, _| match who.as_str() {
            "known" => (with_model(10.0, 40.0, KNOWN.with(Cell::get)), None),
            _ => (rd(10.0, 5.0, None), None),
        });
        ctx.model_read = Some(|_, who, _| {
            assert_eq!(who.as_str(), "unknown", "the other has its figure");
            READS.with(|r| r.set(r.get() + 1));
            UNKNOWN.with(|u| u.borrow().clone())
        });
    });
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert_eq!(READS.with(Cell::get), 1, "{log}");
    let live = ["known", "unknown"].into_iter().find(|n| f.live_is(n));
    (live.expect("one of the two").to_string(), log)
}

/// A login with no figure for the model comes first on its all-models room
/// and is read before it is taken; the decision is made again on what the
/// read gives.
#[test]
fn a_target_with_no_figure_for_the_model_is_read_and_ranked_again() {
    type Text = fn() -> Probed;
    let rows: [(f64, Text, &str); 6] = [
        (94.0, || with_model(10.0, 5.0, 20.0), "unknown"),
        (94.0, || with_model(10.0, 5.0, 97.0), "known"),
        (94.0, || rd(10.0, 5.0, None), "known"),
        (94.0, Probed::failed, "known"),
        // No login with a figure has room.
        (99.0, || rd(10.0, 5.0, None), "unknown"),
        (99.0, Probed::failed, "unknown"),
    ];
    for (row, (known, text, wanted)) in rows.into_iter().enumerate() {
        let (live, log) = taken(known, text);
        assert_eq!(live, wanted, "row {row}: {log}");
    }
}

/// Issue #3431: a text run with a lower session than the target's direct
/// reading is old: its 20% for the model is not taken as read now.
#[test]
fn an_old_text_run_of_a_target_shows_no_named_model() {
    let (live, log) = taken(94.0, || with_model(4.0, 5.0, 20.0));
    assert_eq!(live, "known", "{log}");
    assert!(
        log.contains("reread: unknown gave no week for Fable in this cycle"),
        "{log}"
    );
}

thread_local! {
    /// The logins whose `/usage` text was run, in order.
    static ASKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// The entry call naming the model: `aa` answers with a limit.
fn aa_is_limited(_: &Ctx, who: &ProfileName, _: bool, _: LimitModel, _: Duration) -> CallReply {
    match who.as_str() {
        "aa" => CallReply::Limit {
            spend: false,
            reset: Some(clock() + 3600),
        },
        _ => CallReply::Accepted,
    }
}

/// A login is read for the model at most once a cycle. The text of neither
/// target shows a named model, and the entry call on `aa` meets a limit, so
/// the choice is made again and falls on `bb`, whose text is not run again.
#[test]
fn a_move_refused_by_its_entry_call_runs_no_text_again() {
    let f = fleet(&["aa", "bb"], &[]);
    ASKED.with(|a| a.borrow_mut().clear());
    let table = [("aa", rd(10.0, 10.0, None)), ("bb", rd(30.0, 30.0, None))];
    let live = with_model(98.0, 50.0, 50.0);
    let out = run_tuned(&f, settings(), live, &table, &[], Mode::Watch, &|ctx| {
        ctx.reread = Some(|_, who, _| match who.as_str() {
            "aa" => (rd(10.0, 10.0, None), None),
            _ => (rd(30.0, 30.0, None), None),
        });
        ctx.model_read = Some(|_, who, _| {
            ASKED.with(|a| a.borrow_mut().push(who.to_string()));
            Some(Probed::failed())
        });
        ctx.entry_check = Some(aa_is_limited);
    });
    let log = f.log();
    assert_eq!(out, CycleOutcome::Swapped, "{log}");
    assert!(f.live_is("bb"), "{log}");
    assert_eq!(ASKED.with(|a| a.borrow().clone()), ["aa", "bb"], "{log}");
    let line = "reread: bb gave no week for Fable in this cycle";
    assert_eq!(log.matches(line).count(), 1, "{log}");
}

// --- What the operator sees -------------------------------------------------------

/// The cycle line gives the age of a model figure the cycle did not read, and
/// `rotate status` names the model that no login has room for.
#[test]
fn a_kept_figure_shows_its_age_and_status_names_a_model_with_no_room() {
    let f = fleet(&["rr"], &[]);
    let mut live = rd(10.0, 50.0, None);
    live.set_model_weeks(vec![UsageWindow {
        observed_at: Some(clock() - 1260),
        ..fable(99.0)
    }]);
    let table = [("rr", with_model(10.0, 10.0, 99.0))];
    run_tuned(&f, settings(), live, &table, &[], Mode::Watch, &|_| {});
    let log = f.log();
    assert!(log.contains("w=99%(Fable),model-cached=1260s"), "{log}");
    let ledger = f.e.rs.load_ledger().unwrap();
    assert_eq!(
        model_room_line(ledger.as_ref()).as_deref(),
        Some("model room: no login has room for Fable")
    );
}

#[path = "tests_issue_4153.rs"]
mod issue_4153;

/// Issue #4155: a successful fallback after a refusal must not re-date
/// the last direct reading in the usage file. A rise still gets recorded.
#[test]
fn a_live_429_repeat_keeps_the_stored_reading_time() {
    on_the_reader(40.0, 20.0, |f, ctx, t0| {
        TEXT.set(Some((40.0, 25.0)));
        run_cycle(ctx, Mode::Watch).unwrap();
        let stored = || fresh_reading(&f.e.root, "work", DAY, clock()).unwrap();
        assert!(stored().direct);
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        for (age, session, expected) in [(60, 40.0, t0), (120, 44.0, t0 + 120)] {
            set_clock(t0 + age);
            TEXT.set(Some((session, 25.0)));
            run_cycle(ctx, Mode::Watch).unwrap();
            let r = stored();
            assert_eq!(r.observed_at, expected, "{}", f.log());
            assert_eq!(r.session.unwrap().used_percentage, session);
        }
    });
}

/// Issue #4155: a 429 can repeat both aggregate figures while the only
/// source of a model week reports that it has reached the threshold.
#[test]
fn a_repeated_429_counts_a_new_or_higher_model_week() {
    let first = Some((60.0, 90.0));
    let fable = &[LimitModel::Fable][..];
    for (previous, session, models, ignore_fable, swap) in [
        (first, 60.0, fable, false, true),
        (None, 60.0, fable, false, true),
        (first, 60.0, &[LimitModel::Opus], false, false),
        (first, 58.0, fable, false, false),
        (first, 60.0, &[], false, true),
        (first, 60.0, &[], true, false),
        (first, 60.0, fable, true, true),
    ] {
        on_two_readers((60.0, 60.0), Some((10.0, 10.0)), |f, ctx, t0| {
            ctx.settings.models = HostModels::of(models);
            if ignore_fable {
                ctx.settings.overflow_ignores_model_week = ModelSet::of(&["Fable"]);
            }
            TEXT.set(previous);
            ctx.reread = Some(|_, _, _| (with_model(10.0, 10.0, 10.0), None));
            ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 10.0, 10.0)));
            assert_ne!(run_cycle(ctx, Mode::Watch).unwrap(), CycleOutcome::Swapped);
            REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
            set_clock(t0 + 60);
            TEXT.set(Some((session, 98.0)));
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            assert_eq!(
                out == CycleOutcome::Swapped,
                swap,
                "{previous:?}: {}",
                f.log()
            );
            assert_eq!(f.live_is("spare"), swap, "{}", f.log());
            if swap {
                let log = f.log();
                let line = log.lines().rfind(|l| l.contains("cycle live=")).unwrap();
                assert!(
                    line.contains("HTTP 429, last s=60%,w=60%,cached=60s"),
                    "{line}"
                );
                assert!(line.contains("fallback w=98%(Fable)"), "{line}");
            }
        });
    }
}

/// A new model observation changes the room needed for relief, without
/// making the repeated session current. At 97% the model has three points
/// left. A target at 80% has room for that move once the session ages out.
#[test]
fn a_model_rise_on_a_429_repeat_changes_room_without_renewing_the_session() {
    on_two_readers((60.0, 60.0), Some((10.0, 80.0)), |f, ctx, t0| {
        TEXT.set(None);
        ctx.reread = Some(|_, _, _| (with_model(10.0, 80.0, 10.0), None));
        ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 80.0, 10.0)));
        run_cycle(ctx, Mode::Watch).unwrap();
        REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
        for age in [60, 360] {
            set_clock(t0 + age);
            TEXT.set(Some((60.0, 97.0)));
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            assert_eq!(out == CycleOutcome::Swapped, age > 300, "{}", f.log());
        }
    });
}

/// A login already at the model threshold can leave as soon as a target
/// appears, even when the endpoint has refused every read since then.
#[test]
fn a_repeated_429_at_the_model_threshold_swaps_when_a_target_appears() {
    on_two_readers((60.0, 60.0), Some((10.0, 10.0)), |f, ctx, t0| {
        TEXT.set(Some((60.0, 98.0)));
        ctx.measure = Some(|ctx, snap| {
            measure_and_decide_by(ctx, snap, |ctx, snap, live, batch, now, start| {
                read(ctx, snap, live, (&[], batch.1), now, start)
            })
        });
        ctx.reread = Some(|_, _, _| (with_model(10.0, 10.0, 10.0), None));
        ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 10.0, 10.0)));
        for age in [0, 60, 120] {
            set_clock(t0 + age);
            REFUSE_LIVE.with(|r| r.store(age > 0, Ordering::Relaxed));
            if age == 120 {
                ctx.measure = Some(measured);
            }
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            assert_eq!(out == CycleOutcome::Swapped, age == 120, "{}", f.log());
        }
        assert!(f.live_is("spare"), "{}", f.log());
        assert!(f.log().contains("cached=120s"), "{}", f.log());
    });
}

/// Only a current model week read for this login can survive a repeat.
/// A lower figure can count once the earlier model window has ended.
#[test]
fn a_repeated_429_checks_the_model_account_and_both_reset_times() {
    use super::super::decide::{ModelAccount, Reading};
    use super::super::fresh::live::{Weeks, old_text};

    on_the_reader(60.0, 60.0, |f, ctx, t0| {
        let snap = snapshot(ctx, &State::new(&f.e.root).unwrap()).unwrap();
        let work = name("work");
        let key = snap.measured_account(&work).unwrap().usage_key();
        let mut prior = with_model(60.0, 60.0, 99.0);
        prior.windows.week_models[0].resets_at = Some(t0 + 60);
        ctx.live_series
            .note_weeks(&work, t0, 60.0, None, Weeks::of(&prior), t0);
        let mut answer = with_model(60.0, 60.0, 98.0);
        answer.text = true;
        answer.windows.model_account = Some(ModelAccount::Verified(key));
        let counts = |mut p: Probed, age| {
            let mut label = Some(ProbeLabel::Http429);
            assert!(old_text::resolve(ctx, &snap, t0 + age, &mut p, &mut label));
            assert_eq!(p.reading, Reading::Failed);
            p.windows.deciding_week().is_some()
        };
        assert!(!counts(answer.clone(), 59));
        assert!(counts(answer.clone(), 60));
        let mut carried = answer.clone();
        carried.carried = true;
        assert!(!counts(carried, 60));
        let mut unverified = answer.clone();
        unverified.windows.model_account = None;
        assert!(!counts(unverified, 60));
        answer.windows.week_models[0].resets_at = Some(t0 + 60);
        assert!(!counts(answer, 60));
    });
}

/// Issue #4155: a model week measured at the threshold permits a crossing
/// even when the aggregate figures repeat after a refusal. A near session
/// on its own still requires a target in the same organisation.
#[test]
fn a_measured_model_threshold_on_a_429_repeat_can_cross_organisations() {
    let orgs = &[("work", "org-a"), ("spare", "org-b")];
    let fable = &[LimitModel::Fable][..];
    for (models, previous, session, used, swap) in [
        (fable, Some(90.0), 60.0, 98.0, true),
        (fable, Some(90.0), 60.0, 100.0, true),
        (&[], Some(90.0), 60.0, 98.0, true),
        (fable, None, 60.0, 98.0, true),
        (&[LimitModel::Opus], Some(90.0), 60.0, 98.0, false),
        (fable, Some(90.0), 93.0, 97.0, false),
    ] {
        on_readers_in(orgs, (session, 60.0), Some((10.0, 20.0)), |f, ctx, t0| {
            ctx.settings.models = HostModels::of(models);
            ctx.settings.interval = 30;
            ctx.reread = Some(|_, _, _| (with_model(10.0, 20.0, 10.0), None));
            ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 20.0, 10.0)));
            TEXT.set(previous.map(|w| (session, w)));
            for age in [0, 30] {
                set_clock(t0 + age);
                assert_ne!(run_cycle(ctx, Mode::Watch).unwrap(), CycleOutcome::Swapped);
            }
            REFUSE_LIVE.with(|r| r.store(true, Ordering::Relaxed));
            set_clock(t0 + 60);
            TEXT.set(Some((session, used)));
            let out = run_cycle(ctx, Mode::Watch).unwrap();
            let log = f.log();
            assert_eq!(
                out == CycleOutcome::Swapped,
                swap,
                "{models:?} {previous:?}: {log}"
            );
            assert_eq!(f.live_is("spare"), swap, "{log}");
            assert_eq!(
                log.contains("affinity: crossing work->spare"),
                swap,
                "{log}"
            );
            assert_eq!(log.contains("reason=threshold"), swap, "{log}");
            assert!(
                log.contains("HTTP 429") && log.contains("cached=30s"),
                "{log}"
            );
        });
    }
}

/// The all-models week reaches 98% only on the outlook. A new model
/// figure below the threshold does not make that projection a measurement.
#[test]
fn a_week_projected_after_a_429_repeat_cannot_cross_organisations() {
    for (org, swap) in [("org-a", true), ("org-b", false)] {
        let orgs = &[("work", "org-a"), ("spare", org)];
        on_readers_in(orgs, (60.0, 80.0), Some((10.0, 20.0)), |f, ctx, t0| {
            ctx.settings.interval = 30;
            ctx.reread = Some(|_, _, _| (with_model(10.0, 20.0, 10.0), None));
            ctx.model_read = Some(|_, _, _| Some(with_model(10.0, 20.0, 10.0)));
            for (age, week, model) in [(0, 80.0, 50.0), (30, 86.0, 50.0), (60, 86.0, 51.0)] {
                set_clock(t0 + age);
                set_week(week, t0 + 3 * DAY);
                REFUSE_LIVE.with(|r| r.store(age == 60, Ordering::Relaxed));
                TEXT.set(Some((60.0, model)));
                let out = run_cycle(ctx, Mode::Watch).unwrap();
                assert_eq!(
                    out == CycleOutcome::Swapped,
                    swap && age == 60,
                    "{}",
                    f.log()
                );
            }
            let log = f.log();
            assert_eq!(log.contains("reason=projected"), swap, "{log}");
            assert!(!log.contains("affinity: crossing"), "{log}");
        });
    }
}
