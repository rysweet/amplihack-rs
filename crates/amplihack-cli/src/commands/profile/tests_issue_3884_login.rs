//! Issue #3884: an accepted `profile login` of a plan profile adds to
//! `$HOME/.claude.json` both directions of every pair among the plan
//! profiles recorded in the new login's organization, under the state lock
//! the command holds. A credit or API-key profile, or the setting at `0`,
//! leaves the file as it was. A write that fails leaves it as it was, the
//! login stands and the rotate log says why. When the marks or the file
//! cannot be read, the file is left as it was and the rotate log says why.
//!
//! `login_checked` runs with a closure in place of the `claude` child that
//! writes the files Claude would write, as in `tests_login_check.rs`. Every
//! account is `u-<name>`. The profiles `work` and `other` are recorded in
//! `org-x`, `away` in `org-y`, and `fresh` has never signed in.

use super::auto_switch::kit::{State, euid};
use super::login_check::login_checked;
use super::name::ProfileName;
use super::rotate::identify::Account;
use super::rotate::swap_finish::account_moves::{
    APPROVED_MOVES, BEFORE_REREAD, SETTING_VAR, Skip, skip_line,
};
use super::store::ProfileStore;
use crate::test_support::{EnvGuard, env_lock};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

const CREDS: &str = ".credentials.json";
const X: &str = "org-x";
const Y: &str = "org-y";
const FRESH: &str = "fresh";
const BACKUPS: &str = ".auto-switch.d/rotate/claude-json-backups";
const LOG: &str = ".auto-switch.d/rotate/rotate.log";

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn private(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn block(name: &str, org: &str) -> serde_json::Value {
    serde_json::json!({
        "accountUuid": format!("u-{name}"),
        "organizationUuid": org,
        "emailAddress": format!("{name}@example.com"),
    })
}

fn key(name: &str) -> String {
    format!("login:u-{name}:{X}")
}

struct Env {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    store: ProfileStore,
}

/// Profiles `work`, `other` (in [`X`]) and `away` (in [`Y`]) signed in and
/// recorded; `fresh` not yet signed in. `~/.claude` holds another login.
fn env() -> Env {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let home = tmp.path().join("home");
    let store = ProfileStore::new(tmp.path().join("root"));
    for p in ["work", "other", "away", FRESH] {
        store.add(&n(p)).unwrap();
    }
    fs::set_permissions(store.root(), fs::Permissions::from_mode(0o700)).unwrap();
    fs::create_dir_all(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    private(
        &home.join(".claude").join(CREDS),
        r#"{"claudeAiOauth":{"accessToken":"t"}}"#,
    );
    private(
        &home.join(".claude.json"),
        &serde_json::json!({"oauthAccount": block("home", X), "numStartups": 1}).to_string(),
    );
    let e = Env {
        _tmp: tmp,
        home,
        store,
    };
    for (p, org) in [("work", X), ("other", X), ("away", Y)] {
        e.logged_in(p, org);
        let account = Account::from_block(&block(p, org)).unwrap();
        let state = State::new(e.store.root()).unwrap();
        crate::commands::profile::expected::record(&state, &n(p), &account).unwrap();
    }
    e
}

impl Env {
    fn dir(&self, p: &str) -> PathBuf {
        self.store.root().join(p)
    }

    /// What Claude writes on a successful `/login` of `p` to `u-<p>`.
    fn logged_in(&self, p: &str, org: &str) {
        let path = self.dir(p).join(".claude.json");
        private(
            &path,
            &serde_json::json!({"oauthAccount": block(p, org)}).to_string(),
        );
        private(
            &self.dir(p).join(CREDS),
            r#"{"claudeAiOauth":{"accessToken":"t"}}"#,
        );
    }

    /// `amplihack profile login p`, signing in to `u-<p>` in `org`.
    fn sign_in(&self, p: &str, org: &str) {
        login_checked(&self.store, &n(p), Some(&self.home), || {
            self.logged_in(p, org);
            Ok(())
        })
        .unwrap();
    }

    fn home_bytes(&self) -> Vec<u8> {
        fs::read(self.home.join(".claude.json")).unwrap()
    }

    fn home_json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.home_bytes()).unwrap()
    }

    fn moves(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.home_json()[APPROVED_MOVES]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    fn backups(&self) -> Vec<Vec<u8>> {
        fs::read_dir(self.store.root().join(BACKUPS))
            .map(|r| r.map(|e| fs::read(e.unwrap().path()).unwrap()).collect())
            .unwrap_or_default()
    }

    /// Each rotate log line that names [`APPROVED_MOVES`], after its time.
    fn approval_lines(&self) -> Vec<String> {
        fs::read_to_string(self.store.root().join(LOG))
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(APPROVED_MOVES))
            .map(|l| l.split_once(' ').map_or(l, |(_, t)| t).to_string())
            .collect()
    }

    /// The numbers on each rotate log line that names [`APPROVED_MOVES`].
    fn count_lines(&self) -> Vec<Vec<usize>> {
        self.approval_lines()
            .iter()
            .map(|text| {
                text.split(|c: char| !c.is_ascii_digit())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.parse().unwrap())
                    .collect()
            })
            .collect()
    }

    fn marks(&self, body: &str) {
        private(&self.store.root().join(".auto-switch"), body);
    }
}

/// Every ordered pair among `names`, all in [`X`], sorted.
fn pairs_among(names: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = names
        .iter()
        .flat_map(|a| names.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("{}>{}", key(a), key(b)))
        .collect();
    out.sort();
    out
}

/// Holds the environment lock with [`SETTING_VAR`] at `value`, or unset.
/// The guard comes first, so it restores the variable before the lock is
/// released.
fn setting(value: Option<&str>) -> (EnvGuard, std::sync::MutexGuard<'static, ()>) {
    let lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::unset([SETTING_VAR]);
    if let Some(v) = value {
        g.assign(SETTING_VAR, v);
    }
    (g, lock)
}

#[test]
fn an_accepted_plan_login_adds_the_missing_pairs_of_its_organization() {
    let _env = setting(None);
    let e = env();
    let before = e.home_bytes();
    e.sign_in(FRESH, X);
    assert_eq!(e.moves(), pairs_among(&["work", "other", FRESH]));
    let got = e.home_json();
    let was: serde_json::Value = serde_json::from_slice(&before).unwrap();
    assert_eq!(got["oauthAccount"], was["oauthAccount"], "the live account");
    assert_eq!(got["numStartups"], serde_json::json!(1), "other keys kept");
    assert!(
        !e.moves().iter().any(|k| k.contains("u-away")),
        "{:?}",
        e.moves()
    );
    let own: serde_json::Value =
        serde_json::from_slice(&fs::read(e.dir(FRESH).join(".claude.json")).unwrap()).unwrap();
    assert!(own.get(APPROVED_MOVES).is_none(), "the profile's own file");
    assert_eq!(e.backups(), vec![before]);
    assert_eq!(e.count_lines(), vec![vec![6, 0]]);
}

#[test]
fn a_credit_or_api_key_profile_or_the_off_switch_leaves_the_file_as_it_was() {
    for (marks, value) in [
        (format!("enabled=off\noverflow={FRESH}:1\n"), None),
        (format!("enabled=off\nkind={FRESH}:platform\n"), None),
        (String::new(), Some("0")),
    ] {
        let _env = setting(value);
        let e = env();
        if !marks.is_empty() {
            e.marks(&marks);
        }
        let before = e.home_bytes();
        e.sign_in(FRESH, X);
        assert_eq!(e.home_bytes(), before, "{marks:?} {value:?}");
        assert!(e.backups().is_empty());
        assert_eq!(e.count_lines(), Vec::<Vec<usize>>::new());
    }
}

#[test]
fn a_write_that_fails_leaves_the_file_whole_and_the_login_stands() {
    if euid() == 0 {
        return;
    }
    let _env = setting(None);
    let e = env();
    let before = e.home_bytes();
    fs::set_permissions(&e.home, fs::Permissions::from_mode(0o500)).unwrap();
    e.sign_in(FRESH, X);
    fs::set_permissions(&e.home, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(e.home_bytes(), before);
    let _: serde_json::Value = serde_json::from_slice(&e.home_bytes()).unwrap();
    assert!(
        e.dir(FRESH).join(CREDS).exists(),
        "the new login is in place"
    );
    assert_eq!(e.approval_lines(), vec![skip_line(Skip::Write)]);
}

#[test]
fn two_sign_in_writes_on_one_day_leave_one_backup() {
    let _env = setting(None);
    let e = env();
    let before = e.home_bytes();
    e.sign_in(FRESH, X);
    e.store.add(&n("newer")).unwrap();
    e.sign_in("newer", X);
    assert_eq!(e.moves(), pairs_among(&["work", "other", FRESH, "newer"]));
    assert_eq!(e.backups(), vec![before], "the first bytes of the day");
    assert_eq!(e.count_lines(), vec![vec![6, 0], vec![6, 6]]);
}

#[test]
fn a_sign_in_with_no_pair_missing_writes_nothing() {
    let _env = setting(None);
    let e = env();
    e.sign_in(FRESH, X);
    let after = e.home_bytes();
    e.sign_in(FRESH, X);
    assert_eq!(e.home_bytes(), after);
    assert_eq!(e.count_lines(), vec![vec![6, 0]], "no line for no write");
}

/// Spoils one input of a sign-in's write in a fresh [`env`].
type Spoil = fn(&Env);

#[test]
fn marks_or_a_file_that_cannot_be_read_write_nothing_and_log_why() {
    let cases: [(&str, Spoil, Skip); 3] = [
        (
            "marks",
            |e| e.marks("enabled=off\nkind=work:no-such-kind\n"),
            Skip::Marks,
        ),
        (
            "not JSON",
            |e| private(&e.home.join(".claude.json"), "not JSON"),
            Skip::Home,
        ),
        (
            "approvals not an object",
            |e| {
                let mut v = e.home_json();
                v[APPROVED_MOVES] = serde_json::json!([1]);
                private(&e.home.join(".claude.json"), &v.to_string());
            },
            Skip::Moves,
        ),
    ];
    for (what, spoil, want) in cases {
        let _env = setting(None);
        let e = env();
        spoil(&e);
        let before = e.home_bytes();
        e.sign_in(FRESH, X);
        assert_eq!(e.home_bytes(), before, "{what}");
        assert!(e.backups().is_empty(), "{what}");
        assert_eq!(e.approval_lines(), vec![skip_line(want)], "{what}");
        assert!(
            e.dir(FRESH).join(CREDS).exists(),
            "{what}: the login stands"
        );
    }
}

/// Another writer of `$HOME/.claude.json`, after the day's backup and
/// before the re-read the merge uses.
fn another_writer(home: &Path) {
    let path = home.join(".claude.json");
    let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    v["writtenMeanwhile"] = serde_json::json!(42);
    private(&path, &v.to_string());
}

/// Clears [`BEFORE_REREAD`] when dropped, a failed test included.
struct Seam;

impl Drop for Seam {
    fn drop(&mut self) {
        BEFORE_REREAD.with(|s| s.set(None));
    }
}

#[test]
fn the_backup_is_kept_before_the_read_the_sign_in_merges_into() {
    let _env = setting(None);
    let e = env();
    let before = e.home_bytes();
    BEFORE_REREAD.with(|s| s.set(Some(another_writer)));
    let _seam = Seam;
    e.sign_in(FRESH, X);
    let got = e.home_json();
    assert_eq!(got["writtenMeanwhile"], serde_json::json!(42), "kept");
    assert_eq!(e.moves(), pairs_among(&["work", "other", FRESH]));
    assert_eq!(
        e.backups(),
        vec![before],
        "the bytes before the other write"
    );
    assert_eq!(e.count_lines(), vec![vec![6, 0]]);
}

/// Ruling 2 on review round 1 of #3891: `0` and `off` turn the write off
/// and `1` and `on` turn it on; an empty variable counts as unset, which is
/// on; any other value counts as off.
#[test]
fn the_setting_takes_two_spellings_each_way_and_counts_others_as_off() {
    for (value, on) in [
        ("off", false),
        ("no", false),
        ("false", false),
        ("1", true),
        ("on", true),
        ("", true),
    ] {
        let _env = setting(Some(value));
        let e = env();
        let before = e.home_bytes();
        e.sign_in(FRESH, X);
        if on {
            assert_eq!(
                e.moves(),
                pairs_among(&["work", "other", FRESH]),
                "{value:?}"
            );
        } else {
            assert_eq!(e.home_bytes(), before, "{value:?}");
            assert_eq!(e.count_lines(), Vec::<Vec<usize>>::new(), "{value:?}");
        }
    }
}

/// Ruling 8: a backups folder that is a file keeps no backup, so the
/// sign-in adds no pair and the rotate log says why. The login stands.
#[test]
fn a_backup_that_cannot_be_kept_adds_no_pair_at_sign_in() {
    let _env = setting(None);
    let e = env();
    super::rotate::ledger::RotateState::new(e.store.root())
        .ensure()
        .unwrap();
    private(&e.store.root().join(BACKUPS), "a file where the backups go");
    let before = e.home_bytes();
    e.sign_in(FRESH, X);
    assert_eq!(e.home_bytes(), before);
    assert_eq!(e.approval_lines(), vec![skip_line(Skip::Backup)]);
    assert!(e.dir(FRESH).join(CREDS).exists(), "the login stands");
}

/// Ruling 8: a profile root that cannot be listed adds no pair, and the
/// rotate log says why.
#[test]
fn a_root_that_cannot_be_listed_adds_no_pair() {
    if euid() == 0 {
        return;
    }
    let _env = setting(None);
    let e = env();
    super::rotate::ledger::RotateState::new(e.store.root())
        .ensure()
        .unwrap();
    let before = e.home_bytes();
    let account = Account::from_block(&block("work", X)).unwrap();
    let root = e.store.root().to_path_buf();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o300)).unwrap();
    super::rotate::swap_finish::account_moves::at_sign_in(&e.store, &e.home, &n("work"), &account);
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    assert_eq!(e.home_bytes(), before);
    assert_eq!(e.approval_lines(), vec![skip_line(Skip::Root)]);
}

/// Ruling 7: an accepted login whose new `.claude.json` names no account
/// records nothing, so it adds no pair: not even for the account the
/// profile's earlier record names.
#[test]
fn a_login_with_no_account_adds_no_pair_for_the_record_it_replaced() {
    let _env = setting(None);
    let e = env();
    let before = e.home_bytes();
    login_checked(&e.store, &n("work"), Some(&e.home), || {
        private(&e.dir("work").join(".claude.json"), "{}");
        private(
            &e.dir("work").join(CREDS),
            r#"{"claudeAiOauth":{"accessToken":"t"}}"#,
        );
        Ok(())
    })
    .unwrap();
    assert_eq!(e.home_bytes(), before);
    assert!(e.backups().is_empty());
    assert_eq!(e.approval_lines(), Vec::<String>::new());
}
