//! What a cycle sees: who is live and who may receive the login, the
//! measurements and the decision.

use super::cycle::Ctx;
use super::decide::target_seen::Seen;
use super::decide::{Decision, Probed, Reading};
use super::identify::{self, Account, CandidateInput, LiveId, LoginKind, Skip};
use super::log::msg;
use super::overflow::Tag;
use super::pin::{self, PinState};
use crate::commands::profile::auto_switch::Unreadable;
use crate::commands::profile::auto_switch::kit::Counter;
use crate::commands::profile::kind;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::{OverflowEntry, PLATFORM_TIER};
use std::collections::BTreeMap;

/// Who is live, who may receive the login, and the rotation pin: compared
/// again under the lock before a swap, so a `profile switch` during the
/// measurement stops it.
#[derive(Debug, Clone, PartialEq)]
pub struct Snap {
    pub live: LiveId,
    pub proto: Option<&'static str>,
    pub account: Option<String>,
    /// Full credential identity, compared with Account::same under the lock.
    pub trusted_live: Option<Account>,
    /// Ledger ownership of an ended live file, proved against its last-swap inode.
    /// This is preservation authority, never a successful identity reading.
    pub ended_owner: Option<Account>,
    /// A fixed, redacted authorization refusal, naming only the profile.
    pub identity_refusal: Option<String>,
    /// Why `trusted_live` is empty: one of "Identity read causes".
    pub identity_cause: Option<&'static str>,
    /// Why each candidate skipped as `no account` or `needs sign-in` had no
    /// trusted reading.
    pub candidate_refusals: Vec<(ProfileName, &'static str)>,
    pub candidates: Vec<ProfileName>,
    pub skips: Vec<(ProfileName, Skip)>,
    pub sees_sessions: bool,
    /// Issue #2820: the processes whose environment the liveness scan could
    /// not read and that it noted, in pid order, for the `unreadable
    /// process` lines. Only logs; the profiles they count for are already
    /// in `skips` as `link not possible` when no link can be made.
    pub unreadable: Vec<Unreadable>,
    /// Issue #3495: the process that made each live profile live, when the
    /// view recorded it. Only logs, from the cycle's first snapshot.
    pub counted: BTreeMap<String, Counter>,
    /// The overflow entries with their tiers, in file order. Part of the
    /// snapshot, so a mark or tier changed during measurement skips the
    /// cycle. The API-key profile (issue #1700) is the entry at
    /// [`PLATFORM_TIER`].
    pub overflow: Vec<OverflowEntry>,
    pub pin: PinState,
    /// Marked API-key profiles that are not used: another comes first by
    /// name.
    pub ignored: Vec<ProfileName>,
    /// API-key profiles that `overflow=` does not mark (issue #1804): never
    /// candidates, never probed, never plan capacity or plan room.
    pub unmarked: Vec<ProfileName>,
    /// The marked API-key profile, when its kind is detected and no
    /// `kind set` confirmed it: its mark may have been made for a credit
    /// account (issue #1804).
    pub detected_mark: Option<ProfileName>,
    /// `~/.claude/.credentials.json` is a readable login without OAuth (API key).
    pub home_no_oauth: bool,
    /// Each candidate's account; step 6 compares the target's (#1721).
    pub candidate_accounts: Vec<(ProfileName, Option<Account>)>,
    /// Issue #2218: the live login is a known profile in the auto-switch
    /// `exclude` list. It is never probed or refreshed, nothing measured is
    /// recorded under its name, and the cycle moves off it.
    pub live_excluded: bool,
    /// Issue #3750: the known sign-in end times of the live login and the
    /// candidates, by profile name, epoch seconds.
    pub sign_in_ends: BTreeMap<String, i64>,
    /// Issue #3750: the logins whose end time is read, and where each login
    /// file is. The snapshot reads only the cache; the cycle reads these
    /// with the lock released (`sign_in_end::read_unlocked`).
    pub(crate) sign_in_logins: Vec<(ProfileName, crate::commands::profile::sign_in_end::Place)>,
    /// Issue #3988: why a move on this host cannot leave a link in a
    /// profile's folder, if it cannot. Only then does a running session
    /// skip a profile, as [`Skip::NoLink`].
    pub link_unavailable: Option<&'static str>,
}

impl Snap {
    /// Credit logins a session runs on, on a host where no link can be made.
    pub fn credit_sessions(&self) -> String {
        self.overflow
            .iter()
            .filter(|e| e.tier != PLATFORM_TIER)
            .filter(|e| {
                self.skips
                    .iter()
                    .any(|(name, why)| name == &e.name && *why == Skip::NoLink)
            })
            .map(|e| e.name.as_str())
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// The API-key profile the tier uses, if any.
    pub fn platform(&self) -> Option<&ProfileName> {
        self.overflow
            .iter()
            .find(|e| e.tier == PLATFORM_TIER)
            .map(|e| &e.name)
    }

    /// The live login is an API-key profile's: `identify::live` names a
    /// profile for a login without OAuth only when it is one.
    pub fn platform_live(&self) -> bool {
        self.home_no_oauth && matches!(&self.live, LiveId::Known(_))
    }

    /// The live API-key profile when it is not the marked one, for example
    /// an unmarked one left live by a release with the implicit tier
    /// (issue #1804). The rules that move work off the API key apply to it;
    /// it is never a target and never counts as a mark.
    pub fn adopted_platform(&self) -> Option<&ProfileName> {
        match &self.live {
            LiveId::Known(n) if self.platform_live() && self.platform() != Some(n) => Some(n),
            _ => None,
        }
    }

    /// The API-key profile shown as `per-token` and left out of the
    /// no-capacity file: the marked one, or an adopted live one.
    pub fn shown_platform(&self) -> Option<&ProfileName> {
        self.adopted_platform().or(self.platform())
    }

    /// Busy or identity-unreadable plan logins remain unknown capacity.
    /// Excluded, login-less, non-OAuth and overflow profiles are not plan room.
    pub fn unmeasured_plan(&self) -> Vec<ProfileName> {
        self.skips
            .iter()
            .filter(|(_, s)| {
                matches!(
                    s,
                    Skip::NoLink | Skip::Leased | Skip::Hosting | Skip::Parked | Skip::NoAccount
                )
            })
            .map(|(n, _)| n)
            .filter(|n| {
                !self.overflow.iter().any(|e| &e.name == *n)
                    && !self.unmarked.contains(n)
                    && !self.ignored.contains(n)
            })
            .cloned()
            .collect()
    }

    /// Issue #2378: plan profiles skipped as `needs sign-in`. Unlike
    /// [`Self::unmeasured_plan`] they are not unknown capacity and hold no
    /// move onto overflow: as with a login that is not signed in (#2271),
    /// they need a person, not another reading.
    pub fn needs_sign_in_plan(&self) -> Vec<ProfileName> {
        self.skips
            .iter()
            .filter(|(_, s)| *s == Skip::NeedsSignIn)
            .map(|(n, _)| n)
            .filter(|n| {
                !self.overflow.iter().any(|e| &e.name == *n)
                    && !self.unmarked.contains(n)
                    && !self.ignored.contains(n)
            })
            .cloned()
            .collect()
    }

    /// Plan profiles skipped as `directory refused` (issue #1698). Unmarked
    /// and unused API-key profiles among them were never plan logins, so
    /// they hold nothing back (issue #1804).
    pub fn refused_plan(&self) -> Vec<ProfileName> {
        identify::refused_dirs(&self.skips)
            .into_iter()
            .filter(|n| !self.unmarked.contains(n) && !self.ignored.contains(n))
            .collect()
    }

    /// The overflow entries the decision uses: [`Self::overflow`], with an
    /// adopted live API-key profile at [`PLATFORM_TIER`] in place of the
    /// marked one. Live, it is never moved to; the entry only lets the exit
    /// rules apply. A marked API-key profile is then not a target either,
    /// since the two share one credential.
    pub fn decision_overflow(&self) -> Vec<OverflowEntry> {
        let Some(adopted) = self.adopted_platform() else {
            return self.overflow.clone();
        };
        self.overflow
            .iter()
            .filter(|e| e.tier != PLATFORM_TIER)
            .cloned()
            .chain(std::iter::once(OverflowEntry::platform(adopted.clone())))
            .collect()
    }
}

#[path = "affinity.rs"]
pub(super) mod affinity;
#[path = "observe_decide.rs"]
mod decided;
pub(super) use decided::decide_with;

/// Step 5 of a cycle: the overflow-aware decision on this cycle's probes,
/// the live profile's and each candidate's, measured from `measured_at`,
/// with nothing substituted. Tests that stub probing call this, so they run
/// the real decision. Issue #3997: with this cycle's limit events (`Ctx::limited`), as
/// the cycle's own measure passes them.
#[cfg(test)]
pub(in crate::commands::profile::rotate) fn decide_measured(
    ctx: &Ctx,
    snap: &Snap,
    probe: Probed,
    probes: Vec<(ProfileName, Probed)>,
    measured_at: i64,
) -> Result<Measurement, crate::commands::profile::ProfileError> {
    let extra = super::decide::target_seen::Extra {
        limited: ctx.limited.clone(),
        ..Default::default()
    };
    decide_with(ctx, snap, probe, probes, measured_at, &extra)
}
#[path = "observe_snapshot.rs"]
mod take;
pub use take::snapshot;
#[path = "live_model_week.rs"]
mod live_model_week;
#[path = "model_evidence.rs"]
pub(super) mod model_evidence;
#[cfg(test)]
#[path = "tests_issue_3670.rs"]
mod tests_issue_3670;
#[cfg(test)]
#[path = "tests_issue_3689.rs"]
mod tests_issue_3689;
#[cfg(test)]
#[path = "tests_issue_3689_overflow.rs"]
mod tests_issue_3689_overflow;
#[cfg(test)]
#[path = "tests_issue_3706_cycle.rs"]
mod tests_issue_3706_cycle;
#[cfg(test)]
#[path = "tests_issue_3728_overflow.rs"]
mod tests_issue_3728_overflow;
#[cfg(test)]
#[path = "tests_issue_3736_cycle.rs"]
mod tests_issue_3736_cycle;
#[cfg(test)]
#[path = "tests_issue_3798_cycle.rs"]
mod tests_issue_3798_cycle;
#[cfg(test)]
#[path = "tests_issue_3994_cycle.rs"]
mod tests_issue_3994_cycle;

pub fn live_name(id: &LiveId) -> Option<&ProfileName> {
    match id {
        LiveId::Known(n) | LiveId::HandChanged(n) | LiveId::HomeUnreadable(n) => Some(n),
        _ => None,
    }
}

/// The ALERT for a live login that cannot be used, if any.
pub fn live_alert(snap: &Snap) -> Option<(&'static str, String)> {
    if let Some(reason) = &snap.identity_refusal {
        let kind = if reason.starts_with(super::swap_expect::ACCOUNT_MISMATCH) {
            "account_mismatch"
        } else if snap
            .identity_cause
            .is_some_and(crate::commands::profile::usage_direct::reason::ended_login)
        {
            "ended-login"
        } else {
            "trusted-identity"
        };
        return Some((kind, format!("ALERT: swap refused: {reason}")));
    }
    if !snap.home_no_oauth
        && snap.trusted_live.is_none()
        && snap.ended_owner.is_none()
        && !matches!(snap.live, LiveId::NoLogin)
    {
        let text = snap.identity_cause.map_or_else(
            || super::login_identity::UNAVAILABLE.to_string(),
            super::login_identity::unavailable_line,
        );
        return Some(("trusted-identity", format!("ALERT: {text}")));
    }
    live_alert_for(&snap.live, snap.home_no_oauth)
}

/// [`live_alert`] for a live login `live`; `home_no_oauth` is
/// [`Snap::home_no_oauth`].
pub fn live_alert_for(live: &LiveId, home_no_oauth: bool) -> Option<(&'static str, String)> {
    match live {
        LiveId::NoLogin => Some(("no-login", msg::NO_LOGIN.to_string())),
        LiveId::HandChanged(n) => Some(("hand-change", msg::hand_change(n))),
        LiveId::HomeUnreadable(n) => Some(("home-unreadable", msg::home_unreadable(n))),
        LiveId::Ambiguous if home_no_oauth => {
            Some(("ambiguous", msg::AMBIGUOUS_PLATFORM.to_string()))
        }
        LiveId::Ambiguous => Some(("ambiguous", msg::AMBIGUOUS.to_string())),
        LiveId::Known(_) | LiveId::Adopt => None,
    }
}

/// The live profile's probe and each candidate's.
pub type Probes = (Probed, Vec<(ProfileName, Probed)>);

/// One cycle's measurements and its decision, after the overflow policy
/// and failed-probe damping. Cloned only by the freshness gate, which keeps
/// the decision that chose a target it may fall back on (`fresh_unconfirmed`).
#[derive(Clone)]
pub struct Measurement {
    pub live: Reading,
    pub others: Vec<(ProfileName, Reading)>,
    pub decision: Decision,
    /// The log line for a damped stay.
    pub note: Option<String>,
    /// Consecutive failed live probes, including this cycle's.
    pub failed: u32,
    /// What the cycle records about overflow.
    pub tag: Option<Tag>,
    /// Issue #3997: the API-key profile when this cycle's reading of it
    /// shows the spend limit, for one log line; nothing is stored.
    pub key_spent: Vec<ProfileName>,
    /// The earliest plan reset, for the `overflow:` log lines.
    pub next_plan_reset: Option<i64>,
    /// Plan logins whose state is unknown this cycle.
    pub unknown_plan: Vec<ProfileName>,
    /// The unknown logins, when only they kept work off the API key.
    pub key_held: Vec<ProfileName>,
    /// The plan logins that keep a usable marked overflow profile unused.
    pub overflow_held: Vec<(
        ProfileName,
        crate::commands::profile::rotate::overflow::Hold,
    )>,
    /// When measuring started, epoch seconds.
    pub measured_at: i64,
    /// The probes decided on, for step 6 to re-decide a swap whose target
    /// left the candidates (#1721); `None` from a stub, which disables that.
    /// `Probed` must never hold a token or an account identifier.
    pub probed: Option<Probes>,
    /// Issue #1870: the freshness gate's `reread:` and `damp:` lines.
    pub fresh_lines: Vec<String>,
    /// Issue #2910: what the cycle saw of each login, its `Extra`, and why an
    /// ALERT decision did not move. `Seen::default()` from a stub.
    pub seen: Seen,
}

// Steps 4 and 5 together, `measure_and_decide`, are in `event_read.rs`
// (issue #2909): an event cycle reads less than an interval cycle.

/// Why the live API-key profile of `snap` has no room this cycle, for the
/// ALERT that stays on it: the kind of this cycle's limit event on it
/// (`Extra::limited`), else the spend limit its reading shows.
pub fn platform_reason(snap: &Snap, extra: &super::decide::target_seen::Extra) -> String {
    let event = snap.platform().and_then(|p| extra.limited.get(p)).copied();
    let kind = event.unwrap_or(super::spend_blocks::SPEND_LIMIT);
    super::spend_blocks::kind_label(kind).to_string()
}
