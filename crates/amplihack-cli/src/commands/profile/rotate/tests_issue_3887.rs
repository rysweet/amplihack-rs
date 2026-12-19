//! Issue #3887: the login file record and `lost_login` hold one entry for
//! every stored profile up to `MAX_PROFILES`; the rotate ledger's size limit
//! holds a ledger with every per-profile field at its limit; and profiles
//! past the cap are named in one line, written once for each set.
//!
//! The cycles use the 3748 fixture: a temporary profile root and a private
//! HOME under the process TMPDIR, a stand-in clock and no network. The
//! assertions check names and line counts only.

use super::tests_issue_3748_cycle::{changed_alerts, setup};
use super::{LoginFile, MAX_LOGIN_FILES, left_out_changed};
use crate::commands::profile::rotate::cycle::{Ctx, Mode, run_cycle};
use crate::commands::profile::rotate::hand_fields::MAX_LOST_LOGIN;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::ledger::bound::MAX_STATE;
use crate::commands::profile::rotate::ledger::model_limit::{self, MAX_MODEL_LIMITS, ModelLimit};
use crate::commands::profile::rotate::ledger::{
    HandSuspect, LastCycle, MAX_ACCOUNT, MAX_BLOCKS, MAX_GUIDANCE_LINE, MAX_GUIDANCE_LINES,
    OverflowBlock, RotateLedger,
};
use crate::commands::profile::rotate::login_identity::Identity;
use crate::commands::profile::rotate::needs_sign_in::Login;
use crate::commands::profile::rotate::plan_room::no_room::{self, MAX_PROFILES, NoRoom};
use crate::commands::profile::rotate::sign_in_end::SignInEndAlert;
use crate::commands::profile::rotate::tests_revalidate_cause::log_of;
use crate::commands::profile::rotate::tests_swap::{CREDS, Env, login, n, private};
use amplihack_utils::limit_model::LimitModel;
use serde_json::{Value, json};

/// Adds `count` plan profiles with OAuth logins, named `zz000` on, so they
/// sort after the fixture's `spare` and `work`.
fn add_extras(e: &Env, from: usize, count: usize) {
    for i in from..from + count {
        let name = extra(i);
        e.store.add(&n(&name)).unwrap();
        login(&e.root.join(&name).join(CREDS));
    }
}

fn extra(i: usize) -> String {
    format!("zz{i:03}")
}

/// The name that sorts at `position` (1-based) among `spare`, `work` and
/// the extras.
fn sorted_at(position: usize) -> String {
    match position {
        1 => "spare".into(),
        2 => "work".into(),
        p => extra(p - 3),
    }
}

fn cycle(ctx: &mut Ctx) {
    ctx.identity_budget.reset();
    run_cycle(ctx, Mode::Watch).unwrap();
}

/// Rewrites `name`'s login as a file with no OAuth tokens, as a tool other
/// than amplihack might.
fn strip(e: &Env, name: &str) {
    private(&e.slot(name), "{}");
}

/// The left-out lines in the log.
fn left_out_lines(e: &Env) -> Vec<String> {
    log_of(e)
        .lines()
        .filter(|l| l.contains("skip: login file record: ") && l.contains(" left out "))
        .map(str::to_string)
        .collect()
}

/// Every profile is in the record, and a login file that loses its tokens
/// outside amplihack gives its ALERT for each profile at `positions`.
fn every_profile_is_watched(total: usize, positions: &[usize]) {
    let (e, mut ctx) = setup(200, Value::Null);
    add_extras(&e, 0, total - 2);
    cycle(&mut ctx);
    let record = e.rs.load_ledger().unwrap().unwrap().login_files;
    assert_eq!(record.len(), total);
    for p in 1..=total {
        assert!(
            record.contains_key(&sorted_at(p)),
            "{} missing",
            sorted_at(p)
        );
    }
    assert!(left_out_lines(&e).is_empty(), "{:#?}", left_out_lines(&e));
    for &p in positions {
        strip(&e, &sorted_at(p));
    }
    cycle(&mut ctx);
    let alerts = changed_alerts(&e);
    assert_eq!(alerts.len(), positions.len(), "{alerts:#?}");
    for &p in positions {
        let name = format!("ALERT: profile {} ", sorted_at(p));
        assert!(
            alerts.iter().any(|a| a.contains(&name)),
            "{name}: {alerts:#?}"
        );
    }
}

#[test]
fn with_65_profiles_every_one_is_watched_and_the_65th_gives_its_alert() {
    every_profile_is_watched(65, &[65]);
}

#[test]
fn with_256_profiles_every_one_is_watched_and_the_65th_and_256th_give_their_alerts() {
    assert_eq!(MAX_LOGIN_FILES, MAX_PROFILES);
    assert_eq!(MAX_LOST_LOGIN, MAX_PROFILES);
    every_profile_is_watched(MAX_PROFILES, &[65, MAX_PROFILES]);
}

#[test]
fn profiles_past_the_cap_are_named_once_for_each_set() {
    let (e, mut ctx) = setup(200, Value::Null);
    let k = 2;
    add_extras(&e, 0, MAX_PROFILES - 2 + k);
    cycle(&mut ctx);
    let lines = left_out_lines(&e);
    assert_eq!(lines.len(), 1, "{lines:#?}");
    let left_out: Vec<String> = (MAX_PROFILES + 1..=MAX_PROFILES + k)
        .map(sorted_at)
        .collect();
    for name in &left_out {
        assert!(lines[0].contains(name.as_str()), "{name}: {}", lines[0]);
    }
    assert!(!lines[0].contains(&sorted_at(MAX_PROFILES)), "{}", lines[0]);
    let ledger = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(ledger.login_files.len(), MAX_PROFILES);
    assert_eq!(ledger.login_files_left_out, left_out);

    cycle(&mut ctx);
    assert_eq!(left_out_lines(&e).len(), 1, "the same set writes no line");

    add_extras(&e, MAX_PROFILES - 2 + k, 1);
    cycle(&mut ctx);
    let lines = left_out_lines(&e);
    assert_eq!(lines.len(), 2, "a changed set writes the line again");
    let added = sorted_at(MAX_PROFILES + k + 1);
    assert!(lines[1].contains(added.as_str()), "{added}: {}", lines[1]);
    cycle(&mut ctx);
    assert_eq!(left_out_lines(&e).len(), 2);
}

#[test]
fn the_left_out_set_is_compared_and_stored_at_the_cap() {
    let names: Vec<String> = (0..MAX_PROFILES + 3).map(extra).collect();
    let (stored, line) = left_out_changed(&[], &names);
    assert_eq!(stored, names[..MAX_PROFILES]);
    let line = line.expect("a new set writes a line");
    assert!(line.contains(&names[MAX_PROFILES - 1]), "{line}");
    assert!(!line.contains(&names[MAX_PROFILES]), "{line}");
    assert!(line.contains(&format!("{} ", MAX_PROFILES + 3)), "{line}");
    assert_eq!(left_out_changed(&stored, &names).1, None, "same set");
    let (emptied, line) = left_out_changed(&stored, &[]);
    assert!(
        emptied.is_empty() && line.is_none(),
        "an emptied set writes no line"
    );
}

#[test]
fn a_damaged_stored_left_out_set_is_dropped_without_refusing_the_ledger() {
    let (e, _ctx) = setup(200, Value::Null);
    let mut doc: Value = serde_json::from_slice(&std::fs::read(&e.rs.ledger).unwrap()).unwrap();
    let mut stored: Vec<Value> = vec![json!("zz001"), json!("../escape"), json!(7), json!("zz001")];
    stored.extend((0..MAX_PROFILES + 5).map(|i| json!(extra(i))));
    doc["login_files_left_out"] = Value::Array(stored);
    private(&e.rs.ledger, &doc.to_string());
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(l.login_files_left_out.len(), MAX_PROFILES);
    assert_eq!(l.login_files_left_out[0], "zz001");
    assert_eq!(l.login_files_left_out[1], "zz000");
    doc["login_files_left_out"] = json!({"not": "a list"});
    private(&e.rs.ledger, &doc.to_string());
    assert!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .login_files_left_out
            .is_empty()
    );
}

/// A 64-byte profile name, distinct for each `i`, in the order of `i`.
fn long_name(i: usize) -> String {
    format!("{i:04}{}", "n".repeat(60))
}

/// A ledger with every per-profile and per-entry field at its limit, with
/// times valid for the current clock.
fn ledger_at_every_limit() -> RotateLedger {
    let now = chrono::Utc::now().timestamp();
    let names: Vec<String> = (0..MAX_PROFILES).map(long_name).collect();
    let free = |len: usize| "\"".repeat(len);
    let kind = "k".repeat(32);
    let mut l = RotateLedger {
        live: Some(names[0].clone()),
        previous: Some(names[1].clone()),
        account: Some(free(MAX_ACCOUNT)),
        alert: Some(free(MAX_ACCOUNT)),
        login_identity: Some(Identity::new(
            &Account::from_block(&json!({
                "accountUuid": free(MAX_ACCOUNT),
                "organizationUuid": free(MAX_ACCOUNT),
            }))
            .unwrap(),
        )),
        since: Some(i64::MIN),
        swapped_at: Some(i64::MIN),
        live_login_at: Some(i64::MIN),
        home_unreadable_since: Some(i64::MIN),
        switch_reread: Some(i64::MIN),
        hand_suspect: Some(HandSuspect {
            profile: names[2].clone(),
            first_seen: i64::MAX,
        }),
        last_cycle: Some(LastCycle {
            at: i64::MIN,
            measured_at: Some(i64::MIN),
            outcome: "stayed".into(),
            overflow: Some("out".into()),
            live_room: Some(false),
        }),
        guidance: Some(vec![free(MAX_GUIDANCE_LINE); MAX_GUIDANCE_LINES]),
        lost_login: names.clone(),
        login_files_left_out: names.clone(),
        no_room: Some(NoRoom {
            at: now,
            until: now + no_room::MAX_SECS,
            profiles: names.clone(),
        }),
        ..RotateLedger::default()
    };
    for name in &names {
        let file = LoginFile {
            oauth: false,
            size: u64::MAX,
            mtime: i64::MIN,
            live: false,
            swapped_at: Some(i64::MIN),
        };
        l.login_files.insert(name.clone(), file);
        let ended = Login {
            dev: u64::MAX,
            ino: u64::MAX,
            size: u64::MAX,
            modified: (i64::MIN, 999_999_999),
        };
        l.needs_sign_in.insert(name.clone(), ended);
    }
    for name in names.iter().take(MAX_BLOCKS) {
        let block = OverflowBlock {
            model: None,
            at: now,
            until: now + 86_400,
            reason: kind.clone(),
            kind: Some(kind.clone()),
        };
        l.overflow_blocked.insert(name.clone(), block);
        let alert = SignInEndAlert {
            end: i64::MIN,
            days: false,
            margin: false,
        };
        l.sign_in_end_alerts.insert(name.clone(), alert);
    }
    for name in names.iter().take(MAX_MODEL_LIMITS) {
        let rec = ModelLimit {
            at: now,
            until: now + model_limit::MODEL_LIMIT_SECS,
            stated: false,
            credit: false,
        };
        model_limit::insert(&mut l, &n(name), LimitModel::Sonnet, rec, now).unwrap();
    }
    let peak = json!({"used": 33.333_333_333_333_336, "resets_at": now + 86_400});
    let peaks: serde_json::Map<String, Value> = names
        .iter()
        .take(16)
        .map(|name| {
            (
                name.clone(),
                json!({"session": peak, "aggregate_week": peak}),
            )
        })
        .collect();
    l.high_water = serde_json::from_value(Value::Object(peaks)).unwrap();
    for name in names.iter().take(16) {
        l.swapped_away.insert(name.clone(), now - 60);
    }
    l
}

#[test]
fn ledger_bound_holds_a_ledger_at_every_limit() {
    let (e, _ctx) = setup(200, Value::Null);
    let l = ledger_at_every_limit();
    assert_eq!(l.login_files.len(), MAX_PROFILES);
    assert_eq!(l.model_limits.len(), MAX_MODEL_LIMITS);
    e.rs.save_ledger(&l).unwrap();
    let size = std::fs::metadata(&e.rs.ledger).unwrap().len();
    assert!(size <= MAX_STATE, "{size} > {MAX_STATE}");
    assert_eq!(e.rs.load_ledger().unwrap(), Some(l));
}

#[test]
fn the_ledger_bound_is_the_sum_of_its_terms_rounded_up() {
    assert_eq!(MAX_STATE, 512 * 1024);
}

#[test]
fn older_readers_get_no_left_out_set() {
    use crate::commands::profile::rotate::ledger::for_older_readers;
    let l = RotateLedger {
        login_files_left_out: vec!["zz000".into()],
        ..RotateLedger::default()
    };
    assert!(for_older_readers(&l, true).login_files_left_out.is_empty());
    assert_eq!(for_older_readers(&l, false), l);
}
