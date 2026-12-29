//! The rotator's reading of one probe: the `Probed` value, the fixed
//! warning lines it writes to the daemon's `rotate.err`, and (issue #2910)
//! the label of a probe that said nothing about its login's room.

use super::super::decide::{ModelAccount, Probed, Reading};
use crate::commands::profile::usage_cmd::{self, ErrorReason, Probe};
use crate::commands::profile::usage_direct::reason::{self, Reason};
use crate::commands::profile::usage_parse::UsageState;
use crate::commands::profile::usage_source::{self, Source};
use std::collections::BTreeSet;
use std::io::Write;
use std::sync::{Mutex, PoisonError};

/// Issue #3486: the logins of this process's open runs of HTTP 429 with no
/// retry deadline.
static NO_DEADLINE: Mutex<NoDeadline> = Mutex::new(NoDeadline(BTreeSet::new()));

/// Issue #3778: why a credit login's probe failed, in the rotate log.
#[path = "credit_probe_why.rs"]
pub(in crate::commands::profile::rotate) mod credit_why;

/// The reading for `p`. A failed or timed-out probe counts as "swap needed",
/// so its cause goes to stderr (the daemon's `rotate.err`); the text is fixed
/// and never Claude's output. Both read `Failed`: never a plan or API-key
/// target and never exhausted, and probed again next cycle. A credit login
/// that reads `Failed` stays a target, and its entry call decides (#3778). Both are also unknown, which
/// holds a move onto overflow. A profile with no login (issue #2271) is not:
/// see [`reading_to`]. A profile directory refused just before the
/// spawn is no exception (issue #1698): that login may have capacity. From
/// the next cycle the profile is skipped as `directory refused` before any
/// probe, and that skip holds the move until the directory is fixed.
pub(in crate::commands::profile::rotate) fn reading(who: &str, p: &Probe) -> Probed {
    let mut err = std::io::stderr();
    let probed = reading_to(who, p, &mut err);
    let starts = NO_DEADLINE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .starts_run(who, p);
    if starts {
        writeln!(err, "{}", no_deadline_warning(who)).expect("failed printing to stderr");
    }
    probed
}

/// Issue #3486: the line for the first HTTP 429 with no retry deadline in a
/// run of them, so that it can be told from a 429 with one.
fn no_deadline_warning(who: &str) -> String {
    format!(
        "warning: rotate: probe of {who}: {} (no retry deadline)",
        reason::HTTP_429
    )
}

/// Issue #3486: the logins whose direct read was declined with HTTP 429 and
/// no usable retry deadline, since the last direct read of each that
/// succeeded or was declined with a deadline. A login is named as the
/// warning lines name it. Nothing here waits or expires.
#[derive(Debug, Default)]
pub(in crate::commands::profile::rotate) struct NoDeadline(BTreeSet<String>);

impl NoDeadline {
    /// Whether `p`, a probe of `who`, starts a run of 429s with no retry
    /// deadline: the line is written once, at the start. A direct read that
    /// succeeds, or a 429 with a deadline, ends the run. Any other probe (a
    /// passive reading, a read still running, a transport error, a timeout)
    /// leaves it as it is. A 429 whose `claude` fallback then read the login
    /// still counts: the direct read was declined.
    pub(in crate::commands::profile::rotate) fn starts_run(
        &mut self,
        who: &str,
        p: &Probe,
    ) -> bool {
        let http_429 = p.direct_failure == Some(reason::HTTP_429)
            || p.error == Some(ErrorReason::Direct(reason::HTTP_429));
        if p.retry_until_ms.is_some() {
            self.0.remove(who);
        } else if http_429 {
            return self.0.insert(who.to_string());
        } else if p.source == Some(Source::Direct) && p.error.is_none() {
            self.0.remove(who);
        }
        false
    }
}

/// [`reading`] with its warnings written to `err`; a failed write panics, as
/// `eprintln!` does. A profile with no login (`NotSignedIn`, issue #2271)
/// reads what the old `claude` fallback read, a known `not_logged_in`:
/// `Failed`, so no plan login or API key is chosen on it, but not unknown, so
/// it does not hold the move onto overflow. A credit login that reads
/// `Failed` stays an overflow target, and its entry call decides (#3778). It
/// writes no warning.
pub(super) fn reading_to(who: &str, p: &Probe, err: &mut dyn Write) -> Probed {
    const ERR: &str = "failed printing to stderr";
    // SR-10: logged whether or not the row fell back to `claude`.
    if p.direct_failure.is_some_and(usage_source::not_saved) {
        writeln!(err, "{}", usage_cmd::not_saved_warning(who)).expect(ERR);
    }
    if matches!(p.error, Some(ErrorReason::NotSignedIn(_))) {
        return Probed::from_report(&p.report);
    }
    if p.error.is_some() || p.report.state == UsageState::Error {
        let why = failure_why(p).unwrap_or_default();
        writeln!(err, "warning: rotate: probe of {who} failed: {why}").expect(ERR);
        return Probed::failed();
    }
    if p.report.state == UsageState::Timeout {
        if let Some(why) = p.direct_failure {
            writeln!(
                err,
                "warning: rotate: probe of {who} timed out after direct read: {why}"
            )
            .expect(ERR);
        } else {
            writeln!(err, "warning: rotate: probe of {who} timed out").expect(ERR);
        }
    }
    let mut probe = Probed::from_report(&p.report);
    probe.text = p.source == Some(Source::Fallback);
    if !probe.windows.week_models.is_empty() {
        probe.windows.model_account = Some(
            p.model_login
                .map_or(ModelAccount::Unverified, ModelAccount::Verified),
        );
    }
    probe
}

/// Why the probe `p` read nothing, as the warning lines of [`reading_to`]
/// give it: the direct read's reason, else the probe's error, else that the
/// read timed out. Fixed text, never Claude's output or the server's
/// answer. `None` for a probe that read its login (issue #3778).
pub(in crate::commands::profile::rotate) fn failure_why(p: &Probe) -> Option<String> {
    if let Some(e @ ErrorReason::NotSignedIn(_)) = p.error {
        return Some(e.to_string());
    }
    if p.error.is_some() || p.report.state == UsageState::Error {
        let why = p.direct_failure.map(ErrorReason::Direct).or(p.error);
        return Some(why.map_or_else(|| "unreadable /usage output".to_string(), |e| e.to_string()));
    }
    (p.report.state == UsageState::Timeout).then(|| match p.direct_failure {
        Some(why) => format!("timed out after direct read: {why}"),
        None => "timed out".to_string(),
    })
}

/// Issue #2910 (F7): why a probe said nothing about its login's room. Such a
/// login is *unknown*, never exhausted, so the rotator may use its last good
/// reading. The declaration order is the order the no-target line prints the
/// labels in (D9). Each label is fixed text, never a server's or a
/// credentials file's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProbeLabel {
    /// The usage endpoint answered HTTP 429.
    Http429,
    /// The request failed in transport.
    Transport,
    /// The login's trusted identity could not be read, so it was not probed.
    IdentityUnavailable,
    /// The read ran out of time.
    Timeout,
    /// The read had not finished when the cycle stopped waiting for it.
    StillRunning,
    /// Another failure of the probe itself that says nothing about the
    /// login: a server error, an unreadable answer, `claude` not starting.
    ProbeError,
    RetryBusy,
    RetryNotSaved,
    /// Issue #3728: the direct read was declined under the retry deadline
    /// the server set for this login's token in an earlier read, which has
    /// not passed, so no request was sent. Unlike [`Self::Http429`] it says
    /// nothing new about the usage endpoint's load.
    RetryHeld,
    /// Issue #3728: a watch cycle's walk of the candidates ended before it
    /// reached the login. Issue #3962: the live login's read answered HTTP 429
    /// and it stays.
    NotReadRefused,
    /// Issue #3728: as [`Self::NotReadRefused`], after the cycle's deadline
    /// for its reads passed.
    NotReadDeadline,
    /// Issue #3728: as [`Self::NotReadRefused`], after a stop request.
    NotReadStop,
}

impl ProbeLabel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Http429 => "HTTP 429",
            Self::Transport => "transport",
            Self::IdentityUnavailable => "identity unavailable",
            Self::Timeout => "timeout",
            Self::StillRunning => "still running",
            Self::ProbeError => "probe error",
            Self::RetryBusy => "usage retry lock busy",
            Self::RetryNotSaved => "HTTP 429 (usage retry deadline not saved)",
            Self::RetryHeld => "HTTP 429 (usage retry deadline not passed)",
            Self::NotReadRefused => "not read after HTTP 429",
            Self::NotReadDeadline => "not read by the cycle's deadline",
            Self::NotReadStop => "not read after a stop request",
        }
    }
}

/// The label of a direct read's failure reason (issue #2910, S2). A reason
/// about the login's account (an expired or refused token, a refresh that
/// failed, no credentials, a plain 4xx, credits billing) gives `None`, so
/// such a login is never chosen on an old reading. So does a text that is
/// not a [`Reason`]: the table fails closed.
///
/// The `match` names every [`Reason`] and has no wildcard, so a reason added
/// to `usage_direct::reason` does not compile until it is classified here.
fn direct_label(why: &str) -> Option<ProbeLabel> {
    match Reason::parse(why)? {
        Reason::Http429 => Some(ProbeLabel::Http429),
        Reason::RetryBusy => Some(ProbeLabel::RetryBusy),
        Reason::RetryNotSaved => Some(ProbeLabel::RetryNotSaved),
        Reason::Transport => Some(ProbeLabel::Transport),
        Reason::Timeout => Some(ProbeLabel::Timeout),
        Reason::Http3xx
        | Reason::Http5xx
        | Reason::Unparseable
        | Reason::RefreshBusy
        | Reason::RetryState => Some(ProbeLabel::ProbeError),
        Reason::NoFile
        | Reason::Refused
        | Reason::NoToken
        | Reason::SignInEnded
        | Reason::Expired
        | Reason::CreditsOn
        | Reason::RefreshRefused
        | Reason::RefreshFailed
        | Reason::RefreshRejected
        | Reason::RefreshUnauthorized
        | Reason::RefreshNotSaved
        | Reason::NoRefreshToken
        | Reason::UnreadableCreds
        | Reason::Http401
        | Reason::Http403
        | Reason::Http4xx => None,
    }
}

/// Issue #4155: keep a live fallback's 429 until its figures have been
/// compared with the last accepted point. Only a measured text answer can
/// carry this provisional label. Failed probes keep their ordinary label.
pub(in crate::commands::profile::rotate) fn gathered_label(
    p: &Probe,
    read: &Probed,
) -> Option<ProbeLabel> {
    if p.fallback_after_429() && matches!(read.aggregate_reading(), Reading::Measured { .. }) {
        return Some(ProbeLabel::Http429);
    }
    label_of(p)
}

/// The label of a failed probe; `None` for a probe that read its login, for
/// a login that is not signed in, excluded or whose directory was refused,
/// and for a failure that says something about the login's account (issue
/// #2910, F7, S2).
///
/// A failed fallback keeps the direct read's cause. A cause about the
/// account gives no label. A fallback timeout gives the timeout label when
/// the direct cause is labelable and the endpoint did not answer HTTP 429.
/// Without a direct cause, a failure to start, read or wait for `claude`
/// gives the probe-error label, and a timeout gives the timeout label.
///
/// Issue #3728: an HTTP 429 the reader gave under the login's own saved
/// retry deadline, with no request sent, is [`ProbeLabel::RetryHeld`]. The
/// `profile usage` table keeps `HTTP 429` for it ([`label_for`]).
pub fn label_of(p: &Probe) -> Option<ProbeLabel> {
    let label = label_for(p.report.state, p.error, p.direct_failure);
    if p.retry_held && label == Some(ProbeLabel::Http429) {
        return Some(ProbeLabel::RetryHeld);
    }
    label
}

pub fn label_for(
    state: UsageState,
    error: Option<ErrorReason>,
    direct_failure: Option<&'static str>,
) -> Option<ProbeLabel> {
    let read = !matches!(state, UsageState::Error | UsageState::Timeout);
    if read && error.is_none() {
        return None;
    }
    if let Some(why) = direct_failure {
        let cause = direct_label(why)?;
        let timed_out = error.is_none() && state == UsageState::Timeout;
        return Some(if timed_out && cause != ProbeLabel::Http429 {
            ProbeLabel::Timeout
        } else {
            cause
        });
    }
    match error {
        Some(ErrorReason::Direct(why)) => direct_label(why),
        Some(
            ErrorReason::StartFailed
            | ErrorReason::ReadFailed
            | ErrorReason::WaitFailed
            | ErrorReason::NoClaude,
        ) => Some(ProbeLabel::ProbeError),
        Some(
            ErrorReason::NotSignedIn(_)
            | ErrorReason::Excluded
            | ErrorReason::NotRefreshed(_)
            | ErrorReason::ProfileRefused,
        ) => None,
        None if state == UsageState::Timeout => Some(ProbeLabel::Timeout),
        None => None,
    }
}

#[cfg(test)]
#[path = "tests_issue_2910_label.rs"]
mod tests_issue_2910_label;
