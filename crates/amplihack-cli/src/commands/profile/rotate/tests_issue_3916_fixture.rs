//! Issue #3916: a host with a profile store, its config folders and the
//! setting, for the tests of the approvals written into every config folder.
//! Every id is a neutral placeholder: account `acct-<n>`, organization
//! `org-a` or `org-b`.

use super::{APPROVED_MOVES, SETTING_VAR};
use crate::commands::profile::auto_switch::kit::State;
use crate::commands::profile::expected;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::identify::Account;
use crate::commands::profile::rotate::{TuneFlags, settings};
use crate::commands::profile::store::ProfileStore;
use crate::test_support::{EnvGuard, env_lock};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub const A: &str = "org-a";
pub const B: &str = "org-b";

pub fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

pub fn private(path: &Path, body: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

pub fn key(account: &str, org: &str) -> String {
    format!("login:{account}:{org}")
}

/// Every ordered pair among `keys`, sorted.
pub fn pairs_of(keys: &[String]) -> Vec<String> {
    let mut out: Vec<String> = keys
        .iter()
        .flat_map(|a| keys.iter().map(move |b| (a, b)))
        .filter(|(a, b)| a != b)
        .map(|(a, b)| format!("{a}>{b}"))
        .collect();
    out.sort();
    out
}

pub fn block(account: Option<&str>, org: Option<&str>) -> serde_json::Value {
    let mut b = serde_json::json!({"emailAddress": "person@example.com"});
    if let Some(a) = account {
        b["accountUuid"] = serde_json::json!(a);
    }
    if let Some(o) = org {
        b["organizationUuid"] = serde_json::json!(o);
    }
    b
}

pub struct Host {
    pub _tmp: tempfile::TempDir,
    pub home: PathBuf,
    pub store: ProfileStore,
}

/// A host with `$HOME/.claude.json` holding one other key and no account,
/// and an empty store.
pub fn host() -> Host {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let home = tmp.path().join("home");
    fs::create_dir_all(&home).unwrap();
    fs::set_permissions(&home, fs::Permissions::from_mode(0o700)).unwrap();
    private(&home.join(".claude.json"), r#"{"numStartups":1}"#);
    let store = ProfileStore::new(tmp.path().join("root"));
    fs::create_dir_all(store.root()).unwrap();
    fs::set_permissions(store.root(), fs::Permissions::from_mode(0o700)).unwrap();
    Host {
        _tmp: tmp,
        home,
        store,
    }
}

impl Host {
    pub fn dir(&self, name: &str) -> PathBuf {
        self.store.root().join(name)
    }

    /// Adds profile `name` signed in to `account` in `org`: its own
    /// `.claude.json` names the account, and its record is saved.
    pub fn profile(&self, name: &str, account: Option<&str>, org: Option<&str>) -> Account {
        self.store.add(&n(name)).unwrap();
        let b = block(account, org);
        let body = serde_json::json!({"oauthAccount": b.clone()}).to_string();
        private(&self.dir(name).join(".claude.json"), &body);
        let a = Account::from_block(&b).unwrap();
        let state = State::new(self.store.root()).unwrap();
        expected::record(&state, &n(name), &a).unwrap();
        a
    }

    /// Adds profile `name` with a saved record for `account` in `org` and
    /// no account in any config: its folder holds `config` as its
    /// `.claude.json` (one without `oauthAccount`) or, given `None`, no
    /// `.claude.json` at all. Only the record can name the account.
    pub fn record_only(&self, name: &str, account: &str, org: &str, config: Option<&str>) {
        self.store.add(&n(name)).unwrap();
        if let Some(body) = config {
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            assert!(v.get("oauthAccount").is_none() && v.get("knownAccounts").is_none());
            private(&self.dir(name).join(".claude.json"), body);
        }
        let a = Account::from_block(&block(Some(account), Some(org))).unwrap();
        let state = State::new(self.store.root()).unwrap();
        expected::record(&state, &n(name), &a).unwrap();
    }

    /// Marks `name` for overflow: a credit login.
    pub fn credit(&self, names: &[&str]) {
        let list: Vec<String> = names.iter().map(|n| format!("{n}:1")).collect();
        let body = format!("enabled=off\noverflow={}\n", list.join(","));
        private(&self.store.root().join(".auto-switch"), &body);
    }

    pub fn json(&self, dir: &Path) -> serde_json::Value {
        serde_json::from_slice(&fs::read(dir.join(".claude.json")).unwrap()).unwrap()
    }

    /// The sorted approved moves in `dir`'s `.claude.json`.
    pub fn moves(&self, dir: &Path) -> Vec<String> {
        let mut keys: Vec<String> = self.json(dir)[APPROVED_MOVES]
            .as_object()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        keys.sort();
        keys
    }

    /// `$HOME` and every profile folder that holds a `.claude.json`.
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut out = vec![self.home.clone()];
        for name in self.store.list().unwrap() {
            let d = self.dir(&name);
            if d.join(".claude.json").exists() {
                out.push(d);
            }
        }
        out
    }

    /// The numbers on each rotate log line that names [`APPROVED_MOVES`],
    /// after the folder's label.
    pub fn counts(&self) -> Vec<Vec<usize>> {
        self.approval_lines()
            .iter()
            .map(|line| line.rsplit_once(": ").map_or(line.as_str(), |(_, t)| t))
            .map(|text| {
                text.split(|c: char| !c.is_ascii_digit())
                    .filter(|s| !s.is_empty())
                    .map(|s| s.parse().unwrap())
                    .collect()
            })
            .collect()
    }

    /// The rotate log lines that name [`APPROVED_MOVES`], after their time.
    pub fn approval_lines(&self) -> Vec<String> {
        let log = self.store.root().join(".auto-switch.d/rotate/rotate.log");
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|l| l.contains(APPROVED_MOVES))
            .map(|l| l.split_once(' ').map_or(l, |(_, t)| t).to_string())
            .collect()
    }

    /// A rotator context with default settings: the approvals on.
    pub fn ctx(&self) -> Ctx {
        let s = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
        assert!(s.approve_account_moves);
        Ctx::new(self.store.clone(), self.home.clone(), s)
    }
}

/// Holds the environment lock with [`SETTING_VAR`] at `value`, or unset.
pub fn setting(value: Option<&str>) -> (EnvGuard, std::sync::MutexGuard<'static, ()>) {
    let lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::unset([SETTING_VAR]);
    if let Some(v) = value {
        g.assign(SETTING_VAR, v);
    }
    (g, lock)
}
