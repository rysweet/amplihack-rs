//! Issue #3750: rotation by sign-in end time (`profile::sign_in_end`).
//!
//! - A candidate whose end time is within `--sign-in-end-margin`
//!   is no target ([`Skip::SignInEnd`]).
//! - A live login whose end time is within the margin makes a
//!   swap due ([`Reason::SignInEnd`]) to the best login the threshold rule
//!   would take; with none, the rotator stays.
//! - Issue #3808: an enabled margin includes elapsed end times. A reported
//!   end alone never authorizes dead-login recovery; that requires conclusive
//!   identity evidence, ledger ownership and the last swap's credential inode.
//! - One ALERT is written for each login and end time when the end time
//!   first comes within `--sign-in-end-alert-days`, and one more when it
//!   first comes within the margin. The ledger records each. This covers
//!   every stored OAuth login that is not excluded: a login that is no
//!   target (a session runs on it, it is leased, hosting or parked) is read
//!   as well, and so is every login while the rotator is pinned, since a
//!   read of the end time measures no usage.
//!
//! An end time that cannot be read changes no choice, makes no swap due,
//! writes no ALERT and leaves no ledger entry.
//!
//! No `claude` runs while the rotate state lock is held. Each snapshot
//! reads the end times from the cache only ([`cached`]); the cycle starts
//! `claude auth status` for logins with no cache entry once it has dropped
//! the lock after step 3, before it measures ([`read_unlocked`]), so step
//! 6, which reads the cache again, sees the same times. A held cycle writes
//! its ALERTs under the lock from the cache, then reads with the lock
//! released ([`read_for_next`]) and takes a fresh locked snapshot before
//! recording any newly discovered ALERT in the same held cycle.

use super::cycle::Ctx;
use super::decide::target::{self, LiveRoom};
use super::decide::{Decision, Measured, Reading, Reason, session_room};
use super::identify::Skip;
use super::ledger::{MAX_RECORDS, RotateLedger};
use super::log::Sink;
use super::observe::Snap;
use super::overflow::{OverflowInput, Verdict};
use super::settings::{Settings, shown};
pub(super) use super::sign_in_end_lines::{cycle_entries, skip_line, status_lines};
pub(super) use super::sign_in_end_record::SignInEndAlert;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_limits;
use crate::commands::profile::sign_in_end::{Claude, Place, read_all, utc};
use amplihack_utils::organisation_affinity::Affinity;
use std::collections::BTreeMap;
use std::ffi::OsString;

/// `--sign-in-end-margin` and its variable.
pub(super) const MARGIN: (&str, &str) = (
    "--sign-in-end-margin",
    "AMPLIHACK_ROTATE_SIGN_IN_END_MARGIN",
);
/// The default margin: 2 hours.
const DEFAULT_MARGIN: u64 = 2 * 3600;
/// The largest margin: 30 days.
const MAX_MARGIN: u64 = 30 * 86_400;
const DAY: i64 = 86_400;

/// The margin in seconds: the flag, then its variable, then 2 hours. A
/// whole number with an optional `s`, `m`, `h` or `d`; a bare number is
/// seconds. Anything else, or more than 30 days, is an error naming the
/// flag or variable.
pub(super) fn margin(
    flag: Option<&str>,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> Result<u64, ProfileError> {
    let var = env(MARGIN.1).filter(|v| !v.is_empty());
    let (name, raw) = match (flag, &var) {
        (Some(raw), _) => (MARGIN.0, raw.to_string()),
        (None, Some(v)) => (MARGIN.1, v.to_string_lossy().into_owned()),
        (None, None) => return Ok(DEFAULT_MARGIN),
    };
    parse_duration(&raw)
        .filter(|v| *v <= MAX_MARGIN)
        .ok_or_else(|| {
            ProfileError::RotateConfig(format!(
                "invalid rotate setting {name} {}: expected a whole number with an optional \
             s, m, h or d, at most 30d",
                shown(&raw)
            ))
        })
}

fn parse_duration(raw: &str) -> Option<u64> {
    let (digits, unit) = match raw.as_bytes().last()? {
        b's' => (&raw[..raw.len() - 1], 1),
        b'm' => (&raw[..raw.len() - 1], 60),
        b'h' => (&raw[..raw.len() - 1], 3600),
        b'd' => (&raw[..raw.len() - 1], 86_400),
        _ => (raw, 1),
    };
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse::<u64>().ok()?.checked_mul(unit)
}

/// Whether `end` is within the enabled margin, including past ends.
pub(super) fn within_margin(s: &Settings, end: i64, now: i64) -> bool {
    let margin = i64::try_from(s.sign_in_end_margin).unwrap_or(i64::MAX);
    margin > 0 && end.saturating_sub(now) <= margin
}

/// Whether `end` is within the alert days at `now`. An end in the past is.
pub(super) fn within_days(s: &Settings, end: i64, now: i64) -> bool {
    let days = i64::try_from(s.sign_in_end_alert_days).unwrap_or(i64::MAX);
    days > 0 && end.saturating_sub(now) <= days.saturating_mul(DAY)
}

/// Which `claude` a cycle runs for an end time: none in a dry run.
fn claude(ctx: &Ctx) -> Claude {
    if ctx.read_only {
        Claude::CacheOnly
    } else {
        ctx.sign_in_claude.clone()
    }
}

/// The logins a snapshot reads: the live login (when given), then `others`.
pub(super) fn logins<'a>(
    live: Option<&ProfileName>,
    others: impl IntoIterator<Item = &'a ProfileName>,
) -> Vec<(ProfileName, Place)> {
    live.map(|n| (n.clone(), Place::Live))
        .into_iter()
        .chain(others.into_iter().map(|n| (n.clone(), Place::Parked)))
        .collect()
}

/// The known end times of `logins`, by profile name, from the cache only:
/// no `claude` starts. Unknown ones are left out. [`snapshot`] reads this
/// way, since it runs with the rotate state lock held (step 3, the held
/// cycle and step 6), and no `claude` runs under that lock.
///
/// [`snapshot`]: super::observe::snapshot
pub(super) fn cached(ctx: &Ctx, logins: &[(ProfileName, Place)]) -> BTreeMap<String, i64> {
    // A cache-only read takes nothing, so it writes nothing and cannot fail.
    known(ctx, logins, &Claude::CacheOnly).0
}

/// The known end times of `logins`, and [`Reader::save`]'s failure line.
fn known(
    ctx: &Ctx,
    logins: &[(ProfileName, Place)],
    claude: &Claude,
) -> (BTreeMap<String, i64>, Option<String>) {
    let (parallel, _) = probe_limits::parallel_from_host(logins.len());
    let (ends, unsaved) = read_all(&ctx.store, &ctx.home, claude, logins, parallel, false);
    let ends = logins
        .iter()
        .zip(ends)
        .filter_map(|((n, _), e)| Some((n.to_string(), e.end?)))
        .collect();
    (ends, unsaved)
}

/// Logs a failed write of the cache: while it cannot be written, each cycle
/// runs `claude` again for every login, and this line says why.
fn log_unsaved(out: &mut Sink, unsaved: Option<String>) {
    if let Some(line) = unsaved {
        out.emit(now(), &line);
    }
}

/// Reads the end times of the logins `snap` names, with the rotate state
/// lock released: a cycle calls it after step 3 drops the lock and before
/// it measures, and a held cycle after it drops the lock. Logins with no
/// cache entry for their login file are read in parallel, as `profile
/// usage` reads them, within the probe parallelism bound
/// (`AMPLIHACK_PROFILE_USAGE_PARALLEL`). A login already read, including
/// one whose read failed, adds no wait: a failure is kept with its cause
/// and not run again until its login file changes or a person runs
/// `profile usage --sign-in-ends`. The results replace `snap`'s end times,
/// and a candidate now within the margin is left out; the names so left
/// out are returned, including elapsed ends when the margin is enabled. A
/// dry run starts no `claude` and changes nothing. A
/// cache that cannot be written is logged to `out`.
pub(super) fn read_unlocked(ctx: &Ctx, out: &mut Sink, snap: &mut Snap) -> Vec<ProfileName> {
    let claude = claude(ctx);
    if claude == Claude::CacheOnly {
        return Vec::new();
    }
    let (ends, unsaved) = known(ctx, &snap.sign_in_logins, &claude);
    log_unsaved(out, unsaved);
    snap.sign_in_ends = ends;
    let before = snap.skips.len();
    leave_out(
        &ctx.settings,
        &snap.sign_in_ends,
        (ctx.now)(),
        &mut snap.candidates,
        &mut snap.skips,
    );
    snap.skips[before..]
        .iter()
        .map(|(n, _)| n.clone())
        .collect()
}

/// Reads the end times of the logins `snap` names, with the rotate state
/// lock released. A held cycle calls this after dropping the lock, then
/// takes a fresh locked snapshot only when a new or changed end was found,
/// to alert from the current file markers. Returns whether that is needed.
/// A cache that cannot be written is logged to `out`.
pub(super) fn read_for_next(ctx: &Ctx, out: &mut Sink, snap: &Snap) -> bool {
    let claude = claude(ctx);
    if claude == Claude::CacheOnly {
        return false;
    }
    let (ends, unsaved) = known(ctx, &snap.sign_in_logins, &claude);
    log_unsaved(out, unsaved);
    ends.iter()
        .any(|(name, end)| snap.sign_in_ends.get(name) != Some(end))
}

/// Moves each candidate with an elapsed end, or within an enabled margin,
/// to `skips`. Zero disables the advance margin, never elapsed-end exclusion.
pub(super) fn leave_out(
    s: &Settings,
    ends: &BTreeMap<String, i64>,
    now: i64,
    candidates: &mut Vec<ProfileName>,
    skips: &mut Vec<(ProfileName, Skip)>,
) {
    candidates.retain(|n| {
        let out = ends
            .get(n.as_str())
            .is_some_and(|e| *e <= now || within_margin(s, *e, now));
        if out {
            skips.push((n.clone(), Skip::SignInEnd));
        }
        !out
    });
}

/// A stay of a live plan login whose end time is within the enabled margin,
/// or (#3879) a threshold swap when `live`, the live reading the decision
/// used, is [`Reading::Failed`], becomes a swap to the top of the threshold
/// ranking. On a failed reading the caller applies the outlook first, so the
/// threshold swap left is one damping would make a stay or a `failed-probe`
/// swap, neither due. A `projected` swap and one on a measured or no-room
/// reading are due (`target_due::due`) and pass, as any other verdict does.
/// Never across organisations. Elapsed ends are included.
///
/// The targets are the eligible plan logins with session room under rule 1
/// of [`session_room`] ([`session_room::with_room`]): a session below
/// `--session-at` and at or below `--session-at` minus `--margin`. Rule 2
/// does not apply, since the live login's session does not make this swap
/// due. Among those, the floor is that for a live login with no room
/// ([`LiveRoom::NoRoom`]): a target may have less room than the live login,
/// since the live login's room ends with its sign-in. With no such target
/// the verdict stays, and the margin ALERT reports the login. The hold does
/// not apply: it stops a move back and forth, and a login within the margin
/// is no target, so the rotator cannot move straight back to it; a hold
/// longer than the margin would otherwise keep the login past its end.
pub(super) fn live_due(
    snap: &Snap,
    i: &OverflowInput<'_>,
    mut v: Verdict,
    live: &Reading,
    measured: &[Measured],
    eligible: &[bool],
) -> Verdict {
    let s = i.settings;
    let failed = *live == Reading::Failed;
    let due = failed
        && matches!(&v.decision, Decision::Swap { reason, .. } if *reason == Reason::Threshold);
    let Some(live) = i.live_name.filter(|_| due || v.decision == Decision::Stay) else {
        return v;
    };
    let on_paid = |n: &ProfileName| i.overflow.iter().any(|e| &e.name == n);
    if !live_ending(snap, s, i.now) || on_paid(live) || snap.platform_live() {
        return v;
    }
    let source = snap.source_org();
    let plan: Vec<Measured> = measured
        .iter()
        .zip(eligible)
        .filter(|(c, ok)| **ok && !on_paid(&c.name))
        .filter(|(c, _)| Affinity::between(source, snap.org_of(&c.name)) != Affinity::Crossing)
        .map(|(c, _)| c.clone())
        .collect();
    let plan = session_room::with_room(s, &plan);
    let floor = target::relief_floor(LiveRoom::NoRoom, s.margin);
    let ranked = super::target_lifetime::ranked(snap, s, &plan, floor, i.now);
    let Some((to, _)) = ranked.first() else {
        return v;
    };
    v.decision = Decision::Swap {
        to: (*to).clone(),
        reason: Reason::SignInEnd,
    };
    v
}

/// Whether the live plan login is within the margin; never recovery proof.
pub(super) fn live_ending(snap: &Snap, s: &Settings, now: i64) -> bool {
    let Some(live) = snap.measured_live() else {
        return false;
    };
    !snap.platform_live()
        && !snap.overflow.iter().any(|e| &e.name == live)
        && snap
            .sign_in_ends
            .get(live.as_str())
            .is_some_and(|e| within_margin(s, *e, now))
}

/// Explain a proactive move that could not find an eligible target.
pub(super) fn no_target(
    snap: &Snap,
    s: &Settings,
    now: i64,
    decision: &Decision,
) -> Option<String> {
    (*decision == Decision::Stay && live_ending(snap, s, now)).then(|| {
        let live = snap
            .measured_live()
            .expect("live_ending requires a live name");
        let end = snap.sign_in_ends[live.as_str()];
        format!(
            "sign-in end: profile {live} end {} is within the enabled margin; no eligible target",
            utc(Some(end))
        )
    })
}

/// Writes each ALERT due for the end times in `snap` and records it in `l`,
/// which the cycle saves under its lock. `snap`'s end times must be read
/// under that lock (a held cycle's, or a full cycle's after step 6): one
/// read with it released may belong to a login file since replaced.
/// Records of profiles no longer in the store are dropped. A record for
/// another end time is replaced, since that is another sign-in. These
/// ALERTs end nothing: the cycle goes on. No more than [`MAX_RECORDS`]
/// records are kept: a login passed over for that reason is named in one
/// log line for the cycle.
pub(super) fn alerts(
    ctx: &Ctx,
    out: &mut Sink,
    l: &mut RotateLedger,
    snap: &Snap,
) -> Result<(), ProfileError> {
    let (s, t) = (&ctx.settings, (ctx.now)());
    // A store that cannot be listed drops nothing, so nothing is written twice.
    if let Ok(names) = ctx.store.list() {
        l.sign_in_end_alerts
            .retain(|k, _| names.iter().any(|n| n == k));
    }
    let mut passed_over: Vec<&str> = Vec::new();
    for (name, &end) in &snap.sign_in_ends {
        let fresh = SignInEndAlert {
            end,
            days: false,
            margin: false,
        };
        let old = l.sign_in_end_alerts.get(name).copied();
        // A ledger with more than MAX_RECORDS records does not load. An ALERT
        // that cannot be recorded would be written again at each cycle, so a
        // login with no record is passed over when there are MAX_RECORDS.
        if old.is_none() && l.sign_in_end_alerts.len() >= MAX_RECORDS {
            passed_over.push(name);
            continue;
        }
        let mut a = old.filter(|a| a.end == end).unwrap_or(fresh);
        let when = utc(Some(end));
        if !a.days && within_days(s, end, t) {
            let days = s.sign_in_end_alert_days;
            out.emit(
                t,
                &format!("ALERT: profile {name} sign-in ends {when} (within {days} days)"),
            );
            a.days = true;
        }
        if !a.margin && within_margin(s, end, t) {
            let line = format!(
                "ALERT: profile {name} sign-in ends {when} (within the sign-in end margin)"
            );
            out.emit(t, &line);
            a.margin = true;
        }
        if a.days || a.margin {
            l.sign_in_end_alerts.insert(name.clone(), a);
        } else {
            l.sign_in_end_alerts.remove(name);
        }
    }
    if !passed_over.is_empty() {
        out.emit(
            t,
            &format!(
                "sign-in end: {MAX_RECORDS} records held; no ALERT for {}",
                passed_over.join(", ")
            ),
        );
    }
    Ok(())
}
