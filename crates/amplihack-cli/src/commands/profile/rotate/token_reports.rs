//! Missing OAuth token reports retained across watch cycles.

use super::alert::Severity;
use super::cycle::Ctx;
use super::log::Sink;
use super::observe::{Snap, live_name};
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_direct::reason;
use std::collections::BTreeSet;

/// The live alert was already emitted through transition reporting.
pub(super) const LIVE_MISSING: &str = "missing-token";

pub(super) fn live_missing(snap: &Snap) -> bool {
    snap.identity_refusal.is_none()
        && !snap.home_no_oauth
        && snap.identity_cause == Some(reason::NO_TOKEN)
        && live_name(&snap.live).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    Missing,
    Present,
}

/// A transition, rendered by the same path that behaviour tests observe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Record {
    pub profile: ProfileName,
    pub state: State,
}

impl Record {
    pub fn severity(&self) -> Severity {
        match self.state {
            State::Missing => Severity::Alert,
            State::Present => Severity::Note,
        }
    }

    fn line(&self) -> String {
        match self.severity() {
            Severity::Alert => format!(
                "ALERT: trusted login identity unavailable for profile {}: {}",
                self.profile,
                reason::NO_TOKEN
            ),
            Severity::Note => format!("note: OAuth token present for profile {}", self.profile),
        }
    }
}

#[derive(Default)]
pub(super) struct Reports {
    missing: BTreeSet<ProfileName>,
    #[cfg(test)]
    pub records: Vec<Record>,
}

impl Reports {
    fn observe(
        &mut self,
        profile: &ProfileName,
        presence: Result<(), &'static str>,
    ) -> Option<Record> {
        let state = match presence {
            Err(reason::NO_TOKEN) if self.missing.insert(profile.clone()) => State::Missing,
            Ok(()) if self.missing.remove(profile) => State::Present,
            _ => return None,
        };
        let record = Record {
            profile: profile.clone(),
            state,
        };
        #[cfg(test)]
        self.records.push(record.clone());
        Some(record)
    }
}

/// Report missing live and candidate tokens once. Check recovery locally even if a
/// profile is no longer a candidate. An unreadable or absent file, or an
/// absent profile, cannot establish recovery.
pub(super) fn report(ctx: &mut Ctx, out: &mut Sink, snap: &Snap) {
    // Local-only excluded logins may have valid identity evidence without a
    // token. Observe presence without turning it into an authorization gate.
    if snap.identity_refusal.is_none()
        && !snap.home_no_oauth
        && let Some(profile) = live_name(&snap.live)
        && let Some(record) = ctx.token_reports.observe(
            profile,
            super::login_identity::trusted_token_present(&ctx.home.join(".claude")),
        )
    {
        out.emit(now(), &record.line());
    }
    for (profile, cause) in &snap.candidate_refusals {
        if *cause == reason::NO_TOKEN
            && let Some(record) = ctx.token_reports.observe(profile, Err(reason::NO_TOKEN))
        {
            out.emit(now(), &record.line());
        }
    }
    let missing: Vec<_> = ctx.token_reports.missing.iter().cloned().collect();
    for profile in missing {
        if snap
            .candidate_refusals
            .contains(&(profile.clone(), reason::NO_TOKEN))
        {
            continue;
        }
        let dir = if live_name(&snap.live) == Some(&profile) {
            Some(ctx.home.join(".claude"))
        } else {
            ctx.store.verify_profile_dir(&profile).ok()
        };
        // Use the reader's file trust checks, without network work or
        // requiring a successful identity request to observe token presence.
        if let Some(dir) = dir
            && let Some(record) = ctx
                .token_reports
                .observe(&profile, super::login_identity::trusted_token_present(&dir))
        {
            out.emit(now(), &record.line());
        }
    }
}

#[cfg(test)]
#[path = "tests_token_reports.rs"]
mod tests;
