//! What the credit fallback hook gives the cycle, and how its line follows a
//! decision that later rules changed (issue #3867, `credit_fallback_hook.rs`).

use super::super::super::decide::Decision;
use super::super::Settings;
use crate::commands::profile::name::ProfileName;

/// What [`apply`](super::apply) gives the cycle.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Outcome {
    /// The fallback's line, written to the log whatever the decision.
    /// `None` only when no fallback is set.
    pub line: Option<String>,
    /// The host is on the fallback for want of plan room once the cycle's
    /// move is made, or it stays there: its room is [`credit_room`](super::credit_room).
    pub on_credit: bool,
    /// The decision as [`apply`](super::apply) left it, which the line and `on_credit`
    /// describe; `None` when no fallback is set.
    pub decided: Option<Decision>,
    /// Issue #3987: the fallback, when the move onto it is kept out only by
    /// a session running in its folder. `credit_pointer::pointable` may then
    /// point new launches at it, with no login file moved.
    pub pointer: Option<ProfileName>,
    /// Issue #4034: another plan login had room, so the fallback was no
    /// target of the cycle ([`Ahead`](super::Ahead)).
    pub held_back: bool,
}

impl Outcome {
    /// The outcome for the decision `now` the cycle ends with, after
    /// damping, the live re-read, the entry calls and revalidation. Unchanged
    /// when `now` is the decision [`apply`](super::apply) left, or the same move under
    /// another reason; otherwise the line says what the cycle does instead,
    /// and the host is not on credits: a move onto the fallback that ends as
    /// a stay is a stay on the live login. Issue #4034: a cycle that ends on
    /// a move to the fallback never says that it is not taken.
    pub fn settle(&self, s: &Settings, live: Option<&ProfileName>, now: &Decision) -> Outcome {
        let (Some(name), Some(decided)) = (s.credit_fallback.name(), &self.decided) else {
            return self.clone();
        };
        let same_move = target(now).is_some() && target(decided) == target(now);
        if same_move || decided == now {
            return Outcome {
                decided: Some(now.clone()),
                ..self.clone()
            };
        }
        let why = match now {
            Decision::Swap { to, .. } => format!("the cycle moves to {to}"),
            Decision::Stay => "the cycle stays on the live login".to_string(),
            Decision::Alert => "the cycle ends in an ALERT".to_string(),
        };
        let line = if live.is_some_and(|n| s.credit_fallback.is(n)) {
            format!("on credit fallback {name}, not on credits: {why}")
        } else if target(now).is_some_and(|n| s.credit_fallback.is(n)) {
            format!("credit fallback {name} taken: {why}")
        } else {
            format!("credit fallback {name} not taken: {why}")
        };
        Outcome {
            line: Some(line),
            on_credit: false,
            decided: Some(now.clone()),
            pointer: None,
            held_back: self.held_back,
        }
    }
}

/// The login a decision moves to.
fn target(d: &Decision) -> Option<&ProfileName> {
    match d {
        Decision::Swap { to, .. } => Some(to),
        Decision::Stay | Decision::Alert => None,
    }
}
