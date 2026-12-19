//! Issue #3994: the record a step's block that states a model leaves when a
//! reading ends it, its bounds, and the ledger's compatibility with older
//! readers. Wired from `block_model.rs`. Logins are generic names.

use super::super::super::ledger::{RotateLedger, RotateState};
use super::super::{SESSION_LIMIT, SPEND_LIMIT, WEEK_LIMIT};
use super::*;
use std::collections::BTreeMap;

const DAY: i64 = 86_400;
const T0: i64 = 1_800_000_000;

/// A step's week block on a plan login, written at `at`, ending at `until`,
/// stating `model`.
fn block(at: i64, until: i64, model: Option<&str>) -> OverflowBlock {
    OverflowBlock {
        kind: Some(WEEK_LIMIT.to_string()),
        model: model.map(str::to_string),
        ..OverflowBlock::spend_limit_until(at, until)
    }
}

fn login(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

#[test]
fn the_record_has_the_blocks_own_at_and_end_and_is_stated() {
    let b = block(T0, T0 + 3 * DAY, Some("Fable"));
    let (model, rec) = record(&b, T0 + 60).expect("a record");
    assert_eq!(model, LimitModel::Fable);
    assert_eq!(rec.at, T0);
    assert_eq!(rec.until, T0 + 3 * DAY);
    assert!(rec.stated);
    assert!(!rec.credit);
}

#[test]
fn the_record_never_outlives_the_block() {
    // A session block's end is already held to five hours, a week block's
    // to seven days (`step_bounds::bounded`); whatever the end, the record
    // takes it and no later one.
    for (kind, span) in [
        (SESSION_LIMIT, 5 * 3_600),
        (WEEK_LIMIT, 7 * DAY),
        (WEEK_LIMIT, 60),
    ] {
        let mut b = block(T0, T0 + span, Some("Opus"));
        b.kind = Some(kind.to_string());
        for t in [T0 + 1, T0 + span / 2, T0 + span - 1] {
            let (_, rec) = record(&b, t).expect("a record before the end");
            assert!(rec.until <= b.until, "{kind} {span} {t}");
            assert_eq!(rec.until, b.until);
        }
    }
}

#[test]
fn no_record_once_the_blocks_end_has_passed() {
    let b = block(T0, T0 + DAY, Some("Fable"));
    assert!(record(&b, T0 + DAY).is_none());
    assert!(record(&b, T0 + 2 * DAY).is_none());
}

#[test]
fn no_record_for_a_block_with_no_model_or_a_noun_this_binary_does_not_know() {
    assert!(record(&block(T0, T0 + DAY, None), T0 + 1).is_none());
    assert!(record(&block(T0, T0 + DAY, Some("Haiku")), T0 + 1).is_none());
    assert!(record(&block(T0, T0 + DAY, Some("")), T0 + 1).is_none());
}

#[test]
fn no_record_that_the_records_own_rule_refuses() {
    // A record longer than its seven-day bound is refused by
    // `ModelLimit::valid`, so a block that a forged message made longer
    // than the record allows leaves none.
    let b = block(T0, T0 + 30 * DAY, Some("Fable"));
    assert!(record(&b, T0 + 1).is_none());
}

/// A ledger whose `work` block stated Fable and was ended at `t` by a
/// reading, with `before` the blocks as they stood before.
fn ended(t: i64, model: Option<&str>) -> (RotateLedger, BTreeMap<String, OverflowBlock>) {
    let b = block(T0, T0 + 3 * DAY, model);
    let mut l = RotateLedger::default();
    l.overflow_blocked.insert("work".into(), b.clone());
    let before = l.overflow_blocked.clone();
    l.overflow_blocked.get_mut("work").unwrap().until = t;
    (l, before)
}

#[test]
fn convert_leaves_the_record_for_an_ended_block_and_keeps_an_existing_one() {
    let t = T0 + 600;
    let (mut l, before) = ended(t, Some("Fable"));
    let wrote = convert(&mut l, &before, t);
    assert_eq!(
        wrote,
        vec![(login("work"), LimitModel::Fable, T0 + 3 * DAY)]
    );
    let rec = l.model_limits.get("work", LimitModel::Fable).unwrap();
    assert_eq!((rec.at, rec.until, rec.stated), (T0, T0 + 3 * DAY, true));
    // Converting again writes nothing: the record stands and is kept.
    assert!(convert(&mut l, &before, t).is_empty());
    assert_eq!(l.model_limits.len(), 1);
}

#[test]
fn convert_leaves_nothing_for_a_standing_block_or_a_block_with_no_model() {
    let t = T0 + 600;
    // Not ended: the reading did not lift it.
    let b = block(T0, T0 + 3 * DAY, Some("Fable"));
    let mut l = RotateLedger::default();
    l.overflow_blocked.insert("work".into(), b);
    let before = l.overflow_blocked.clone();
    assert!(convert(&mut l, &before, t).is_empty());
    // Ended, but with no model: as before #3994.
    let (mut l, before) = ended(t, None);
    assert!(convert(&mut l, &before, t).is_empty());
    assert_eq!(l.model_limits.len(), 0);
}

/// `OverflowBlock` as it stood before #3994, frozen: what an older binary
/// deserialises a block into.
#[derive(Debug, serde::Deserialize)]
#[allow(dead_code)]
struct OverflowBlockBefore3994 {
    at: i64,
    until: i64,
    reason: String,
    #[serde(default)]
    kind: Option<String>,
}

#[test]
fn a_block_stating_a_model_loads_here_and_in_an_older_reader() {
    let b = block(T0, T0 + 3 * DAY, Some("Fable"));
    let json = serde_json::to_value(&b).unwrap();
    assert_eq!(json["model"], "Fable");
    assert_eq!(json["reason"], SPEND_LIMIT);
    assert_eq!(json["kind"], WEEK_LIMIT);
    // The older shape accepts it, unchanged in its own fields.
    let old: OverflowBlockBefore3994 = serde_json::from_value(json.clone()).unwrap();
    assert_eq!((old.at, old.until), (T0, T0 + 3 * DAY));
    assert_eq!(old.reason, SPEND_LIMIT);
    assert_eq!(old.kind.as_deref(), Some(WEEK_LIMIT));
    // A block with no model writes no `model` field at all.
    let none = serde_json::to_value(block(T0, T0 + DAY, None)).unwrap();
    assert!(none.get("model").is_none(), "{none}");
    // The existing load path accepts a ledger holding it.
    let tmp = tempfile::tempdir().unwrap();
    let rs = RotateState::new(tmp.path());
    let mut l = RotateLedger {
        live: Some("work".into()),
        ..RotateLedger::default()
    };
    l.overflow_blocked.insert("work".into(), b.clone());
    rs.save_ledger(&l).unwrap();
    let back = rs.load_ledger().unwrap().unwrap();
    assert_eq!(back.overflow_blocked.get("work"), Some(&b));
}
