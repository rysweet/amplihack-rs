//! Issue #3768: the production model check (`model_check::check`, as
//! `Ctx::with_rereads` installs it) run by the real `run_cycle` against a
//! stand-in `claude` on `PATH`.
//!
//! The fixture is the one `tests_issue_3768_check.rs` uses: a private HOME
//! and profile root, with the credit logins `first-credits` (tier 1, live)
//! and `team-credits` (tier 2), and a usage source that hands fixed readings
//! to the real decision. The model check is not stubbed: the cycle builds
//! the command `usage_cmd::call_accepted` builds and starts it. The stand-in
//! `claude` answers `--version`, writes each call's arguments to a file, and
//! accepts a call only when it names `--model fable`; any other call gets the
//! Fable spend-limit message and exit status 1, as the service answers a
//! login whose Fable limit is spent. No real `claude` starts and no request
//! is made.

use super::super::cycle::Ctx;
use super::super::spend_blocks::model_check;
use super::super::tests_issue_1804_cycle::{CREDITS, Fx};
use super::tests_issue_3504_cycle::{TIER1, tier1_live};
use super::tests_issue_3768_check::{cycle, private_env, record, stands};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::{self, CallAnswer};
use crate::test_support::{EnvGuard, env_lock, sh_quote, write_executable};
use amplihack_utils::limit_model::LimitModel;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The Fable spend-limit message, with a reset ten days ahead.
fn fable_limit() -> String {
    let at = chrono::Utc::now() + chrono::Duration::days(10);
    format!(
        "You\u{2019}ve hit your org\u{2019}s monthly spend limit \u{b7} 5 of 5 used \u{b7} your Fable limit resets {} (UTC). Switch to another model to continue.",
        at.format("%b %-d, %H:%M")
    )
}

/// The stand-in `claude` in `dir/bin`, writing each call's arguments, one
/// line per call, to `dir/calls`. Returns the `bin` directory.
fn stand_in(dir: &Path) -> PathBuf {
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let calls = dir.join("calls");
    let body = format!(
        "#!/bin/sh\n\
         [ \"$1\" = --version ] && {{ echo 2.1.247; exit 0; }}\n\
         echo \"$*\" >> {calls}\n\
         model=\n\
         while [ $# -gt 0 ]; do\n\
         \x20 [ \"$1\" = --model ] && model=\"$2\"\n\
         \x20 shift\n\
         done\n\
         [ \"$model\" = fable ] && {{ echo OK; exit 0; }}\n\
         echo {msg}\n\
         exit 1\n",
        calls = sh_quote(&calls.to_string_lossy()),
        msg = sh_quote(&fable_limit()),
    );
    write_executable(&bin.join("claude"), &body);
    bin
}

/// The calls the stand-in received, one argument line each.
fn calls(dir: &Path) -> Vec<String> {
    std::fs::read_to_string(dir.join("calls"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

/// `PATH` with the stand-in first, and no override that would resolve
/// another `claude`.
fn on_path(bin: &Path) -> EnvGuard {
    let path = std::env::var("PATH").unwrap_or_default();
    let path = format!("{}:{path}", bin.display());
    let mut g = EnvGuard::set([("PATH", path.as_str())]);
    for var in ["AMPLIHACK_CLAUDE_BINARY_PATH", "CLAUDE_BINARY_PATH"] {
        g.clear(var);
    }
    g
}

/// The fixture, with the production model check installed and a credit
/// record for `model` on `team-credits` written ten minutes ago.
fn start(model: LimitModel) -> (Fx, Ctx) {
    let (f, mut c) = tier1_live(&format!("{TIER1}:1,{CREDITS}:2"));
    c.model_check = Some(model_check::check);
    record(&f, CREDITS, model, true);
    (f, c)
}

/// The production accepted-call check with no `--model`: what
/// `call_check::check` runs, put where the model check runs.
fn no_model(c: &Ctx, n: &ProfileName, live: bool, _: LimitModel, t: Duration) -> CallAnswer {
    let via = if live {
        usage_cmd::CallVia::Live
    } else {
        usage_cmd::CallVia::Profile
    };
    usage_cmd::call_accepted(&c.store, n, via, None, t)
}

#[test]
fn a_call_naming_fable_is_accepted_and_ends_the_credit_record() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let (f, mut c) = start(LimitModel::Fable);
    let _env = private_env(&f, &c);
    let _path = on_path(&bin);
    cycle(&mut c);
    let got = calls(dir.path());
    assert_eq!(got.len(), 1, "one call for the one record: {got:?}");
    assert!(
        got[0].ends_with("--model fable"),
        "the call names the model as `claude` takes it: {got:?}"
    );
    assert!(!stands(&f, CREDITS, LimitModel::Fable), "the record ended");
}

#[test]
fn a_call_without_the_model_meets_the_limit_and_leaves_the_record_standing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let (f, mut c) = start(LimitModel::Fable);
    c.model_check = Some(no_model);
    let _env = private_env(&f, &c);
    let _path = on_path(&bin);
    cycle(&mut c);
    let got = calls(dir.path());
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(!got[0].contains("--model"), "{got:?}");
    assert!(stands(&f, CREDITS, LimitModel::Fable), "the record stands");
}

#[test]
fn a_call_naming_another_model_meets_the_limit_and_leaves_its_record_standing() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let dir = tempfile::tempdir().unwrap();
    let bin = stand_in(dir.path());
    let (f, mut c) = start(LimitModel::Opus);
    let _env = private_env(&f, &c);
    let _path = on_path(&bin);
    cycle(&mut c);
    let got = calls(dir.path());
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].ends_with("--model opus"), "{got:?}");
    assert!(stands(&f, CREDITS, LimitModel::Opus), "the record stands");
}
