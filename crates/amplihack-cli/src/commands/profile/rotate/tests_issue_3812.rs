//! Issue #3812: `profile switch` to a login whose sign-in end has passed is
//! refused when that end was never cached. The switch reads it with the
//! rotator's reader (a stand-in `claude auth status`) before the lock, and
//! moves nothing.

use super::cycle::Ctx;
use super::settings;
use super::switch::{NO_LOGIN_FILE, NOT_READ, REPLACED, kept_line, switch_in, unread_line};
use super::tests_swap::{env, n};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::FakeExchange;
use crate::commands::profile::pointer;
use crate::commands::profile::sign_in_end::{Cause, Claude, cache_path, utc};
use crate::commands::profile::tests_sign_in_end::StandIn;
use std::fs;

#[test]
fn switch_reads_an_uncached_passed_end_and_refuses() {
    let (e, s) = (env(), StandIn::new());
    let end = chrono::Utc::now().timestamp() - 3 * 3600;
    s.answer("spare", &utc(Some(end)));
    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.sign_in_claude = s.claude();
    ctx.exchange = FakeExchange::working();
    let live_file = e.home.join(".claude").join(".credentials.json");
    let spare_file = e.root.join("spare").join(".credentials.json");
    let ledger = |e: &super::tests_swap::Env| e.rs.load_ledger().unwrap().and_then(|l| l.live);
    let before = (
        ledger(&e),
        fs::read(&live_file).unwrap(),
        fs::read(&spare_file).unwrap(),
    );
    let pointer_before = pointer::read(&e.root).unwrap();

    // The refusal names the end the reader returned, so a refusal for an
    // unrelated reason does not pass.
    match switch_in(ctx, &n("spare")) {
        Err(ProfileError::RotateRefused(reason)) => {
            assert!(reason.contains(&utc(Some(end))), "{reason}");
        }
        other => panic!("expected a refusal naming the end, got {other:?}"),
    }
    assert_eq!(s.count("spare"), 1, "the reader ran once for the target");
    let after = (
        ledger(&e),
        fs::read(&live_file).unwrap(),
        fs::read(&spare_file).unwrap(),
    );
    assert_eq!(after, before);
    assert_ne!(after.0.as_deref(), Some("spare"));
    assert_eq!(pointer::read(&e.root).unwrap(), pointer_before);
}

/// A read that gives no end is not a gate (the switch goes on), but the
/// log names its cause, so "not checked" is told apart from "not passed".
#[test]
fn switch_logs_the_cause_when_the_end_read_fails() {
    let (e, s) = (env(), StandIn::new());
    s.fail("spare");
    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.sign_in_claude = s.claude();
    ctx.exchange = FakeExchange::working();
    let result = switch_in(ctx, &n("spare"));
    assert!(result.is_ok(), "a failed read is not a gate: {result:?}");
    let live = e.rs.load_ledger().unwrap().and_then(|l| l.live);
    assert_eq!(live.as_deref(), Some("spare"), "the switch moved");
    assert_eq!(s.count("spare"), 1, "the reader ran once for the target");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    let line = kept_line(&n("spare"), Some(Cause::Exited.text()));
    assert!(log.contains(&line), "{line:?} not in the log:\n{log}");
}

fn ctx_with(e: &super::tests_swap::Env, claude: Claude) -> Ctx {
    let settings = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), settings);
    ctx.sign_in_claude = claude;
    ctx.exchange = FakeExchange::working();
    ctx
}

/// A switch to the ledger's live login moves nothing, so its end would
/// decide nothing: no `claude` runs, in `~/.claude` or in the folder.
#[test]
fn switch_to_the_live_login_reads_no_end() {
    let (e, s) = (env(), StandIn::new());
    assert_eq!(
        e.rs.load_ledger().unwrap().and_then(|l| l.live).as_deref(),
        Some("work")
    );
    let end = chrono::Utc::now().timestamp() + 30 * 86_400;
    s.answer("live", &utc(Some(end)));

    let result = switch_in(ctx_with(&e, s.claude()), &n("work"));
    assert!(result.is_ok(), "{result:?}");
    assert_eq!(s.count("live"), 0, "~/.claude was not read");
    assert_eq!(s.count("work"), 0, "the parked folder was not read");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(!log.contains(NOT_READ), "{log}");
}

/// A subscription target with no login file runs no `claude`, and the
/// line says so rather than that `claude` reported no end. The fixture's
/// `spare` carries an API-key setting, which with no login file makes it
/// an API-key profile (no end, no line), so it is dropped here.
#[test]
fn switch_names_a_missing_login_file_as_the_cause() {
    let (e, s) = (env(), StandIn::new());
    fs::remove_file(e.slot("spare")).unwrap();
    fs::write(e.root.join("spare/.claude.json"), "{}").unwrap();
    assert_eq!(
        crate::commands::profile::kind::kind_of(&e.store, &n("spare"), &e.home),
        crate::commands::profile::kind::Kind::Subscription
    );

    let _ = switch_in(ctx_with(&e, s.claude()), &n("spare"));
    assert_eq!(s.count("spare"), 0, "no claude ran for a missing file");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    let line = unread_line(&n("spare"), Some(NO_LOGIN_FILE));
    assert!(log.contains(&line), "{line:?} not in the log:\n{log}");
}

/// An API-key profile has no sign-in end. The rotator never reads one
/// (issue #3750), so the switch runs no `claude` for it and logs no
/// unread end.
#[test]
fn switch_to_an_api_key_profile_reads_no_end() {
    let (e, s) = (env(), StandIn::new());
    fs::write(e.slot("spare"), "{}").unwrap();

    let _ = switch_in(ctx_with(&e, s.claude()), &n("spare"));
    assert_eq!(s.count("spare"), 0, "no claude ran for an API-key profile");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(!log.contains(NOT_READ), "{log}");
}

/// The common API-key cases: no login file at all, with an `api-key`
/// override or with an API-key setting. The kind is checked before the
/// file, so the switch logs no "no login file" line for a profile that has
/// no sign-in end.
#[test]
fn switch_to_an_api_key_profile_without_a_login_file_reads_no_end() {
    use crate::commands::profile::kind::{Kind, kind_of};
    use std::os::unix::fs::PermissionsExt;
    for with_override in [true, false] {
        let (e, s) = (env(), StandIn::new());
        fs::remove_file(e.slot("spare")).unwrap();
        if with_override {
            fs::write(e.root.join("spare/.claude.json"), "{}").unwrap();
            let toggle = e.root.join(".auto-switch");
            fs::write(&toggle, "enabled=off\nkind=spare:api-key\n").unwrap();
            fs::set_permissions(&toggle, fs::Permissions::from_mode(0o600)).unwrap();
        }
        assert_eq!(kind_of(&e.store, &n("spare"), &e.home), Kind::Platform);

        let _ = switch_in(ctx_with(&e, s.claude()), &n("spare"));
        assert_eq!(s.count("spare"), 0, "no claude ran for an API-key profile");
        let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
        assert!(!log.contains(NOT_READ), "override={with_override}: {log}");
    }
}

/// A login in the auto-switch exclude list is never read by any command,
/// since a renewal here could sign out another machine that shares it; nor
/// is any login read when that list cannot be read. The switch to it is
/// refused later, so the read would decide nothing.
#[test]
fn switch_to_an_excluded_login_reads_no_end() {
    use std::os::unix::fs::PermissionsExt;
    // An excluded `spare`, then an exclude file open to other users, which
    // cannot be trusted and so excludes every profile.
    for (body, mode) in [
        ("enabled=off\nthreshold=95\nexclude=spare\n", 0o600),
        ("enabled=off\nthreshold=95\nexclude=\n", 0o666),
    ] {
        let (e, s) = (env(), StandIn::new());
        let end = chrono::Utc::now().timestamp() - 3 * 3600;
        s.answer("spare", &utc(Some(end)));
        let toggle = e.root.join(".auto-switch");
        fs::write(&toggle, body).unwrap();
        fs::set_permissions(&toggle, fs::Permissions::from_mode(mode)).unwrap();

        let result = switch_in(ctx_with(&e, s.claude()), &n("spare"));
        assert!(result.is_err(), "mode {mode:o}: {result:?}");
        assert_eq!(s.count("spare"), 0, "mode {mode:o}: no claude ran");
        assert_eq!(s.count("live"), 0, "mode {mode:o}: no claude ran");
        let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
        assert!(!log.contains(NOT_READ), "mode {mode:o}: {log}");
    }
}

/// With a cache that cannot be written, the locked snapshot cannot read the
/// end back, so the end read before the lock is merged into it. The merge
/// takes place only while the login file is the one that was read.
#[test]
fn an_unsaved_end_is_used_only_for_the_login_file_that_was_read() {
    for replaced in [false, true] {
        let (e, s) = (env(), StandIn::new());
        let end = chrono::Utc::now().timestamp() - 3 * 3600;
        s.answer("spare", &utc(Some(end)));
        let spare_file = e.root.join("spare").join(".credentials.json");
        if replaced {
            // A new sign-in replaces the file while `claude` reads the old one.
            s.replace_login("spare", &spare_file);
        }
        fs::create_dir_all(cache_path(&e.root)).unwrap();

        let result = switch_in(ctx_with(&e, s.claude()), &n("spare"));
        assert_eq!(s.count("spare"), 1, "replaced={replaced}: one read");
        let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
        let dropped = unread_line(&n("spare"), Some(REPLACED));
        let named_end = |r: &Result<_, ProfileError>| matches!(r, Err(ProfileError::RotateRefused(why)) if why.contains(&utc(Some(end))));
        if replaced {
            assert!(
                !named_end(&result),
                "the old file's end decided: {result:?}"
            );
            assert!(log.contains(&dropped), "{dropped:?} not in the log:\n{log}");
        } else {
            assert!(named_end(&result), "expected the end refusal: {result:?}");
            assert!(!log.contains(&dropped), "{log}");
        }
    }
}

/// When the locked snapshot finds the target live, though the ledger did
/// not name it (a login-less profile whose recorded account is the one in
/// `~/.claude`), the switch moves nothing, so no unread-end line is written.
#[test]
fn no_unread_line_when_the_locked_snapshot_finds_the_target_live() {
    use crate::commands::profile::auto_switch::kit::State;
    let (e, s) = (env(), StandIn::new());
    // No ledger: the read runs for `work`'s folder, which has no login file.
    fs::remove_file(&e.rs.ledger).unwrap();
    assert!(!e.slot("work").exists());
    let state = State::new(&e.root).unwrap();
    let a = super::tests::tests_fixture_identity::read(&e.home.join(".claude")).unwrap();
    crate::commands::profile::expected::record(&state, &n("work"), &a).unwrap();

    let result = switch_in(ctx_with(&e, s.claude()), &n("work"));
    assert!(
        matches!(&result, Ok(Ok(super::switch::Switched::AlreadyLive(w))) if w.as_str() == "work"),
        "{result:?}"
    );
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(!log.contains(NOT_READ), "{log}");
}

/// A read that ran and then could not save the cache is logged even when
/// the locked snapshot finds the target live and drops the unread-end
/// lines. Here `work`'s login file is removed while `claude` reads it, so
/// under the lock the profile is found live through its recorded account.
#[test]
fn a_cache_save_failure_is_logged_when_the_target_is_found_live() {
    use crate::commands::profile::auto_switch::kit::State;
    let (e, s) = (env(), StandIn::new());
    fs::remove_file(&e.rs.ledger).unwrap();
    let work_file = e.slot("work");
    fs::copy(e.slot("spare"), &work_file).unwrap();
    s.remove_login("work", &work_file);
    s.fail("work");
    fs::create_dir_all(cache_path(&e.root)).unwrap();
    let state = State::new(&e.root).unwrap();
    let a = super::tests::tests_fixture_identity::read(&e.home.join(".claude")).unwrap();
    crate::commands::profile::expected::record(&state, &n("work"), &a).unwrap();

    let result = switch_in(ctx_with(&e, s.claude()), &n("work"));
    assert!(
        matches!(&result, Ok(Ok(super::switch::Switched::AlreadyLive(w))) if w.as_str() == "work"),
        "{result:?}"
    );
    assert_eq!(s.count("work"), 1, "the read ran");
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(!log.contains(NOT_READ), "{log}");
    // The save failure names the cache file.
    let saved = cache_path(&e.root).display().to_string();
    assert!(log.contains(&saved), "{saved:?} not in the log:\n{log}");
}
