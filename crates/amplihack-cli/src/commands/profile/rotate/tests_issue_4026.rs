//! Issue #4026: every cycle reads the live login's week for the models
//! `--models` names, the next login is ranked on its room for them, and a
//! candidate whose read fails is passed over in the same cycle.
//!
//! The logins are invented. The live reading of the first test goes through
//! the production row reader, with a loopback stand-in for the usage
//! endpoint, whose body has no model's week, and a stand-in for the `/usage`
//! text. The other tests run the real cycle on the #2910 fixture.

use super::super::cycle::event_read::measure_and_decide_by;
use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target::ranked;
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter_deployed, run_tuned, set_clock, unread,
};
use super::super::decide::{Measured, Probed};
use super::super::measure::{self, Gathered, Live, ProbeLabel};
use super::super::observe::{Measurement, Snap};
use super::super::settings::{HostModels, Settings};
use super::super::tests_issue_1870::rd;
use super::super::tests_issue_1886::{creds_doc, endpoints, fake_token, usage_body};
use super::super::tests_revalidate_cause::ctx_with;
use super::super::tests_swap::{CREDS, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits::ProbeMode;
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_cmd::{ENV_CREDENTIAL_VARS, Probe};
use crate::commands::profile::usage_direct::USAGE_PATH;
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::commands::profile::usage_source::{Source, SourceEnv};
use crate::test_support::{EnvGuard, env_lock};
use amplihack_utils::limit_model::LimitModel;
use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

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
    /// What the `/usage` text shows for Fable.
    static FABLE: Cell<f64> = const { Cell::new(0.0) };
    /// The `/usage` text runs, by login.
    static TEXTS: RefCell<Vec<(String, ProbeMode)>> = const { RefCell::new(Vec::new()) };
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
            let report = UsageReport {
                // The text's own session figure is not taken.
                session: Some(UsageWindow {
                    label: "session".into(),
                    ..fable(77.0)
                }),
                week_models: vec![fable(FABLE.with(Cell::get))],
                ..UsageReport::empty(UsageState::Ok)
            };
            Probe::read(report, Source::Fallback)
        });
        assert!(p.error.is_none(), "{who}: {:?}", p.error);
        for w in &mut p.report.week_models {
            w.observed_at.get_or_insert(now);
        }
        measure::reading(who.as_str(), &p)
    };
    let live = one(&name("work"), true);
    let others = candidates.iter().map(|c| (c.clone(), one(c, false)));
    (live, None, others.collect(), Vec::new())
}

fn measured(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, read)
}

/// The endpoint gives the live login's session and all-models week and no
/// model's week. The text form gives Fable's, 56% and a cycle later 97%, so
/// the second cycle moves before the week is spent. The text form is run
/// once a cycle, for the live login alone.
#[test]
fn a_live_login_at_56_then_97_for_the_model_moves_before_100() {
    let f = fleet(&[], &[]);
    let t0 = clock();
    let body = usage_body(t0 + 3 * 3600, t0 + 3 * DAY);
    let fake = FakeHttp::start(move |seen, _| match seen.path.as_str() {
        USAGE_PATH => Reply::json(200, &body),
        _ => Reply::json(404, &serde_json::json!({})),
    });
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
    sign_in(&f);
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let _env = EnvGuard::unset(ENV_CREDENTIAL_VARS);
    let mut ctx = ctx_with(&f.e, measured);
    ctx.settings = settings();
    ctx.now = clock;
    for (i, (used, moves)) in [(56.0, false), (97.0, true)].into_iter().enumerate() {
        set_clock(t0 + 60 * i as i64);
        FABLE.with(|u| u.set(used));
        TEXTS.with(|t| t.borrow_mut().clear());
        let out = run_cycle(&mut ctx, Mode::Watch).unwrap();
        let log = f.log();
        assert_eq!(out == CycleOutcome::Swapped, moves, "{used}: {log}");
        let texts = TEXTS.with(|t| t.borrow().clone());
        assert_eq!(texts, [("work".to_string(), ProbeMode::Text)], "{used}");
        assert!(log.contains(&format!("w={used}%(Fable)")), "{log}");
    }
    assert!(f.live_is("spare"), "{}", f.log());
}

/// Gives each fixture login a token the direct read can send.
fn sign_in(f: &Fleet) {
    for path in [f.e.live(), f.e.root.join("spare").join(CREDS)] {
        let old: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let mut new: serde_json::Value =
            serde_json::from_str(&creds_doc(&fake_token(), 8 * 3_600_000)).unwrap();
        new["task1753FakeIdentity"] = old["task1753FakeIdentity"].clone();
        private(&path, &new.to_string());
    }
}

// --- The next login, ranked on the model -----------------------------------------

/// Room for the model comes first, by the smaller of the model's room and
/// the all-models room; then a login with no figure for the model; then one
/// whose week for it is spent. With no model named, the order is today's.
#[test]
fn a_target_is_ranked_on_its_room_for_the_model() {
    set_clock(crate::commands::profile::auto_switch::kit::now());
    let logins: Vec<Measured> = [
        ("aa-spent", with_model(0.0, 20.0, 98.0)),
        ("bb-unknown", rd(0.0, 5.0, None)),
        // The more session room and the less weekly room.
        ("cc-less", with_model(10.0, 20.0, 60.0)),
        ("dd-more", with_model(50.0, 40.0, 30.0)),
    ]
    .iter()
    .map(|(n, p)| Measured::new(name(n), p))
    .collect();
    let order = |s: Settings| -> Vec<String> {
        let s = Settings {
            target_week_max: 99,
            ..s
        };
        let found = ranked(&s, &logins, 0);
        found.iter().map(|(n, _)| n.to_string()).collect()
    };
    let by_model = ["dd-more", "cc-less", "bb-unknown", "aa-spent"];
    assert_eq!(order(settings()), by_model);
    let today = ["bb-unknown", "dd-more", "cc-less", "aa-spent"];
    assert_eq!(order(reporter_deployed()), today);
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
