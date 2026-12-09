//! Issue #3728, point 4: why the cycle did not measure each plan login it
//! counts as not measured. The reason goes on the lines that already name
//! such a login (`overflow:` and `per-token`), so it is written once in a
//! cycle that names the login and adds no line of its own.
//!
//! The reasons, first that applies:
//!
//! - the login was skipped as a candidate: `session running`, `leased`,
//!   `hosting`, `parked`, `no account` or `directory refused`. A `session
//!   running` login is named with the process that holds it, when the
//!   liveness scan recorded one (issue #3495). The rotator's own test call
//!   and usage reads carry the probe marker, which the scan skips (issue
//!   #3601), so they never make a login `session running`;
//! - its stated reset has passed and no read of it after the reset
//!   succeeded in the cycle (`reset passed, not read again`);
//! - its read said nothing: the read's label, such as `HTTP 429`, and the
//!   answer of the cycle's test call on it, when one was made;
//! - else `no reading`.

use super::super::decide::target_seen::Seen;
use super::super::identify::Skip;
use super::super::log::msg::{Unmeasured, held_by};
use super::super::observe::Snap;
use crate::commands::profile::name::ProfileName;

/// `names` with why each was not measured.
pub fn unmeasured(snap: &Snap, seen: &Seen, names: &[ProfileName]) -> Vec<Unmeasured> {
    names
        .iter()
        .map(|name| Unmeasured {
            name: name.clone(),
            why: Some(why(snap, seen, name)),
        })
        .collect()
}

fn why(snap: &Snap, seen: &Seen, name: &ProfileName) -> String {
    if let Some((_, skip)) = snap.skips.iter().find(|(n, _)| n == name) {
        let holder = snap.counted.get(name.as_str());
        return match holder {
            Some(c) if *skip == Skip::SessionRunning => format!("session running {}", held_by(c)),
            _ => skip.as_str().to_string(),
        };
    }
    if seen.passed.contains(name) {
        return "reset passed, not read again".to_string();
    }
    let label = seen.extra.labels.get(name).map(|l| l.as_str());
    let call = seen.extra.tested.get(name).map(|accepted| match accepted {
        true => "test call accepted",
        false => "test call not accepted",
    });
    match (label, call) {
        (Some(l), Some(c)) => format!("{l}, {c}"),
        (Some(l), None) => l.to_string(),
        (None, Some(c)) => format!("no reading, {c}"),
        (None, None) => "no reading".to_string(),
    }
}

#[cfg(test)]
#[path = "tests_issue_3728_why.rs"]
mod tests;
