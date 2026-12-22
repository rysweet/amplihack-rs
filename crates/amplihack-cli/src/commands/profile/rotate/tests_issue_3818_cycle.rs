//! Issue #3818: on a host whose `--models` setting names a model, the cycle
//! makes one call naming that model on a login whose reading has no week
//! for it before a move onto it, in the same entry loop as the #3627 call on
//! a credit login; and a record of a limit on one model keeps its login from
//! that model only.
//!
//! Each test runs the real `run_cycle` on the shared scenario fixture: a
//! private HOME and profile root in a temporary folder, the plan login
//! `work` live, the stored plan logins `spare` and the names a test adds,
//! and a usage source that hands the test's readings to the real decision.
//! The entry call is the production one (`model_entry::check`, as
//! `Ctx::with_rereads` installs it): the cycle builds the command
//! `usage_cmd::call_reply` builds and starts a stand-in `claude` first on
//! `PATH`. The stand-in writes each call's `CLAUDE_CONFIG_DIR` folder name
//! and arguments to a file and answers per login, from a file the test
//! writes: accepted, the Fable spend-limit message with exit status 1, or a
//! bare exit status 1. One test has no `claude` on `PATH` at all. The bare
//! accepted-call check of #3627 is a stub that counts its calls and accepts,
//! as the #3627 tests use it (in one test, a stub that declines), and one
//! test stubs the entry call to stand for a stop during it. No real `claude`
//! starts and no request is made.
//!
//! The tests assert on the ledger's records, the hand-offs waiting, the swap record,
//! the live login, the outcome and the calls per login. The one count of
//! log lines compares a run with a run without the setting; no test pins
//! the wording of a line, and none uses a timer, a sleep or a retry.

use super::super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::super::decide::target_seen::tests_issue_2910_fixture::{
    Fleet, clock, fleet, name, reporter,
};
use super::super::decide::{Decision, Probed};
use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::observe::{Measurement, Snap, decide_measured};
use super::super::settings::{HostModels, Settings};
use super::super::spend_blocks::{credit_entry, model_entry};
use super::super::tests_revalidate_cause::{ctx_with, probes_for};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{CallAnswer, CallReply, ENV_CREDENTIAL_VARS};
use crate::commands::profile::usage_parse::{UsageReport, UsageState, UsageWindow};
use crate::test_support::{EnvGuard, env_lock, sh_quote, write_executable};
use amplihack_utils::limit_model::LimitModel::{self, Fable, Opus};
use amplihack_utils::rotator_status::swap_record::read_swap;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const DAY: i64 = 86_400;

#[path = "tests_issue_3824_entry.rs"]
mod tests_issue_3824_entry;

type Table = (Probed, Vec<(&'static str, Probed)>);

thread_local! {
    /// The readings the usage source hands to the decision.
    static TABLE: RefCell<Option<Table>> = RefCell::default();
    /// The logins the bare accepted-call check was asked about.
    static BARE: RefCell<Vec<String>> = RefCell::default();
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    let (live, table) = TABLE.with(|t| t.borrow().clone()).expect("readings");
    decide_measured(ctx, snap, live, probes_for(snap, &table), clock())
}

fn bare(_: &Ctx, who: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    BARE.with(|b| b.borrow_mut().push(who.to_string()));
    CallAnswer::Accepted
}

fn window(label: &str, used_percentage: f64, reset: i64) -> UsageWindow {
    UsageWindow {
        label: label.into(),
        used_percentage,
        resets_at: Some(reset),
        resets_text: None,
        observed_at: None,
    }
}

/// A reading at `session` and `week` percent, with a per-model week at the
/// percent given for each label.
fn read(session: f64, week: f64, weeks: &[(&str, f64)]) -> Probed {
    let start = clock();
    let state = if session >= 100.0 {
        UsageState::SessionExhausted
    } else {
        UsageState::Ok
    };
    let mut report = UsageReport::empty(state);
    report.session = Some(window("session", session, start + 3_600));
    report.week_all = Some(window("all models", week, start + DAY));
    report.week_models = weeks
        .iter()
        .map(|(label, used)| window(label, *used, start + 2 * DAY))
        .collect();
    Probed::from_report(&report)
}

/// `work` with no session room, so a move is due.
fn live_out() -> Probed {
    read(100.0, 50.0, &[])
}

/// The Fable spend-limit message, with a reset ten days ahead.
fn fable_limit() -> String {
    let at = chrono::Utc::now() + chrono::Duration::days(10);
    format!(
        "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets {} (UTC). Switch to another model to continue.",
        at.format("%b %-d, %H:%M")
    )
}

/// The stand-in `claude` in `dir/bin`. Each call appends its
/// `CLAUDE_CONFIG_DIR` folder name and its arguments to `dir/calls`, and is
/// answered by the word in `dir/answers/<login>`: `limit` gives the Fable
/// spend-limit message and status 1, `fail` a bare status 1, and anything
/// else, or no file, an accepted answer.
fn stand_in(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::create_dir_all(dir.join("answers")).unwrap();
    let body = format!(
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && {{ echo 2.1.247; exit 0; }}\n\
         login=${{CLAUDE_CONFIG_DIR##*/}}\n\
         echo \"$login $*\" >> {calls}\n\
         answer=accept\n\
         [ -f {answers}/\"$login\" ] && read -r answer < {answers}/\"$login\"\n\
         case \"$answer\" in\n\
         \x20 limit) echo {msg}; exit 1 ;;\n\
         \x20 fail-model) case \"$*\" in *--model*) exit 1 ;; *) echo {msg}; exit 1 ;; esac ;;\n\
         \x20 fail) exit 1 ;;\n\
         \x20 *) echo ok; exit 0 ;;\n\
         esac\n",
        calls = sh_quote(&dir.join("calls").to_string_lossy()),
        answers = sh_quote(&dir.join("answers").to_string_lossy()),
        msg = sh_quote(&fable_limit()),
    );
    write_executable(&bin.join("claude"), &body);
    bin
}

/// Sets the stand-in's answer for `who`.
fn answers(dir: &Path, who: &str, word: &str) {
    std::fs::write(dir.join("answers").join(who), word).unwrap();
}

/// Every call the cycle made, as `(login, arguments)`: the stand-in's, then
/// the bare check's.
fn calls(dir: &Path) -> Vec<(String, String)> {
    let text = std::fs::read_to_string(dir.join("calls")).unwrap_or_default();
    let mut got: Vec<(String, String)> = text
        .lines()
        .map(|l| {
            let (who, args) = l.split_once(' ').unwrap_or((l, ""));
            (who.to_string(), args.to_string())
        })
        .collect();
    got.extend(
        BARE.with(|b| std::mem::take(&mut *b.borrow_mut()))
            .into_iter()
            .map(|w| (w, String::new())),
    );
    got
}

/// The logins called, one entry per call.
fn called(dir: &Path) -> Vec<String> {
    calls(dir).into_iter().map(|(who, _)| who).collect()
}

/// Runs `body` on the fixture with the stand-in first on `PATH` (or, with
/// `no_claude`, no `claude` on `PATH`), the production entry call installed
/// and `models` as the host's setting.
fn exercise(
    names: &[&str],
    models: &[LimitModel],
    no_claude: bool,
    body: impl FnOnce(&Fleet, &mut Ctx, &Path),
) {
    let _lock = env_lock().lock().unwrap_or_else(|e| e.into_inner());
    let f = fleet(names, &[]);
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let empty = dir.path().join("empty");
    std::fs::create_dir_all(&empty).unwrap();
    let path = if no_claude {
        empty.display().to_string()
    } else {
        format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        )
    };
    let mut g = EnvGuard::set([
        ("HOME", f.e.home.to_str().unwrap()),
        ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
        ("PATH", path.as_str()),
    ]);
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    for var in [
        "CLAUDE_CONFIG_DIR",
        "AMPLIHACK_HOME",
        "CODEX_HOME",
        "AMPLIHACK_CLAUDE_BINARY_PATH",
        "CLAUDE_BINARY_PATH",
    ] {
        g.clear(var);
    }
    let mut ctx = ctx_with(&f.e, measure);
    ctx.settings = Settings {
        session_at: 95,
        week_at: 98,
        target_week_max: 99,
        overflow_wait: 0,
        overflow_unknown_reset: true,
        hold: 0,
        margin: 0,
        models: HostModels::of(models),
        ..reporter()
    };
    ctx.now = clock;
    ctx.entry_check = Some(model_entry::check);
    ctx.call_check = Some(bare);
    TABLE.with(|t| *t.borrow_mut() = None);
    BARE.with(|b| b.borrow_mut().clear());
    body(&f, &mut ctx, dir.path());
}

fn cycle(
    ctx: &mut Ctx,
    live: Probed,
    table: &[(&'static str, Probed)],
    mode: Mode,
) -> CycleOutcome {
    TABLE.with(|t| *t.borrow_mut() = Some((live, table.to_vec())));
    run_cycle(ctx, mode).unwrap()
}

/// The record of a limit on `model` the ledger holds for `who`.
fn record(f: &Fleet, who: &str, model: LimitModel) -> Option<ModelLimit> {
    let l = f.e.rs.load_ledger().unwrap().unwrap();
    l.model_limits.get(who, model).copied()
}

/// Whether a limit event for `who` waits for a later cycle (issue #3997).
fn handed_on(f: &Fleet, who: &str) -> bool {
    let prefix = format!("{who}.");
    let pending = super::super::step_block::handoff::pending(&f.e.rs);
    pending.iter().any(|n| n.starts_with(&prefix))
}

/// The login the rotator's swap record shows live.
fn swapped_to(f: &Fleet) -> Option<String> {
    read_swap(&f.e.root, clock()).map(|r| r.live_login)
}

/// Writes a stated Fable record for `who`, met ten minutes ago and ending
/// in three days, by the step's own insert rule.
fn fable_record(f: &Fleet, who: &str) {
    let mut l = f.e.rs.load_ledger().unwrap().unwrap();
    let at = clock() - 600;
    let rec = ModelLimit {
        at,
        until: clock() + 3 * DAY,
        stated: true,
        credit: false,
    };
    assert!(model_limit::insert(&mut l, &name(who), Fable, rec, at).unwrap());
    f.e.rs.save_ledger(&l).unwrap();
}

/// `spare` with the most room and no Fable week; `other` with a Fable week
/// with room. Both have an Opus week, so that on a host that uses both
/// models `spare` ranks first (issue #4026).
fn two_targets() -> Vec<(&'static str, Probed)> {
    vec![
        ("spare", read(10.0, 30.0, &[("Opus", 10.0)])),
        (
            "other",
            read(20.0, 60.0, &[("Fable", 40.0), ("Opus", 40.0)]),
        ),
    ]
}

// --- (a) A limit answer writes a record and the cycle moves on ------------------------

#[test]
fn a_spend_limit_answer_writes_a_record_and_the_same_cycle_moves_to_the_next_target() {
    exercise(&["other"], &[Fable, Opus], false, |f, ctx, dir| {
        answers(dir, "spare", "limit");
        let got = cycle(ctx, live_out(), &two_targets(), Mode::Watch);
        assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("other"), "{}", f.log());
        assert_eq!(swapped_to(f).as_deref(), Some("other"));
        let rec = record(f, "spare", Fable).expect("a Fable record for spare");
        assert!(!rec.credit, "a plan login's record");
        assert!(!handed_on(f, "spare"), "a record, never an event");
        let got = calls(dir);
        assert_eq!(got.len(), 1, "one call, on spare only: {got:?}");
        assert_eq!(got[0].0, "spare");
        assert!(got[0].1.ends_with("--model fable"), "{got:?}");
    });
}

// --- (b) A call with no answer, or a bare failed exit, moves as before ----------------

/// The number of rotate log lines the cycle of (b) writes on a host with no
/// setting, where the move onto `spare` is made with no call.
fn lines_without_setting() -> usize {
    let mut n = 0;
    exercise(&[], &[], false, |f, ctx, dir| {
        let got = cycle(
            ctx,
            live_out(),
            &[("spare", read(10.0, 30.0, &[]))],
            Mode::Watch,
        );
        assert_eq!(got, CycleOutcome::Swapped);
        assert!(called(dir).is_empty());
        n = f.log().lines().count();
    });
    n
}

#[test]
fn a_bare_failed_exit_or_no_claude_moves_with_one_line_and_writes_nothing() {
    let before = lines_without_setting();
    for no_claude in [false, true] {
        exercise(&[], &[Fable], no_claude, |f, ctx, dir| {
            answers(dir, "spare", "fail");
            let got = cycle(
                ctx,
                live_out(),
                &[("spare", read(10.0, 30.0, &[]))],
                Mode::Watch,
            );
            assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
            assert!(f.live_is("spare"), "no_claude {no_claude}: {}", f.log());
            assert_eq!(swapped_to(f).as_deref(), Some("spare"));
            assert_eq!(record(f, "spare", Fable), None, "nothing recorded");
            assert!(!handed_on(f, "spare"), "no event");
            let want = if no_claude { 0 } else { 1 };
            assert_eq!(called(dir).len(), want, "no_claude {no_claude}");
            assert_eq!(
                f.log().lines().count(),
                before + 1,
                "one more line than without the setting: {}",
                f.log()
            );
        });
    }
}

// --- (c) The check under the lock -----------------------------------------------------

/// The decision the fixture's cycle reaches: a move onto `spare`.
fn move_to_spare(ctx: &Ctx, f: &Fleet) -> (Snap, Measurement) {
    let state = State::new(&f.e.root).unwrap();
    let snap = super::super::observe::snapshot(ctx, &state).unwrap();
    TABLE.with(|t| *t.borrow_mut() = Some((live_out(), vec![("spare", read(10.0, 30.0, &[]))])));
    let m = measure(ctx, &snap).unwrap();
    assert!(
        matches!(&m.decision, Decision::Swap { to, .. } if to.as_str() == "spare"),
        "{:?}",
        m.decision
    );
    (snap, m)
}

#[test]
fn a_move_under_the_lock_onto_a_login_without_its_model_call_stays() {
    exercise(&[], &[Fable], false, |f, ctx, dir| {
        let (snap, m) = move_to_spare(ctx, f);
        let held = credit_entry::hold(ctx, &snap, Box::new(m));
        assert_eq!(held.decision, Decision::Stay, "no call under the lock");
        assert!(held.tag.is_none());
        assert!(called(dir).is_empty(), "and none was made");
        // Allowed by a call this cycle, the move goes ahead.
        let (snap, mut m) = move_to_spare(ctx, f);
        m.seen.extra.model_entry.allowed.insert(name("spare"));
        let before = m.decision.clone();
        let held = credit_entry::hold(ctx, &snap, Box::new(m));
        assert_eq!(held.decision, before);
        // A host with no setting, or a dry run, is unchanged.
        for (models, read_only) in [
            (HostModels::default(), false),
            (HostModels::of(&[Fable]), true),
        ] {
            ctx.settings.models = models;
            ctx.read_only = read_only;
            let (snap, m) = move_to_spare(ctx, f);
            let before = m.decision.clone();
            assert_eq!(credit_entry::hold(ctx, &snap, Box::new(m)).decision, before);
        }
        ctx.read_only = false;
    });
}

// --- (d) A credit login reached by the second decision --------------------------------

#[test]
fn a_credit_login_reached_after_a_model_refusal_gets_one_call_that_governs_entry() {
    for credit_answer in ["accept", "limit"] {
        exercise(&["credit"], &[Fable], false, |f, ctx, dir| {
            f.mark_overflow("credit");
            answers(dir, "spare", "limit");
            answers(dir, "credit", credit_answer);
            let table = [
                ("spare", read(10.0, 30.0, &[])),
                ("credit", read(0.0, 0.0, &[])),
            ];
            let got = cycle(ctx, live_out(), &table, Mode::Watch);
            let mut who = called(dir);
            who.sort();
            assert_eq!(who, ["credit", "spare"], "one call each: {}", f.log());
            assert!(record(f, "spare", Fable).is_some_and(|r| !r.credit));
            if credit_answer == "accept" {
                assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("credit"));
                assert!(!handed_on(f, "credit"));
                assert_eq!(record(f, "credit", Fable), None);
            } else {
                // #3824: a named-model limit keeps the credit login out
                // this cycle and writes only an ordinary model record.
                assert_ne!(got, CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("work"));
                assert!(!handed_on(f, "credit"), "{}", f.log());
                assert!(record(f, "credit", Fable).is_some_and(|r| !r.credit));
            }
        });
    }
}

/// The bare accepted-call check, declining every call it counts.
fn bare_declines(_: &Ctx, who: &ProfileName, _: bool, _: Duration) -> CallAnswer {
    BARE.with(|b| b.borrow_mut().push(who.to_string()));
    CallAnswer::Declined
}

#[test]
fn a_credit_login_whose_model_call_fails_bare_is_entered_on_its_own_call() {
    // The call naming Fable on `credit` exits 1 with no limit message. That
    // does not stop the move (#3818), and the #3627 call with no model then
    // decides entry: accepted, the cycle moves; declined, it does not.
    for bare_accepts in [true, false] {
        exercise(&["credit"], &[Fable], false, |f, ctx, dir| {
            f.mark_overflow("credit");
            answers(dir, "spare", "limit");
            answers(dir, "credit", "fail");
            if !bare_accepts {
                ctx.call_check = Some(bare_declines);
            }
            let table = [
                ("spare", read(10.0, 30.0, &[])),
                ("credit", read(0.0, 0.0, &[])),
            ];
            let got = cycle(ctx, live_out(), &table, Mode::Watch);
            let on_credit: Vec<String> = calls(dir)
                .into_iter()
                .filter(|(who, _)| who == "credit")
                .map(|(_, args)| args)
                .collect();
            assert_eq!(on_credit.len(), 2, "{on_credit:?}: {}", f.log());
            assert!(on_credit[0].ends_with("--model fable"), "{on_credit:?}");
            assert_eq!(on_credit[1], "", "then the bare call: {on_credit:?}");
            assert_eq!(record(f, "credit", Fable), None, "nothing recorded");
            assert!(!handed_on(f, "credit"), "no event");
            assert!(record(f, "spare", Fable).is_some_and(|r| !r.credit));
            if bare_accepts {
                assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("credit"), "{}", f.log());
                assert_eq!(swapped_to(f).as_deref(), Some("credit"));
            } else {
                assert_ne!(got, CycleOutcome::Swapped, "{}", f.log());
                assert!(f.live_is("work"), "{}", f.log());
            }
        });
    }
}

// --- (e) and (f) A record keeps its login from its model only -------------------------

#[test]
fn a_fable_record_does_not_keep_a_login_from_a_host_that_names_opus() {
    // `spare` gives an Opus week: no call. Without one, an accepted call
    // naming Opus allows the move.
    for weeks in [&[("Opus", 20.0)][..], &[][..]] {
        exercise(&[], &[Opus], false, |f, ctx, dir| {
            fable_record(f, "spare");
            let got = cycle(
                ctx,
                live_out(),
                &[("spare", read(10.0, 30.0, weeks))],
                Mode::Watch,
            );
            assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
            assert!(f.live_is("spare"));
            let got = calls(dir);
            if weeks.is_empty() {
                assert_eq!(got.len(), 1, "{got:?}");
                assert!(got[0].1.ends_with("--model opus"), "{got:?}");
            } else {
                assert!(got.is_empty(), "{got:?}");
            }
            assert!(record(f, "spare", Fable).is_some(), "the record stands");
        });
    }
}

#[test]
fn a_fable_record_keeps_a_login_from_a_host_that_names_fable_or_names_nothing() {
    for models in [&[Fable][..], &[][..]] {
        exercise(&[], models, false, |f, ctx, dir| {
            fable_record(f, "spare");
            let got = cycle(
                ctx,
                live_out(),
                &[("spare", read(10.0, 30.0, &[("Opus", 20.0)]))],
                Mode::Watch,
            );
            assert_ne!(got, CycleOutcome::Swapped, "{models:?}: {}", f.log());
            assert!(f.live_is("work"));
            assert!(called(dir).is_empty(), "{models:?}");
        });
    }
}

#[test]
fn a_host_with_no_setting_moves_onto_a_login_without_a_model_week_with_no_call() {
    exercise(&["other"], &[], false, |f, ctx, dir| {
        answers(dir, "spare", "limit");
        let got = cycle(ctx, live_out(), &two_targets(), Mode::Watch);
        assert_eq!(got, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("spare"), "as before");
        assert!(called(dir).is_empty());
        assert_eq!(record(f, "spare", Fable), None);
    });
}

// --- No call on a dry run or after a stop ---------------------------------------------

/// An entry call that a stop request cuts short: the stop is set while the
/// call runs, and the answer is a limit.
fn stopped_during(ctx: &Ctx, _: &ProfileName, _: bool, _: LimitModel, _: Duration) -> CallReply {
    BARE.with(|b| b.borrow_mut().push("during".into()));
    if let Some(stop) = &ctx.stop {
        stop.store(true, Ordering::Relaxed);
    }
    CallReply::Limit {
        spend: true,
        reset: None,
    }
}

#[test]
fn no_call_is_made_on_a_dry_run_and_an_answer_cut_short_by_a_stop_is_dropped() {
    exercise(&["other"], &[Fable, Opus], false, |f, ctx, dir| {
        answers(dir, "spare", "limit");
        cycle(ctx, live_out(), &two_targets(), Mode::DryRun);
        assert!(called(dir).is_empty(), "no call on a dry run");
        assert_eq!(record(f, "spare", Fable), None);
        // A stop requested before the cycle: no call.
        ctx.stop = Some(Arc::new(AtomicBool::new(true)));
        cycle(ctx, live_out(), &two_targets(), Mode::Watch);
        assert!(called(dir).is_empty(), "no call after a stop request");
        // A stop requested while the call runs: no record, no new decision.
        ctx.stop = Some(Arc::new(AtomicBool::new(false)));
        ctx.entry_check = Some(stopped_during);
        let got = cycle(ctx, live_out(), &two_targets(), Mode::Watch);
        assert_eq!(called(dir), ["during"], "one call");
        assert_eq!(got, CycleOutcome::Stopped);
        assert_eq!(record(f, "spare", Fable), None, "the answer is dropped");
        assert!(f.live_is("work"), "nothing moved");
    });
}
