//! Issue #3884, the maintainer's rulings on review round 1 of #3891: the
//! rotator's move onto a plan login, run through the real `run_cycle`.
//!
//! - Ruling 1: a rotator started with the setting off adds no pair. Its
//!   settings come from the argv the autostart stand-in spawner received,
//!   resolved with no variable, as the background `watch` resolves them.
//! - Ruling 3: a move off a login in another organization, off a credit
//!   login or off a live API key pairs no key of the outgoing account.
//! - Ruling 4: a move that adopts the live login pairs the adopted account
//!   like any other plan login of the incoming organization.
//! - Ruling 5: an incoming subscription profile that also has an API-key
//!   setting gets its pairs: its kind is the one read before the move.
//! - Ruling 8: a backup that cannot be kept adds no pair, logs why, and
//!   the move still writes the incoming `oauthAccount`.
//!
//! The fixture is the #3777 fleet with the outgoing login's organization
//! as a parameter: `first` live by a hand swap from `work`, with
//! `team-credits` and `third` as plan logins. Each login is `u-<name>`. No
//! login is read, no `claude` starts and no request is made.

use super::super::cycle::{Ctx, CycleOutcome};
use super::super::decide::Probed;
use super::super::swap::{Source, swap};
use super::super::swap_finish::account_moves::claude_json_backup::DIR as BACKUPS;
use super::super::swap_finish::account_moves::{APPROVED_MOVES, SETTING_VAR, Skip, skip_line};
use super::super::tests_autostart::{autostarted_argv, spawned_settings};
use super::super::tests_issue_1804_cycle::{CREDITS, CREDS, Fx, WORK, fx_credits, n};
use super::super::tests_swap::{login, private};
use super::tests_issue_3777_cycle::{
    FIRST, ORG, approved, at, count_lines, cycle, full, private_env,
};
use crate::commands::profile::auto_switch::kit::{State, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::identify::Account;
use crate::test_support::env_lock;

const THIRD: &str = "third";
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

/// The login of profile `name`, with `extra` keys beside its account
/// `u-<name>` in `org`.
fn account_in(f: &Fx, name: &str, org: &str, extra: serde_json::Value) {
    let mut v = serde_json::json!({"oauthAccount": {
        "accountUuid": format!("u-{name}"),
        "organizationUuid": org,
        "emailAddress": format!("{name}@example.com")}});
    if let (Some(v), Some(extra)) = (v.as_object_mut(), extra.as_object()) {
        v.extend(extra.clone());
    }
    private(&f.root.join(name).join(".claude.json"), &v.to_string());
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

/// The #3777 fleet with `first` in `first_org`: `first` live by a hand
/// swap from `work`, `team-credits` and `third` plan logins in [`ORG`],
/// and `overflow` as the marks. `team-credits` and `third` are recorded.
fn fleet_in(first_org: &str, overflow: &str) -> (Fx, Ctx) {
    fleet_orgs(first_org, ORG, overflow)
}

/// [`fleet_in`] with `team-credits` and `third` in `org`.
fn fleet_orgs(first_org: &str, org: &str, overflow: &str) -> (Fx, Ctx) {
    let f = fx_credits();
    for name in [FIRST, THIRD] {
        f.store.add(&n(name)).unwrap();
    }
    account_in(&f, FIRST, first_org, serde_json::json!({}));
    account_in(&f, CREDITS, org, serde_json::json!({}));
    account_in(&f, THIRD, org, serde_json::json!({}));
    for name in [CREDITS, THIRD] {
        recorded(&f, name, org);
    }
    private(
        &f.root.join(".auto-switch"),
        &format!("enabled=off\noverflow={overflow}\n"),
    );
    let c = f.ctx(|_| panic!("no login check"));
    let to = n(FIRST);
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(WORK)),
        &to,
        now(),
    )
    .unwrap();
    (f, c)
}

/// `work` and `third` full and `team-credits` with room: the cycle moves
/// onto `team-credits`.
fn onto_credits() -> Vec<(ProfileName, Probed)> {
    vec![
        (n(WORK), full()),
        (n(CREDITS), at(10.0, 10.0)),
        (n(THIRD), full()),
    ]
}

fn home_json(c: &Ctx) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(c.home.join(".claude.json")).unwrap()).unwrap()
}

/// The account `~/.claude.json` names as signed in.
fn home_account(c: &Ctx) -> serde_json::Value {
    home_json(c)["oauthAccount"]["accountUuid"].clone()
}

fn live(f: &Fx) -> Option<String> {
    f.rs.load_ledger().unwrap().unwrap().live
}

/// The rotate log lines that name [`APPROVED_MOVES`], after their time.
fn approval_lines(f: &Fx) -> Vec<String> {
    f.logged()
        .into_iter()
        .filter(|l| l.contains(APPROVED_MOVES))
        .collect()
}

fn backups(f: &Fx) -> usize {
    std::fs::read_dir(f.rs.dir.join(BACKUPS)).map_or(0, Iterator::count)
}

/// Issue #3916: asserts the move onto `team-credits` happened and added
/// exactly the pairs among `team-credits`, `third` and the outgoing account
/// `outgoing` in `org`, whatever its kind or organization.
fn paired_with_the_outgoing(f: &Fx, c: &Ctx, outgoing: &str, org: &str) {
    assert_eq!(live(f).as_deref(), Some(CREDITS), "{:?}", f.logged());
    assert_eq!(home_account(c), serde_json::json!(format!("u-{CREDITS}")));
    let keys = [key(CREDITS, ORG), key(THIRD, ORG), key(outgoing, org)];
    let mut want: Vec<String> = keys
        .iter()
        .flat_map(|a| keys.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("{a}>{b}"))
        .collect();
    want.sort();
    assert_eq!(approved(c), want);
    assert_eq!(count_lines(f), vec![vec![6, 0]]);
}

#[test]
fn a_rotator_started_with_the_setting_off_adds_no_pair() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    c.settings = spawned_settings(&autostarted_argv(vec![(SETTING_VAR, "0")]));
    assert!(!c.settings.approve_account_moves);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(home_account(&c), serde_json::json!(format!("u-{CREDITS}")));
    assert!(home_json(&c).get(APPROVED_MOVES).is_none());
    assert_eq!(count_lines(&f), Vec::<Vec<usize>>::new());
    assert_eq!(backups(&f), 0);
}

#[test]
fn a_move_off_a_login_in_another_organization_pairs_it_too() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(OTHER_ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, OTHER_ORG);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    paired_with_the_outgoing(&f, &c, FIRST, OTHER_ORG);
}

#[test]
fn a_move_off_a_credit_login_pairs_it_too() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, &format!("{FIRST}:1,{KEY}"));
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    paired_with_the_outgoing(&f, &c, FIRST, ORG);
}

#[test]
fn a_move_off_a_live_api_key_pairs_no_key_of_the_account_left_in_the_file() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    let to = n(KEY);
    swap(
        &f.store,
        &f.rs,
        &c.home,
        Source::Profile(n(FIRST)),
        &to,
        now(),
    )
    .unwrap();
    assert_eq!(live(&f).as_deref(), Some(KEY), "the API key is live");
    // The API key has no account, so `~/.claude.json` keeps naming an
    // earlier login: here one of the incoming organization that no
    // profile holds or records.
    let mut v = home_json(&c);
    v["oauthAccount"] = serde_json::json!({"accountUuid": "u-stale",
        "organizationUuid": ORG, "emailAddress": "stale@example.com"});
    private(&c.home.join(".claude.json"), &v.to_string());
    c.key_check = |_| Ok("fake");
    assert_eq!(
        cycle(&f, &mut c, Probed::platform(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(live(&f).as_deref(), Some(CREDITS), "{:?}", f.logged());
    let got = approved(&c);
    assert_eq!(got, pairs_among(&[FIRST, CREDITS, THIRD]));
    assert!(!got.iter().any(|k| k.contains("u-stale")), "{got:?}");
    assert!(!got.iter().any(|k| k.contains("u-api-key")), "{got:?}");
    assert_eq!(count_lines(&f), vec![vec![6, 0]]);
}

#[test]
fn a_rotator_move_that_adopts_the_live_login_pairs_the_adopted_account() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    // The live login is one no profile owns: a new login of `u-new` in the
    // incoming organization, which the ledger does not name.
    let mut l = f.rs.load_ledger().unwrap().unwrap();
    (l.live, l.account, l.login_identity) = (None, None, None);
    f.rs.save_ledger(&l).unwrap();
    let mut v = home_json(&c);
    v["oauthAccount"] = serde_json::json!({"accountUuid": "u-new",
        "organizationUuid": ORG, "emailAddress": "new@example.com"});
    private(&c.home.join(".claude.json"), &v.to_string());
    login(&c.home.join(".claude").join(CREDS));
    let before = f.store.list().unwrap();
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(live(&f).as_deref(), Some(CREDITS), "{:?}", f.logged());
    let adopted: Vec<String> = f
        .store
        .list()
        .unwrap()
        .into_iter()
        .filter(|p| !before.contains(p))
        .collect();
    assert_eq!(
        adopted.len(),
        1,
        "one new profile holds the login: {:?} {:?} {:?}",
        f.store.list().unwrap(),
        f.logged(),
        approved(&c)
    );
    assert!(f.root.join(&adopted[0]).join(CREDS).exists());
    assert_eq!(approved(&c), pairs_among(&[FIRST, "new", CREDITS, THIRD]));
    assert_eq!(count_lines(&f), vec![vec![12, 0]]);
}

#[test]
fn a_move_onto_a_subscription_profile_with_an_api_key_setting_adds_its_pairs() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    let setting = serde_json::json!({"primaryApiKey": "sk-not-a-real-key"});
    account_in(&f, CREDITS, ORG, setting);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(live(&f).as_deref(), Some(CREDITS), "{:?}", f.logged());
    assert_eq!(approved(&c), pairs_among(&[FIRST, CREDITS, THIRD]));
    assert_eq!(count_lines(&f), vec![vec![6, 0]]);
}

#[test]
fn a_backup_that_cannot_be_kept_adds_no_pair_and_the_move_goes_on() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_in(ORG, KEY);
    let _env = private_env(&f, &c);
    recorded(&f, FIRST, ORG);
    private(&f.rs.dir.join(BACKUPS), "a file where the backups go");
    let before = home_json(&c);
    assert_eq!(
        cycle(&f, &mut c, full(), onto_credits()),
        CycleOutcome::Swapped
    );
    assert_eq!(live(&f).as_deref(), Some(CREDITS));
    let got = home_json(&c);
    assert_eq!(
        got["oauthAccount"]["accountUuid"],
        serde_json::json!(format!("u-{CREDITS}")),
        "the move writes the incoming account"
    );
    assert_eq!(got.get(APPROVED_MOVES), before.get(APPROVED_MOVES));
    assert_eq!(approval_lines(&f), vec![skip_line(Skip::Backup)]);
}

/// Issue #3916: fewer than two keys make no pair. Every organization here
/// holds `:`, which no key may, so a rotator move between these accounts
/// writes no pair, keeps no backup and logs no approval line, not even
/// one of zero counts.
#[test]
fn a_move_between_two_accounts_that_cannot_be_keyed_logs_no_approval_line() {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let (f, mut c) = fleet_orgs("org:x", "org:x", KEY);
    let _env = private_env(&f, &c);
    let got = cycle(&f, &mut c, full(), onto_credits());
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(live(&f).as_deref(), Some(CREDITS), "the move is made");
    assert_eq!(approved(&c), Vec::<String>::new());
    assert_eq!(approval_lines(&f), Vec::<String>::new());
    assert_eq!(backups(&f), 0);
}
