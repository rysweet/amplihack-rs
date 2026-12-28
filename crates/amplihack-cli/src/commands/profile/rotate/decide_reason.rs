//! Why a swap is made: the reason each swap line and record carries (moved
//! from `decide.rs` for the line budget, issue #3867).

use super::super::settings::Settings;
use super::target::swap_reason;
use super::{Decision, Measured};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    Threshold,
    Upgrade,
    /// A threshold swap made after repeated failed live probes; see `damp`.
    FailedProbe,
    /// A move onto a credit-backed overflow profile; see `overflow`.
    OverflowIn,
    /// A move off an overflow profile onto a plan login with capacity.
    OverflowOut,
    /// Issue #2910 (D15): a relief move onto a plan login that has room but
    /// is at or above `--session-at` or `--week-at`; see `target::swap_reason`.
    PlanRoom,
    /// Issue #2211: a threshold swap decided on the live login's projected
    /// session use, or on a failed or stale reading near the threshold; see
    /// `fresh::live` (`live_fresh.rs`).
    Projected,
    /// Issue #3750: the live login's sign-in end time is within
    /// `--sign-in-end-margin`; see `sign_in_end::live_due`.
    SignInEnd,
    /// Issue #3867: no plan login has room, so the host moves onto the
    /// profile named by `--credit-fallback`; see `credit_fallback_hook`.
    CreditFallback,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Threshold => "threshold",
            Self::Upgrade => "upgrade",
            Self::FailedProbe => "failed-probe",
            Self::OverflowIn => "overflow-in",
            Self::OverflowOut => "overflow-out",
            Self::PlanRoom => "plan-room",
            Self::Projected => "projected",
            Self::SignInEnd => "sign-in-end",
            Self::CreditFallback => "credit-fallback",
        }
    }
    /// Issue #4151: off a live login with a limit event, the event is the
    /// reason a swap line prints, in place of one that says why the login was
    /// left by its figures. `line` ends with this reason. Only the text
    /// changes: what is due, confirmed or damped does not.
    pub fn name_limit_event(self, line: &mut String) {
        use Reason::{FailedProbe, PlanRoom, Projected, Threshold};
        if matches!(self, Threshold | PlanRoom | Projected | FailedProbe) {
            line.truncate(line.len() - self.as_str().len());
            line.push_str("limit-event");
        }
    }
    /// Issue #3181: a swap the live login needs, because it is at or near
    /// its limit or its reading near the threshold cannot be trusted. Such a
    /// swap is not rejected for the identity read budget. Issue #3514: nor is
    /// an overflow move: a limited overflow login cannot spend, and staying on
    /// credit when a plan login has room spends credit for nothing. Issue
    /// #3867: nor is a move onto the credit fallback, which is made only when
    /// the live login has no room and no plan login has room either.
    pub fn live_needs_it(self) -> bool {
        match self {
            Self::Threshold | Self::FailedProbe | Self::Projected | Self::SignInEnd => true,
            Self::OverflowIn | Self::OverflowOut | Self::CreditFallback => true,
            Self::Upgrade | Self::PlanRoom => false,
        }
    }
}

/// D15: a relief move onto a login past a threshold is a plan-room swap.
/// `decision` with a `threshold` swap's reason taken from its target's
/// reading in `measured` ([`swap_reason`]); any other decision as it is.
pub fn relief_reason(s: &Settings, decision: Decision, measured: &[Measured]) -> Decision {
    match decision {
        Decision::Swap {
            to,
            reason: Reason::Threshold,
        } => {
            let reason = measured
                .iter()
                .find(|c| c.name == to)
                .map_or(Reason::Threshold, |c| swap_reason(s, &c.reading));
            Decision::Swap { to, reason }
        }
        d => d,
    }
}
