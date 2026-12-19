//! Issue #3988, point 4: renew ahead. While the rotator's link stands, the
//! host file is renewed before the agent CLI's own window, on the cycle's
//! clock, under the agent CLI's lock in both folders, and the new file is
//! renamed over the host path so the link still names it. With no record,
//! nothing is renewed early. The renewal is the real
//! `usage_direct::refresh_due_ahead` against a loopback stand-in token
//! server; nothing reaches a real endpoint.

use super::credit_link::{self, At, STORAGE_LOCK};
use super::credit_link_move::LINK_IN;
use super::credit_link_renew::{
    CLIENT_RENEW_WINDOW_SECS, RENEW_AHEAD_SECS, due, failed_line, in_cycle, lead_secs, renewed_line,
};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::log::{Sink, open_or_warn};
use crate::commands::profile::rotate::swap::{Source, swap};
use crate::commands::profile::rotate::tests_revalidate_cause::{ctx_with, log_of};
use crate::commands::profile::rotate::tests_swap::{Env, LOCK, NOW, env, ino_at, n};
use crate::commands::profile::tests_fake_http::{FakeHttp, Reply};
use crate::commands::profile::usage_direct::{self, Endpoints, Refused, Request, reason};
use crate::test_support::virtual_clock::VirtualClock;
use serde_json::{Value, json};
use std::cell::{Cell, RefCell};
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::time::Duration;

static NO_CANCEL: AtomicBool = AtomicBool::new(false);

/// The cycle clock of these tests, in seconds.
const T0: i64 = 1_800_000_000;

thread_local! {
    static CLOCK: Cell<i64> = const { Cell::new(T0) };
    /// Each call of the stand-in renewal: host, fallback folder, now, lead.
    static CALLS: RefCell<Vec<(PathBuf, PathBuf, i64, i64)>> = const { RefCell::new(Vec::new()) };
}

fn clock() -> i64 {
    CLOCK.with(Cell::get)
}

fn record_call(_: &Path, host: &Path, pdir: &Path, now: i64, lead: i64) -> Result<bool, Refused> {
    CALLS.with(|c| c.borrow_mut().push((host.into(), pdir.into(), now, lead)));
    Ok(true)
}

fn refuse_call(_: &Path, _: &Path, _: &Path, _: i64, _: i64) -> Result<bool, Refused> {
    Err(reason::REFRESH_BUSY.into())
}

fn calls() -> Vec<(PathBuf, PathBuf, i64, i64)> {
    CALLS.with(|c| c.borrow().clone())
}

fn link_in(e: &Env) {
    LINK_IN.with(|c| *c.borrow_mut() = Some(n("spare")));
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    LINK_IN.with(|c| *c.borrow_mut() = None);
    assert_eq!(out.unwrap(), n("work"));
}

/// Writes the host login by a rename, as the agent CLI does, with a
/// refresh token and an `expiresAt` `secs` after [`T0`].
fn host_expiring_in(e: &Env, secs: i64) {
    let path = e.live();
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    let oauth = doc["claudeAiOauth"].as_object_mut().unwrap();
    oauth.insert("accessToken".into(), "FAKE-ACCESS-3988-old".into());
    oauth.insert("refreshToken".into(), "FAKE-REFRESH-3988-old".into());
    oauth.insert("expiresAt".into(), ((T0 + secs) * 1000).into());
    let tmp = path.with_file_name(".credentials.json.tmp.1");
    fs::write(&tmp, doc.to_string()).unwrap();
    fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    fs::rename(&tmp, &path).unwrap();
}

fn ctx(e: &Env) -> Ctx {
    CLOCK.with(|c| c.set(T0));
    CALLS.with(|c| c.borrow_mut().clear());
    let mut ctx = ctx_with(e, not_measured);
    ctx.now = clock;
    ctx.renew_ahead = record_call;
    ctx
}

/// Nothing here measures: the renewal ahead runs before any reading.
fn not_measured(
    _: &Ctx,
    _: &crate::commands::profile::rotate::observe::Snap,
) -> Result<
    crate::commands::profile::rotate::observe::Measurement,
    crate::commands::profile::ProfileError,
> {
    Err(crate::commands::profile::ProfileError::RotateRefused(
        "not measured".into(),
    ))
}

fn cycle(ctx: &Ctx, e: &Env) {
    let mut out = Sink::new(open_or_warn(&e.rs.log, &e.rs.log1), false, true);
    in_cycle(ctx, &mut out);
}

fn access(p: &Path) -> String {
    let doc: Value = serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap();
    doc["claudeAiOauth"]["accessToken"]
        .as_str()
        .unwrap()
        .to_string()
}

#[test]
fn the_lead_is_more_than_one_cycle_past_the_agent_cli_window() {
    assert_eq!(RENEW_AHEAD_SECS, 1200);
    assert_eq!(CLIENT_RENEW_WINDOW_SECS, 300);
    assert_eq!(lead_secs(60), 1200);
    assert_eq!(lead_secs(300), 1200);
    for interval in [0u64, 60, 300, 840, 841, 1200, 3600, 86_400] {
        let lead = lead_secs(interval);
        assert!(lead >= RENEW_AHEAD_SECS);
        assert!(
            lead > CLIENT_RENEW_WINDOW_SECS + interval as i64,
            "interval {interval}: lead {lead}"
        );
    }
    assert_eq!(lead_secs(3600), 300 + 3600 + 60);
    assert!(lead_secs(u64::MAX) > 0);
}

#[test]
fn due_compares_expires_at_with_the_given_clock_only() {
    let e = env();
    link_in(&e);
    let host = e.home.join(".claude");
    host_expiring_in(&e, 1200);
    assert!(due(&host, T0, 1200), "at the lead's edge it is due");
    assert!(!due(&host, T0 - 1, 1200));
    assert!(due(&host, T0 + 600, 1200));
    // A login with no expiresAt is never due.
    assert!(!due(&e.root.join("work"), T0, 1200));
}

#[test]
fn a_standing_link_with_a_login_inside_the_lead_is_renewed_ahead() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 600);
    let ctx = ctx(&e);
    cycle(&ctx, &e);
    let lead = lead_secs(ctx.settings.interval);
    assert_eq!(
        calls(),
        [(
            e.home.join(".claude"),
            e.root.join("spare"),
            T0 * 1000,
            lead * 1000
        )]
    );
    assert!(
        log_of(&e).contains(&renewed_line("spare")),
        "{}",
        log_of(&e)
    );
}

#[test]
fn a_login_outside_the_lead_is_not_renewed() {
    let e = env();
    link_in(&e);
    let ctx = ctx(&e);
    host_expiring_in(&e, lead_secs(ctx.settings.interval) + 1);
    cycle(&ctx, &e);
    assert!(calls().is_empty());
    // The same file a second later on the cycle's clock is due.
    CLOCK.with(|c| c.set(T0 + 1));
    cycle(&ctx, &e);
    assert_eq!(calls().len(), 1);
}

#[test]
fn no_record_means_no_early_renewal() {
    let e = env();
    // `work` is live with a plain login, no link: today's path only.
    let mut doc: Value = serde_json::from_str(&fs::read_to_string(e.live()).unwrap()).unwrap();
    doc["claudeAiOauth"]["expiresAt"] = json!((T0 + 60) * 1000);
    fs::write(e.live(), doc.to_string()).unwrap();
    let ctx = ctx(&e);
    cycle(&ctx, &e);
    assert!(calls().is_empty());
    assert!(credit_link::load(&e.rs).unwrap().is_none());
}

#[test]
fn a_replaced_link_or_a_read_only_run_renews_nothing() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 60);
    // A write in the profile's folder replaced the link; the put back runs
    // first, so this step sees only a link that stands.
    let p = e.slot("spare");
    let tmp = p.with_file_name(".credentials.json.tmp.2");
    fs::write(&tmp, "{\"claudeAiOauth\":{\"accessToken\":\"X\"}}").unwrap();
    fs::rename(&tmp, &p).unwrap();
    assert_eq!(credit_link::load(&e.rs).unwrap().unwrap().at(), At::Plain);
    let mut ctx = ctx(&e);
    cycle(&ctx, &e);
    assert!(calls().is_empty());
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 60);
    ctx = self::ctx(&e);
    ctx.read_only = true;
    cycle(&ctx, &e);
    assert!(calls().is_empty());
}

#[test]
fn a_failed_renewal_ahead_is_logged_and_moves_nothing() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 60);
    let before = ino_at(&e.live());
    let mut ctx = ctx(&e);
    ctx.renew_ahead = refuse_call;
    cycle(&ctx, &e);
    assert!(
        log_of(&e).contains(&failed_line("spare", reason::REFRESH_BUSY)),
        "{}",
        log_of(&e)
    );
    assert_eq!(ino_at(&e.live()), before);
}

/// The real renewal against a loopback stand-in token server.
fn renew(e: &Env, now_s: i64, lead_s: i64) -> (Result<bool, Refused>, usize) {
    let fake = FakeHttp::scripted(|_, _| {
        Reply::json(
            200,
            &json!({"access_token": "FAKE-ACCESS-3988-new", "expires_in": 28_800}),
        )
    });
    let (ep, _) = Endpoints::resolve(
        Some(OsStr::new(&fake.base())),
        Some(OsStr::new(&fake.token_url())),
    );
    let host = e.home.join(".claude");
    let journals = [e.rs.journal.clone()];
    let req = Request {
        creds_dir: &host,
        journals: &journals,
        allow_refresh: true,
        cancel: &NO_CANCEL,
        timeout: Duration::from_secs(10),
        now_ms: now_s * 1000,
    };
    let clock = VirtualClock::shared();
    let counter = AtomicUsize::new(0);
    let ctx =
        usage_direct::Ctx::new(&*clock, &counter, Duration::from_secs(120)).with_transport(&fake);
    let r = usage_direct::refresh_due_ahead(&ep, &req, &ctx, lead_s * 1000, &e.root.join("spare"));
    (
        r,
        fake.count("POST", fake.token_url().trim_start_matches(&fake.base())),
    )
}

#[test]
fn the_renewal_ahead_renames_at_the_host_and_both_readers_read_it() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 600);
    let old = ino_at(&e.live());
    let (r, posts) = renew(&e, T0, 1200);
    assert_eq!(r.map_err(|r| r.why), Ok(true));
    assert_eq!(posts, 1);
    // A new file at the host path, read by the host and, through the link,
    // by the session on the fallback's folder.
    assert_ne!(ino_at(&e.live()), old);
    assert_eq!(access(&e.live()), "FAKE-ACCESS-3988-new");
    assert_eq!(access(&e.slot("spare")), "FAKE-ACCESS-3988-new");
    assert_eq!(
        credit_link::load(&e.rs).unwrap().unwrap().at(),
        At::Standing
    );
    assert_eq!(fs::metadata(e.live()).unwrap().nlink(), 1);
    for dir in [e.home.join(".claude"), e.root.join("spare")] {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(!dir.join(lock).exists(), "{lock} left in {}", dir.display());
        }
    }
}

/// The renewal ahead takes the agent CLI's storage write lock in both
/// folders, as the link's other steps do: a writer holding it in either
/// folder holds the renewal off, and its lock is left in place.
#[test]
fn a_held_storage_write_lock_in_either_folder_holds_the_renewal_ahead_off() {
    for held_in in ["host", "spare"] {
        let e = env();
        link_in(&e);
        host_expiring_in(&e, 600);
        let (held, other) = if held_in == "host" {
            (e.home.join(".claude"), e.root.join("spare"))
        } else {
            (e.root.join("spare"), e.home.join(".claude"))
        };
        fs::create_dir(held.join(STORAGE_LOCK)).unwrap();
        let old = ino_at(&e.live());
        let (r, posts) = renew(&e, T0, 1200);
        assert_eq!(r.map_err(|r| r.why), Err(reason::REFRESH_BUSY), "{held_in}");
        assert_eq!(posts, 0, "{held_in}");
        assert_eq!(ino_at(&e.live()), old, "{held_in}");
        assert!(held.join(STORAGE_LOCK).exists(), "the writer's lock stays");
        for dir in [&e.home.join(".claude"), &e.root.join("spare")] {
            assert!(!dir.join(LOCK).exists(), "{held_in}: {}", dir.display());
        }
        assert!(!other.join(STORAGE_LOCK).exists(), "{held_in}");
    }
}

#[test]
fn the_renewal_ahead_sends_nothing_before_the_lead() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 1201);
    let old = ino_at(&e.live());
    let (r, posts) = renew(&e, T0, 1200);
    assert_eq!(r.map_err(|r| r.why), Ok(false));
    assert_eq!(posts, 0);
    assert_eq!(ino_at(&e.live()), old);
}

#[test]
fn a_session_renewing_in_the_fallback_folder_holds_the_renewal_ahead_off() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 600);
    let held = e.root.join("spare").join(LOCK);
    fs::create_dir(&held).unwrap();
    let old = ino_at(&e.live());
    let (r, posts) = renew(&e, T0, 1200);
    assert!(r.is_err());
    assert_eq!(posts, 0);
    assert_eq!(ino_at(&e.live()), old);
    assert!(held.exists(), "the session's lock is not taken away");
    assert!(!e.home.join(".claude").join(LOCK).exists());
}

/// The session on the fallback's folder renewed after the cycle saw the
/// link standing and before the renewal ahead took its locks: the link is
/// now its plain file, and the host file holds a refresh token already
/// spent. Under the locks the link is checked again and nothing is sent.
#[test]
fn a_profile_side_renewal_before_the_locks_holds_the_renewal_ahead_off() {
    let e = env();
    link_in(&e);
    host_expiring_in(&e, 600);
    let p = e.slot("spare");
    let tmp = p.with_file_name(".credentials.json.tmp.3");
    fs::write(&tmp, fs::read_to_string(e.live()).unwrap()).unwrap();
    fs::set_permissions(&tmp, std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    fs::rename(&tmp, &p).unwrap();
    assert_eq!(credit_link::load(&e.rs).unwrap().unwrap().at(), At::Plain);
    let old = ino_at(&e.live());
    let (r, posts) = renew(&e, T0, 1200);
    assert_eq!(r.map_err(|r| r.why), Err(reason::REFRESH_BUSY));
    assert_eq!(posts, 0, "the spent refresh token is not sent");
    assert_eq!(ino_at(&e.live()), old);
    for dir in [e.home.join(".claude"), e.root.join("spare")] {
        for lock in [LOCK, STORAGE_LOCK] {
            assert!(!dir.join(lock).exists(), "{lock} left in {}", dir.display());
        }
    }
}
