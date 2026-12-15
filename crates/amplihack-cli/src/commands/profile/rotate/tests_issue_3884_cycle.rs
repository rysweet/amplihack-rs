//! Issues #3884 and #3916: the rotator's own move writes, in the same write
//! of `~/.claude.json` that puts the incoming `oauthAccount` in place, both
//! directions of every pair among the recorded accounts, whatever their
//! kind or organization. A move onto an API-key login writes no
//! `oauthAccount`, so no pair goes into that write. Keys are only added,
//! the latest file content is merged, and the rotate log gets one line of
//! counts per write, or one line saying why no pair was added.
//!
//! The real `run_cycle` runs on the #1804 fixture through the #3777
//! helpers: `first` is live by a hand swap from `work`, and the cycle moves
//! it onto `team-credits` unless a test says otherwise. Each login is
//! `u-<name>`. The rotator's `approve_account_moves` setting is on unless a
//! test turns it off. No login is read, no `claude` starts and no request
//! is made.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::Probed;
use super::super::swap::{Source, swap};
use super::super::swap_finish::account_moves::claude_json_backup::DIR as BACKUPS;
use super::super::swap_finish::account_moves::{APPROVED_MOVES, BEFORE_REREAD, Skip, skip_line};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3777_cycle::{
    FIRST, ORG, approved, at, count_lines, cycle, fleet, full, private_env,
};
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::rotate::identify::Account;
use crate::test_support::env_lock;
use std::cell::Cell;
use std::path::Path;

const THIRD: &str = "third";
const AWAY: &str = "away";
const SPEND: &str = "spend";
const KEY: &str = "api-key";
const OTHER_ORG: &str = "org-2";

fn key(name: &str, org: &str) -> String {
    format!("login:u-{name}:{org}")
}

/// Every ordered pair among `names`, all in [`ORG`], sorted.
fn pairs_among(names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .flat_map(|a| names.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("{}>{}", key(a, ORG), key(b, ORG)))
        .collect();
    out.sort();
    out
}

/// A new profile `name` signed in to `u-<name>` in `org`, with its login.
fn signed_in(f: &Fx, name: &str, org: &str) {
    f.store.add(&n(name)).unwrap();
    let account = serde_json::json!({"oauthAccount": {
        "accountUuid": format!("u-{name}"),
        "organizationUuid": org,
        "emailAddress": format!("{name}@example.com")}});
    private(
        &f.root.join(name).join(".claude.json"),
        &account.to_string(),
    );
    login(&f.root.join(name).join(CREDS));
}

/// Records `name` as holding `u-<name>` in `org`, as `profile login` does.
fn recorded(f: &Fx, name: &str, org: &str) {
    let block = serde_json::json!({"accountUuid": format!("u-{name}"),
        "organizationUuid": org, "emailAddress": format!("{name}@example.com")});
    let account = Account::from_block(&block).unwrap();
    let state = State::new(&f.root).unwrap();
    crate::commands::profile::expected::record(&state, &n(name), &account).unwrap();
}

fn home_json(c: &Ctx) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(c.home.join(".claude.json")).unwrap()).unwrap()
}

/// The daily backups of `~/.claude.json`, as `(name, bytes)`, sorted.
fn backups(f: &Fx) -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = std::fs::read_dir(f.rs.dir.join(BACKUPS))
        .map(|r| {
            r.map(|e| {
                let e = e.unwrap();
                let name = e.file_name().to_string_lossy().into_owned();
                (name, std::fs::read(e.path()).unwrap())
            })
            .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

fn onto_credits() -> Vec<(crate::commands::profile::name::ProfileName, Probed)> {
    vec![(n(WORK), full()), (n(CREDITS), at(10.0, 10.0))]
}

#[test]
fn a_move_between_two_plan_logins_of_one_organization_adds_both_pairs_once() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet("api-key");
    let _env = private_env(&f, &c);
    let before = std::fs::read(c.home.join(".claude.json")).unwrap();
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    let both = pairs_among(&[FIRST, CREDITS]);
    assert_eq!(approved(&c), both);
    assert_eq!(count_lines(&f), vec![vec![2, 0]]);
    let kept = backups(&f);
    assert_eq!(kept.len(), 1, "one backup before the first write");
    assert_eq!(kept[0].1, before, "the backup holds the bytes read");
    // Back by hand, then the same rotator move again: nothing is missing.
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(CREDITS)),
        &n(FIRST),
        now(),
    )
    .unwrap();
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(approved(&c), both, "nothing is added or removed");
    assert_eq!(count_lines(&f), vec![vec![2, 0], vec![0, 2]]);
    assert_eq!(backups(&f), kept, "no backup without a new pair");
}

/// Every ordered pair among `keys`, sorted.
fn pairs_of(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = keys
        .iter()
        .flat_map(|a| keys.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("{a}>{b}"))
        .collect();
    out.sort();
    out
}

#[test]
fn every_recorded_account_is_paired_whatever_its_kind_or_organization() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{SPEND}:1,{KEY}"));
    let _env = private_env(&f, &c);
    signed_in(&f, THIRD, ORG);
    signed_in(&f, AWAY, OTHER_ORG);
    signed_in(&f, SPEND, ORG);
    for name in [FIRST, CREDITS, THIRD, SPEND, KEY] {
        recorded(&f, name, ORG);
    }
    recorded(&f, AWAY, OTHER_ORG);
    let mut others = onto_credits();
    others.extend([(n(THIRD), full()), (n(AWAY), full()), (n(SPEND), full())]);
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    let got = approved(&c);
    let mut keys: Vec<String> = [FIRST, CREDITS, THIRD, SPEND, KEY]
        .iter()
        .map(|k| key(k, ORG))
        .collect();
    keys.push(key(AWAY, OTHER_ORG));
    assert_eq!(got, pairs_of(&keys));
    let id = format!("u-{WORK}:");
    assert!(!got.iter().any(|k| k.contains(&id)), "unrecorded: {got:?}");
    assert_eq!(count_lines(&f), vec![vec![30, 0]]);
}

#[test]
fn a_move_onto_a_credit_login_approves_its_pairs() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(&format!("{CREDITS}:1,{KEY}"));
    let _env = private_env(&f, &c);
    for name in [FIRST, CREDITS] {
        recorded(&f, name, ORG);
    }
    let others = vec![(n(WORK), full()), (n(CREDITS), at(0.0, 10.0))];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    let live = f.rs.load_ledger().unwrap().unwrap().live;
    assert_eq!(live.as_deref(), Some(CREDITS), "the credit login is live");
    assert_eq!(approved(&c), pairs_among(&[FIRST, CREDITS]));
    assert_eq!(count_lines(&f), vec![vec![2, 0]]);
    assert_eq!(backups(&f).len(), 1);
}

#[test]
fn a_move_onto_the_api_key_login_writes_no_pair() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(KEY);
    let _env = private_env(&f, &c);
    for name in [FIRST, CREDITS] {
        recorded(&f, name, ORG);
    }
    c.key_check = |_| Ok("fake");
    let others = vec![
        (n(WORK), full()),
        (n(CREDITS), full()),
        (n(KEY), Probed::platform()),
    ];
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    let live = f.rs.load_ledger().unwrap().unwrap().live;
    assert_eq!(live.as_deref(), Some(KEY), "the API-key login is live");
    assert_eq!(approved(&c), Vec::<String>::new());
    assert_eq!(count_lines(&f), Vec::<Vec<usize>>::new());
    assert!(backups(&f).is_empty());
}

const MEANWHILE: &str = "login:u-elsewhere:org-1>login:u-first:org-1";
const EARLIER: &str = "login:u-before:org-1>login:u-first:org-1";

thread_local! {
    static RAN: Cell<usize> = const { Cell::new(0) };
}

/// Another writer of `~/.claude.json`, after the day's backup and before
/// the re-read the merge uses.
fn another_writer(home: &Path) {
    RAN.with(|r| r.set(r.get() + 1));
    let path = home.join(".claude.json");
    let mut v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    v["writtenMeanwhile"] = serde_json::json!(42);
    v[APPROVED_MOVES][MEANWHILE] = serde_json::json!(true);
    private(&path, &v.to_string());
}

/// Clears [`BEFORE_REREAD`] when dropped, a failed test included.
struct Seam;

impl Seam {
    fn set(f: fn(&Path)) -> Self {
        BEFORE_REREAD.with(|s| s.set(Some(f)));
        Seam
    }
}

impl Drop for Seam {
    fn drop(&mut self) {
        BEFORE_REREAD.with(|s| s.set(None));
    }
}

#[test]
fn a_key_written_after_the_backup_and_before_the_reread_survives_with_every_earlier_key() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(KEY);
    let _env = private_env(&f, &c);
    let path = c.home.join(".claude.json");
    let mut v = home_json(&c);
    v["numStartups"] = serde_json::json!(7);
    v[APPROVED_MOVES] = serde_json::json!({EARLIER: false});
    private(&path, &v.to_string());
    let _seam = Seam::set(another_writer);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(RAN.with(Cell::get), 1, "the other writer ran once");
    let got = home_json(&c);
    assert_eq!(got["writtenMeanwhile"], serde_json::json!(42));
    assert_eq!(got["numStartups"], serde_json::json!(7));
    assert_eq!(got[APPROVED_MOVES][EARLIER], serde_json::json!(false));
    assert_eq!(got[APPROVED_MOVES][MEANWHILE], serde_json::json!(true));
    for k in pairs_among(&[FIRST, CREDITS]) {
        assert_eq!(got[APPROVED_MOVES][&k], serde_json::json!(true), "{k}");
    }
    let incoming = format!("u-{CREDITS}");
    assert_eq!(
        got["oauthAccount"]["accountUuid"],
        serde_json::json!(incoming)
    );
    assert_eq!(count_lines(&f), vec![vec![2, 0]]);
    let kept = backups(&f);
    assert_eq!(kept.len(), 1);
    let backed: serde_json::Value = serde_json::from_slice(&kept[0].1).unwrap();
    assert_eq!(backed["numStartups"], serde_json::json!(7));
    assert_eq!(backed[APPROVED_MOVES], serde_json::json!({EARLIER: false}));
    assert!(
        backed.get("writtenMeanwhile").is_none(),
        "the backup is kept before the read the merge uses: {backed}"
    );
}

/// The rotate log lines that name [`APPROVED_MOVES`], after their time.
fn approval_lines(f: &Fx) -> Vec<String> {
    f.logged()
        .into_iter()
        .filter(|l| l.contains(APPROVED_MOVES))
        .collect()
}

#[test]
fn a_move_onto_a_file_whose_approvals_are_not_an_object_logs_why_no_pair_was_added() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(KEY);
    let _env = private_env(&f, &c);
    let path = c.home.join(".claude.json");
    let mut v = home_json(&c);
    v[APPROVED_MOVES] = serde_json::json!(true);
    private(&path, &v.to_string());
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    let got = home_json(&c);
    assert_eq!(got[APPROVED_MOVES], serde_json::json!(true), "left alone");
    let incoming = format!("u-{CREDITS}");
    assert_eq!(
        got["oauthAccount"]["accountUuid"],
        serde_json::json!(incoming),
        "the move itself is written"
    );
    assert_eq!(approval_lines(&f), vec![skip_line(Skip::Moves)]);
    assert!(backups(&f).is_empty());
}

#[test]
fn each_write_logs_one_line_of_counts_and_no_identifier() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(KEY);
    let _env = private_env(&f, &c);
    signed_in(&f, THIRD, ORG);
    for name in [FIRST, CREDITS, THIRD] {
        recorded(&f, name, ORG);
    }
    let mut others = onto_credits();
    others.push((n(THIRD), full()));
    assert_eq!(cycle(&f, &mut c, full(), others), CycleOutcome::Swapped);
    assert_eq!(count_lines(&f), vec![vec![6, 0]]);
    let lines: Vec<String> = f
        .logged()
        .into_iter()
        .filter(|l| l.contains(APPROVED_MOVES))
        .collect();
    for id in [
        "u-",
        "login:",
        ORG,
        "@example.com",
        FIRST,
        CREDITS,
        THIRD,
        WORK,
    ] {
        assert!(!lines[0].contains(id), "{id} in {lines:?}");
    }
}

#[test]
fn with_the_setting_off_no_pair_backup_or_line_is_written() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet(KEY);
    let _env = private_env(&f, &c);
    c.settings.approve_account_moves = false;
    for name in [FIRST, CREDITS] {
        recorded(&f, name, ORG);
    }
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    let incoming = format!("u-{CREDITS}");
    let got = home_json(&c);
    assert_eq!(
        got["oauthAccount"]["accountUuid"],
        serde_json::json!(incoming)
    );
    assert!(got.get(APPROVED_MOVES).is_none(), "{got}");
    assert_eq!(count_lines(&f), Vec::<Vec<usize>>::new());
    assert!(backups(&f).is_empty());
}
