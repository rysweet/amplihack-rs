//! The `reject:` lines of target choice (issue #2910, D11; issue #3997: also
//! one for each plan login with a limit event this cycle). Re-exported from
//! `target_msg`.

use super::super::Decision;
use super::super::target::Unfit;
use super::super::target_confirm::Why;
use super::super::target_seen::Seen;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::spend_blocks::kind_label;

/// `reject: <name> <reason>` (D11).
pub fn reject(who: &ProfileName, why: &Why, week_max: u8) -> String {
    let reason = match why {
        Why::ModelWeek(at) => format!("model week at or above {at}% on a fresh reading"),
        Why::Unfit(Unfit::Full) => "no room on a fresh reading".to_string(),
        Why::Unfit(Unfit::AboveCeiling) => {
            format!("week above ceiling {week_max}% on a fresh reading")
        }
        Why::Unfit(Unfit::SpendLimit) => "spend limit on a fresh reading".to_string(),
        Why::Unfit(Unfit::NoReading) => "no usable reading".to_string(),
        Why::Unknown(label) => format!("reading unknown ({})", label.as_str()),
        Why::OlderText => "text reading older than one already held".to_string(),
        Why::Older(secs) => format!("reading {secs}s older than one already held"),
    };
    format!("reject: {who} {reason}")
}

/// Issue #3997: `reject: <name> hit its <limit> this cycle` for each plan
/// login with a limit event this cycle (`Extra::limited`), in name order,
/// when `decision` looked for a target (a swap or an ALERT). A stay looked
/// for none and writes none.
pub fn limited(seen: &Seen, decision: &Decision) -> Vec<String> {
    if *decision == Decision::Stay {
        return Vec::new();
    }
    (seen.extra.limited.iter())
        .filter(|(name, _)| seen.logins.contains_key(*name))
        .map(|(name, kind)| format!("reject: {name} hit its {} this cycle", kind_label(kind)))
        .collect()
}
