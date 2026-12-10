//! The `reject:` lines of target choice (issue #2910, D11; issue #3105: also
//! one for each plan login with a standing block) and the suffix of a swap
//! made without a fresh reading of its target (issue #2820). Re-exported
//! from `target_msg`.

use super::super::Decision;
use super::super::target::Unfit;
use super::super::target_confirm::{Unconfirmed, Why};
use super::super::target_seen::Seen;
use super::utc_minute;
use crate::commands::profile::name::ProfileName;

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
        Why::Unfit(Unfit::Blocked { until, kind }) => {
            format!("blocked until {} ({kind})", utc_minute(*until))
        }
        Why::Unknown(label) => format!("reading unknown ({})", label.as_str()),
        Why::Older(secs) => format!("reading {secs}s older than one already held"),
    };
    format!("reject: {who} {reason}")
}

/// Issue #2820: the suffix of a swap made without a fresh reading of its
/// target on a due swap (issue #3691): the probe's label or the limit that
/// left it unread, and the age of the reading the decision used.
pub fn unconfirmed(why: impl Into<Unconfirmed>) -> String {
    format!(" unconfirmed ({})", why.into().text())
}

/// Issue #3105: `reject: <name> blocked until <minute> (<kind>)` for each
/// plan login with a standing block, in name order, when `decision` looked
/// for a target (a swap or an ALERT). A stay looked for none and writes none.
pub fn blocked(seen: &Seen, decision: &Decision) -> Vec<String> {
    if *decision == Decision::Stay {
        return Vec::new();
    }
    seen.logins
        .iter()
        .filter_map(|(name, st)| {
            let (until, kind) = st.block?;
            let why = Why::Unfit(Unfit::Blocked { until, kind });
            Some(reject(name, &why, seen.week_max))
        })
        .collect()
}
