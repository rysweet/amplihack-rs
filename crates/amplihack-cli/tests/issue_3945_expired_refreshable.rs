//! Issue #3945: an expired but refreshable access token does not stop a
//! swap. The swap's claim scan renews an expired login that has no record
//! once and reads it; a renewal the token server rejects claims nothing; and
//! a scan read that stops the swap names its profile in the alert.
//!
//! Reuses the #1753 fixture: fake credentials, a loopback refresh and
//! identity endpoint, and an isolated home under the task-owned TMPDIR. The
//! switch moves `work` (live) to `extra`, which has no record, so the swap
//! scans every other profile for a claim. `spare` has no record either.
//!
//! The outgoing and incoming side of the same change is covered by the unit
//! test `rotate::tests_issue_3945_swap`: in a cycle the prelude renews
//! `~/.claude` and the snapshot renews each candidate first, so only the
//! clock could bring either login to the swap expired.

#![cfg(unix)]

use crate::issue_1753_login_identity::{Endpoint, fixture, run};
#[cfg(target_os = "linux")]
use crate::support::fake_proc::{FAKE_PID_BASE, FakeProc};
use crate::support::profile_rotate::{Fixture, ino, private_file, text};
use std::sync::atomic::Ordering;

fn expires_at(path: &std::path::Path) -> i64 {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    v["claudeAiOauth"]["expiresAt"].as_i64().unwrap()
}

/// The fixture with no record for `extra` or `spare`.
fn unrecorded() -> (Fixture, Endpoint) {
    let (f, ep) = fixture();
    for p in ["extra", "spare"] {
        std::fs::remove_file(f.root.join(format!(".auto-switch.d/expected/{p}.json"))).unwrap();
    }
    (f, ep)
}

/// `spare`'s token is past `expiresAt`, with a refresh token the endpoint
/// renews when allowed. A session runs on `spare`, so the snapshot does not
/// renew it as a candidate: the swap's claim scan is the first to read it.
/// Keep the returned process table alive while commands run.
#[cfg(target_os = "linux")]
fn expired_spare() -> (Fixture, Endpoint, FakeProc) {
    expired_spare_in("spare", true)
}

/// `spare`'s token is past `expiresAt`, holding a refresh token when
/// `refreshable`. A session runs in `session`'s folder.
#[cfg(target_os = "linux")]
fn expired_spare_in(session: &str, refreshable: bool) -> (Fixture, Endpoint, FakeProc) {
    let (f, ep) = unrecorded();
    let path = f.slot("spare");
    assert!(path.starts_with(f.tmp.path()));
    let mut value: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    value["claudeAiOauth"]["expiresAt"] = (chrono::Utc::now().timestamp_millis() - 60_000).into();
    if !refreshable {
        let oauth = value["claudeAiOauth"].as_object_mut().unwrap();
        assert!(oauth.remove("refreshToken").is_some());
    }
    private_file(&path, &value.to_string());
    let fake = FakeProc::new();
    fake.process(FAKE_PID_BASE)
        .cmdline(&["claude"])
        .status('S')
        .environ(&[("CLAUDE_CONFIG_DIR", f.root.join(session).to_str().unwrap())]);
    f.with_proc(&fake);
    (f, ep, fake)
}

fn assert_switched_to_extra(f: &Fixture, out: &std::process::Output) {
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(ino(&f.home_login()), Some(f.extra_ino));
    assert_eq!(ino(&f.slot("work")), Some(f.live_ino));
    assert_eq!(f.ledger().unwrap()["live"], "extra");
}

#[cfg(target_os = "linux")]
#[test]
fn expired_refreshable_profile_in_the_claim_scan_is_renewed_and_the_swap_goes_ahead() {
    let (f, ep, _proc) = expired_spare();
    ep.refresh_allowed.store(true, Ordering::Relaxed);
    let out = run(&f, &ep, &["profile", "switch", "extra"]);
    assert_switched_to_extra(&f, &out);
    assert!(ep.refreshes.load(Ordering::Relaxed) > 0, "spare renewed");
    assert!(
        expires_at(&f.slot("spare")) > chrono::Utc::now().timestamp_millis(),
        "spare holds the renewed login"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn rejected_renewal_in_the_claim_scan_claims_nothing_and_the_swap_goes_ahead() {
    let (f, ep, _proc) = expired_spare();
    let out = run(&f, &ep, &["profile", "switch", "extra"]);
    assert_switched_to_extra(&f, &out);
    assert!(ep.refreshes.load(Ordering::Relaxed) > 0, "renewal sent");
    assert!(
        expires_at(&f.slot("spare")) <= chrono::Utc::now().timestamp_millis(),
        "the rejected login is left as it was"
    );
}

#[test]
fn claim_scan_read_that_stops_the_swap_names_its_profile() {
    let (f, ep) = unrecorded();
    // A login file others can write is never trusted; it stops the scan.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(f.slot("spare"), std::fs::Permissions::from_mode(0o620)).unwrap();
    let before = f.logins();
    let _ = run(&f, &ep, &["profile", "rotate"]);
    assert_eq!(f.logins(), before, "nothing moved");
    assert_eq!(f.ledger().unwrap()["live"], "work");
    let log = f.log();
    let refusals: Vec<&str> = log.lines().filter(|l| l.contains("swap refused")).collect();
    assert!(!refusals.is_empty(), "{log}");
    assert!(
        refusals.iter().all(|l| l.contains("spare")),
        "the refusal names the profile: {log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn expired_login_with_no_refresh_token_in_the_claim_scan_claims_nothing() {
    let (f, ep, _proc) = expired_spare_in("spare", false);
    ep.refresh_allowed.store(true, Ordering::Relaxed);
    let out = run(&f, &ep, &["profile", "switch", "extra"]);
    assert_switched_to_extra(&f, &out);
    assert_eq!(ep.refreshes.load(Ordering::Relaxed), 0, "nothing to send");
}

/// Issue #4223: the stand-in serves every connection by itself, so one that
/// sends nothing keeps no other request of the command from its answer.
#[cfg(target_os = "linux")]
#[test]
fn swap_goes_ahead_while_another_connection_to_the_endpoint_sends_nothing() {
    let (f, ep, _proc) = expired_spare_in("spare", false);
    ep.refresh_allowed.store(true, Ordering::Relaxed);
    let _silent = ep.silent_connection();
    let out = run(&f, &ep, &["profile", "switch", "extra"]);
    assert_switched_to_extra(&f, &out);
    assert_eq!(ep.refreshes.load(Ordering::Relaxed), 0, "nothing to send");
}

/// A folder the lease view bars from refresh is never refreshed by the claim
/// scan: `work` hosts `spare`'s login, as in `issue_1753_expired_live`, and a
/// session in `work` keeps the lease in force. The expired, unrecorded login
/// in `spare` is read as it is and stops the swap, naming the profile.
#[cfg(target_os = "linux")]
#[test]
fn leased_folder_in_the_claim_scan_is_not_refreshed_and_stops_the_swap_by_name() {
    let (f, ep, _proc) = expired_spare_in("work", true);
    ep.refresh_allowed.store(true, Ordering::Relaxed);
    let now = chrono::Utc::now().timestamp();
    private_file(
        &f.root.join(".auto-switch.d/ledger.json"),
        &serde_json::json!({"version": 1, "hosts": {"work": {"live": "spare",
            "swapped_at": now - 60, "pre_swap_fingerprint": null}}})
        .to_string(),
    );
    let before = f.logins();
    let _ = run(&f, &ep, &["profile", "rotate"]);
    assert_eq!(ep.refreshes.load(Ordering::Relaxed), 0, "no refresh sent");
    assert_eq!(f.logins(), before, "nothing moved");
    assert!(
        expires_at(&f.slot("spare")) <= chrono::Utc::now().timestamp_millis(),
        "spare's login is left as it was"
    );
    let log = f.log();
    let refusals: Vec<&str> = log.lines().filter(|l| l.contains("swap refused")).collect();
    assert!(!refusals.is_empty(), "{log}");
    assert!(
        refusals.iter().all(|l| l.contains("spare")),
        "the refusal names the profile: {log}"
    );
}
