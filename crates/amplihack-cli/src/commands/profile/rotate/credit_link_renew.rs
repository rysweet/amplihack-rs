//! Issue #3988, point 4: renew ahead. While the rotator's credit link
//! stands, the agent CLI in the session on the fallback's folder renews the
//! login about three to five minutes before `expiresAt` and renames its new
//! file over the link, so the host file goes stale until the next put back.
//! The rotator renews the host file first: each cycle, after the put back
//! and before the live refresh, when `expiresAt` is within the lead of the
//! cycle's clock. The new file is renamed over the host path, which the
//! link names, so both readers read it and the link stands.
//!
//! The lead is [`RENEW_AHEAD_SECS`], or more when the cycle interval needs
//! it: it is always more than one cycle longer than the agent CLI's own
//! window, [`CLIENT_RENEW_WINDOW_SECS`]. No existing setting serves:
//! `REFRESH_MARGIN_SECS` (60 s) is below the client's window,
//! `--sign-in-end-margin` concerns the refresh token's end, and `--interval`
//! is a cadence, not a lead. With no record, nothing here runs, and an
//! expired live login is renewed as before by `live_refresh`.

use super::credit_link::{At, load};
use crate::commands::profile::auto_switch::kit::CREDS;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::identify::{LoginKind, login_kind};
use crate::commands::profile::rotate::log::Sink;
use crate::commands::profile::usage_direct::{self, Refused};
use std::path::Path;

/// The agent CLI renews its login this long before `expiresAt` at most.
pub const CLIENT_RENEW_WINDOW_SECS: i64 = 300;

/// The least lead the rotator renews a linked host login with.
pub const RENEW_AHEAD_SECS: i64 = 1200;

/// The lead for a cycle interval of `interval` seconds: at least
/// [`RENEW_AHEAD_SECS`], and more than one cycle and a minute past the
/// agent CLI's window.
pub fn lead_secs(interval: u64) -> i64 {
    let interval = i64::try_from(interval).unwrap_or(i64::MAX / 4);
    RENEW_AHEAD_SECS.max(
        CLIENT_RENEW_WINDOW_SECS
            .saturating_add(interval)
            .saturating_add(60),
    )
}

/// Renews the login in the host folder when its `expiresAt` is within
/// `lead_ms` of `now_ms`. Arguments: the profile root, the host folder,
/// the linked fallback's folder, `now_ms` and `lead_ms`. `Ok(false)` when
/// it was not due.
pub type RenewAheadFn = fn(&Path, &Path, &Path, i64, i64) -> Result<bool, Refused>;

/// The renewal a cycle uses; in unit tests it sends nothing.
#[cfg(not(test))]
pub(in crate::commands::profile::rotate) const DEFAULT_RENEW_AHEAD: RenewAheadFn = renew_direct;
#[cfg(test)]
pub(in crate::commands::profile::rotate) const DEFAULT_RENEW_AHEAD: RenewAheadFn =
    |_, _, _, _, _| Ok(false);

/// `usage_direct::refresh_due_ahead` against the endpoints the environment
/// sets, with the live refresh's journals, cancel flag and time limit.
#[cfg_attr(test, allow(dead_code))]
pub fn renew_direct(
    root: &Path,
    host: &Path,
    pdir: &Path,
    now_ms: i64,
    lead_ms: i64,
) -> Result<bool, Refused> {
    let (ep, _warnings) = usage_direct::Endpoints::from_env();
    let state = root.join(".auto-switch.d");
    let journals = [
        state.join("journal.json"),
        state.join("rotate").join("journal.json"),
    ];
    let req = usage_direct::Request {
        creds_dir: host,
        journals: &journals,
        allow_refresh: true,
        cancel: &crate::commands::profile::usage_cmd::PROBE_CANCEL,
        timeout: crate::commands::profile::rotate::prelude::live_refresh::LIVE_REFRESH_TIMEOUT,
        now_ms,
    };
    usage_direct::refresh_due_ahead(&ep, &req, &usage_direct::Ctx::system(), lead_ms, pdir)
}

/// The log line for a renewal ahead.
pub fn renewed_line(profile: &str) -> String {
    format!("credit link: renewed the host sign-in for {profile} ahead of the agent CLI")
}

/// The log line for a renewal ahead that failed.
pub fn failed_line(profile: &str, why: &str) -> String {
    format!("credit link: renewal ahead failed for {profile} ({why})")
}

/// Whether the host login is due: its `expiresAt` is at or before
/// `now_s + lead_s`. A login with no `expiresAt` is never due.
pub fn due(host: &Path, now_s: i64, lead_s: i64) -> bool {
    usage_direct::recorded_expiry(host)
        .is_some_and(|at| at <= now_s.saturating_add(lead_s).saturating_mul(1000))
}

/// The renewal ahead as a cycle runs it, after the put back and before the
/// live refresh. Only while the rotator's link stands, never in a
/// read-only run, and only for an OAuth login at the host. The decision and
/// the renewal use the cycle's clock (`ctx.now`).
pub(in crate::commands::profile::rotate) fn in_cycle(ctx: &Ctx, out: &mut Sink) {
    if ctx.read_only {
        return;
    }
    let Ok(Some(rec)) = load(&ctx.rs) else {
        return;
    };
    if rec.at() != At::Standing {
        return;
    }
    let host = ctx.home.join(".claude");
    if Path::new(&rec.target) != host.join(CREDS)
        || login_kind(&host.join(CREDS)) != LoginKind::OAuth
    {
        return;
    }
    let Some(pdir) = rec.path().parent() else {
        return;
    };
    let now_s = (ctx.now)();
    let lead_s = lead_secs(ctx.settings.interval);
    if !due(&host, now_s, lead_s) {
        return;
    }
    let t = crate::commands::profile::auto_switch::kit::now();
    let now_ms = now_s.saturating_mul(1000);
    let lead_ms = lead_s.saturating_mul(1000);
    match (ctx.renew_ahead)(ctx.store.root(), &host, pdir, now_ms, lead_ms) {
        Ok(false) => {}
        Ok(true) => out.emit(t, &renewed_line(&rec.profile)),
        Err(Refused { why, .. }) => out.emit(t, &failed_line(&rec.profile, why)),
    }
}
