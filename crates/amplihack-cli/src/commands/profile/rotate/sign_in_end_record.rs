//! Issue #3750: the ledger's records of the sign-in end ALERTs written
//! (`sign_in_end_alerts`), and how a ledger with records it cannot use
//! loads: those are dropped and logged, never refusing the ledger, as
//! `model_limits` and `login_files` are.

use super::cycle::Ctx;
use super::ledger::MAX_BLOCKS;
use super::log::Sink;
use crate::commands::profile::name::ProfileName;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;

/// What the ledger records of the ALERTs written for one login's end time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInEndAlert {
    /// The end time the ALERTs were written for, epoch seconds.
    pub end: i64,
    /// The ALERT for the alert days was written.
    pub days: bool,
    /// The ALERT for the margin was written.
    pub margin: bool,
    /// Issue #3790: the line that the end has passed and the login still
    /// answers was written. Absent in a ledger written before this field.
    #[serde(default)]
    pub passed: bool,
}

/// The ledger's records, split into those kept and the names of those
/// dropped: an entry is dropped when its name is no profile name, when it
/// is no record, or when [`MAX_BLOCKS`] records are already kept.
fn sort(stored: Map<String, Value>) -> (BTreeMap<String, SignInEndAlert>, Vec<String>) {
    let mut kept = BTreeMap::new();
    let mut dropped = Vec::new();
    for (name, entry) in stored {
        let usable = ProfileName::parse(&name).is_ok() && kept.len() < MAX_BLOCKS;
        match serde_json::from_value::<SignInEndAlert>(entry)
            .ok()
            .filter(|_| usable)
        {
            Some(rec) => {
                kept.insert(name, rec);
            }
            None => dropped.push(name),
        }
    }
    (kept, dropped)
}

/// Loads the ledger's records, dropping the entries [`sort`] cannot use, as
/// `model_limits` and `login_files` do: the worst a lost record causes is
/// one ALERT written again, so a damaged entry never makes the rotate
/// ledger unreadable. [`log_dropped`] logs what was dropped.
pub(super) fn lenient<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<BTreeMap<String, SignInEndAlert>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Object(stored) => sort(stored).0,
        _ => BTreeMap::new(),
    })
}

/// Logs one line for the entries [`lenient`] drops from the ledger file as
/// it is now, read from the file itself; nothing when none are. A name that
/// is no valid profile name is counted, never shown. The prelude calls it
/// under the lock before anything saves the ledger, so the next save drops
/// them and the line is written once.
pub(super) fn log_dropped(ctx: &Ctx, out: &mut Sink) {
    let Some(doc) = ctx
        .rs
        .read(&ctx.rs.ledger, "rotate ledger")
        .ok()
        .flatten()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
    else {
        return;
    };
    let dropped = match doc.get("sign_in_end_alerts") {
        None => return,
        Some(Value::Object(stored)) => sort(stored.clone()).1,
        Some(_) => vec![String::new()],
    };
    if dropped.is_empty() {
        return;
    }
    let (shown, hidden): (Vec<&String>, Vec<&String>) =
        dropped.iter().partition(|n| ProfileName::parse(n).is_ok());
    let mut list: Vec<String> = shown.into_iter().cloned().collect();
    if !hidden.is_empty() {
        list.push(format!("{} without a valid profile name", hidden.len()));
    }
    out.emit(
        (ctx.now)(),
        &format!(
            "skip: sign-in end ALERT record: dropped {} entries it cannot use ({}); the rest \
             of the rotate ledger is kept",
            dropped.len(),
            list.join(", ")
        ),
    );
}
