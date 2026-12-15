//! Issue #3916: every ordered pair of the known accounts, across
//! organizations and plan and credit logins, goes into the `.claude.json`
//! of every config folder: `$HOME` and each profile's own folder. An
//! account without a uuid or an organization is in no pair. A folder that
//! cannot be written does not stop the others, and each folder keeps its
//! own daily backup.

use super::claude_json_backup::{DIR as BACKUPS, PROFILES};
use super::tests_issue_3916_fixture::{A, B, Host, host, key, n, pairs_of, private, setting};
use super::{
    APPROVED_MOVES, BEFORE_REPLACE, Skip, SkipLog, at_sign_in, config_keys, folders, skip_line_in,
    sync,
};
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::{ProfileCommands, run_profile};
use crate::test_support::EnvGuard;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// Four profiles over two organizations, two of them credit logins.
fn fleet(h: &Host) -> Vec<String> {
    h.profile("p1", Some("acct-1"), Some(A));
    h.profile("p2", Some("acct-2"), Some(A));
    h.profile("p3", Some("acct-3"), Some(B));
    h.profile("p4", Some("acct-4"), Some(B));
    h.credit(&["p2", "p4"]);
    vec![
        key("acct-1", A),
        key("acct-2", A),
        key("acct-3", B),
        key("acct-4", B),
    ]
}

#[test]
fn a_new_account_signed_in_is_paired_both_ways_in_every_folder() {
    let _env = setting(None);
    let h = host();
    let mut keys = fleet(&h);
    let rs = RotateState::new(h.store.root());
    sync(&rs, &h.store, &h.home, &SkipLog::default());
    h.profile("p5", Some("acct-5"), Some(B));
    at_sign_in(&h.store, &h.home);
    keys.push(key("acct-5", B));
    let want = pairs_of(&keys);
    assert_eq!(want.len(), 5 * 4);
    let dirs = h.folders();
    assert_eq!(dirs.len(), 6, "$HOME and five profile folders");
    for dir in &dirs {
        let got = h.moves(dir);
        assert_eq!(got, want, "{}", dir.display());
        let new = key("acct-5", B);
        assert!(got.contains(&format!("{new}>{}", key("acct-1", A))));
        assert!(got.contains(&format!("{}>{new}", key("acct-1", A))));
    }
    assert_eq!(h.json(&h.home)["numStartups"], serde_json::json!(1));
}

#[test]
fn an_account_without_a_uuid_or_an_organization_is_in_no_pair() {
    let _env = setting(None);
    let h = host();
    let keys = fleet(&h);
    h.profile("mail", None, Some(A));
    h.profile("noorg", Some("acct-9"), None);
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    for dir in h.folders() {
        let got = h.moves(&dir);
        assert_eq!(got, pairs_of(&keys), "{}", dir.display());
        assert!(!got.iter().any(|k| k.contains("acct-9") || k.contains('@')));
    }
}

/// `knownAccounts` with the key names a host's Claude Code writes and
/// made-up values: an object keyed by the bare account uuid, each value with
/// `emailAddress` and `organizations`, an object keyed by organization uuid
/// with a string value. `acct-7` is in two organizations.
fn known_accounts() -> serde_json::Value {
    serde_json::json!({
        "acct-7": {"emailAddress": "person@example.com",
            "organizations": {A: "First", B: "Second"}},
        "acct-1": {"emailAddress": "person@example.com",
            "organizations": {A: "First"}},
    })
}

#[test]
fn each_known_account_gives_one_key_for_each_of_its_organizations() {
    let mut known = known_accounts();
    known["acct-8"] = serde_json::json!({"emailAddress": "person@example.com"});
    known["acct-9"] = serde_json::json!({"organizations": {}});
    known["person@example.com"] = serde_json::json!({"organizations": {A: "First"}});
    known["acct-6"] = serde_json::json!({"organizations": {"org:c": "Third"}});
    let got = config_keys(&serde_json::json!({"knownAccounts": known}));
    assert_eq!(
        got,
        vec![key("acct-1", A), key("acct-7", A), key("acct-7", B)]
    );
}

/// Operator guidance on #3916: the set is the union of the profiles' own
/// records and the accounts any config already knows. An account only a
/// config lists in `knownAccounts` is paired with the profiles' accounts.
/// Each fleet profile's own `.claude.json` names its account in
/// `oauthAccount`, so this test does not show the record path alone;
/// [`an_account_only_a_profile_record_names_is_paired_everywhere`] does.
#[test]
fn records_and_known_accounts_of_any_config_are_paired_together() {
    let _env = setting(None);
    let h = host();
    let mut keys = fleet(&h);
    let only_known = serde_json::json!({"numStartups": 1, "knownAccounts": known_accounts()});
    private(&h.home.join(".claude.json"), &only_known.to_string());
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    keys.push(key("acct-7", A));
    keys.push(key("acct-7", B));
    let want = pairs_of(&keys);
    for dir in h.folders() {
        assert_eq!(h.moves(&dir), want, "{}", dir.display());
    }
    let unlisted = key("acct-3", B);
    assert!(want.contains(&format!("{unlisted}>{}", key("acct-7", A))));
}

/// Operator guidance on #3916: a profile whose account no config names,
/// in `oauthAccount` or `knownAccounts`, is still paired with every other
/// account in every config folder. `p6` has a `.claude.json` that names no
/// account; `p7` has none. Only their saved records name `acct-6` and
/// `acct-7`.
#[test]
fn an_account_only_a_profile_record_names_is_paired_everywhere() {
    let _env = setting(None);
    let h = host();
    let mut keys = fleet(&h);
    h.record_only("p6", "acct-6", A, Some(r#"{"numStartups":3}"#));
    h.record_only("p7", "acct-7", B, None);
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    keys.push(key("acct-6", A));
    keys.push(key("acct-7", B));
    let want = pairs_of(&keys);
    assert_eq!(want.len(), 6 * 5);
    let dirs = h.folders();
    assert_eq!(dirs.len(), 6, "$HOME, p1 to p4 and p6");
    for dir in &dirs {
        let got = h.moves(dir);
        assert_eq!(got, want, "{}", dir.display());
        for (only, other) in [("acct-6", A), ("acct-7", B)] {
            let only = key(only, other);
            for k in keys.iter().filter(|k| **k != only) {
                assert!(got.contains(&format!("{only}>{k}")), "{}", dir.display());
                assert!(got.contains(&format!("{k}>{only}")), "{}", dir.display());
            }
        }
    }
    assert_eq!(h.json(&h.dir("p6"))["numStartups"], serde_json::json!(3));
    assert!(!h.dir("p7").join(".claude.json").exists());
}

#[test]
fn a_folder_that_cannot_be_written_does_not_stop_the_others() {
    let _env = setting(None);
    let h = host();
    let keys = fleet(&h);
    let open = h.dir("p2").join(".claude.json");
    fs::set_permissions(&open, fs::Permissions::from_mode(0o666)).unwrap();
    let before = fs::read(&open).unwrap();
    private(&h.dir("p3").join(".claude.json"), "not JSON");
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    assert_eq!(fs::read(&open).unwrap(), before, "others may write it");
    for dir in [h.home.clone(), h.dir("p1"), h.dir("p4")] {
        assert_eq!(h.moves(&dir), pairs_of(&keys), "{}", dir.display());
    }
    let lines = h.approval_lines();
    assert!(lines.contains(&skip_line_in(Some(&n("p2")), Skip::Unsafe)));
    assert!(lines.contains(&skip_line_in(Some(&n("p3")), Skip::Home)));
    assert_eq!(h.counts().iter().filter(|c| c[..] == [12, 0]).count(), 3);
}

#[test]
fn a_missing_config_file_is_not_made() {
    let _env = setting(None);
    let h = host();
    let keys = fleet(&h);
    h.store.add(&n("unused")).unwrap();
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    assert!(!h.dir("unused").join(".claude.json").exists());
    assert_eq!(h.moves(&h.home), pairs_of(&keys));
}

#[test]
fn each_folder_keeps_its_own_daily_backup() {
    let _env = setting(None);
    let h = host();
    fleet(&h);
    let home_before = fs::read(h.home.join(".claude.json")).unwrap();
    let p1_before = fs::read(h.dir("p1").join(".claude.json")).unwrap();
    sync(
        &RotateState::new(h.store.root()),
        &h.store,
        &h.home,
        &SkipLog::default(),
    );
    let rs = RotateState::new(h.store.root());
    let dated = |d: &Path| -> Vec<Vec<u8>> {
        fs::read_dir(d)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.is_file())
            .map(|p| fs::read(p).unwrap())
            .collect()
    };
    let base = rs.dir.join(BACKUPS);
    assert_eq!(dated(&base), vec![home_before]);
    assert_eq!(dated(&base.join(PROFILES).join("p1")), vec![p1_before]);
    for p in ["p2", "p3", "p4"] {
        assert_eq!(dated(&base.join(PROFILES).join(p)).len(), 1, "{p}");
    }
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    let each = ["p1", "p2", "p3", "p4"].map(|p| base.join(PROFILES).join(p));
    for dir in each.iter().chain([&base]) {
        assert_eq!(mode(dir), 0o700, "{}", dir.display());
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_file() {
                assert_eq!(mode(&p), 0o600, "{}", p.display());
            }
        }
    }
}

#[test]
fn removing_a_profile_removes_its_backups_and_no_others() {
    let _env = setting(None);
    let h = host();
    fleet(&h);
    let rs = RotateState::new(h.store.root());
    sync(&rs, &h.store, &h.home, &SkipLog::default());
    let base = rs.dir.join(BACKUPS);
    assert!(base.join(PROFILES).join("p1").is_dir());
    let mut g = EnvGuard::set([("HOME", h.home.to_str().unwrap())]);
    g.assign("AMPLIHACK_CLAUDE_PROFILE_ROOT", h.store.root());
    let remove = ProfileCommands::Remove {
        name: "p1".into(),
        yes: true,
    };
    run_profile(remove).unwrap();
    assert!(!h.dir("p1").exists());
    assert!(!base.join(PROFILES).join("p1").exists());
    assert!(base.join(PROFILES).join("p2").is_dir());
    assert!(
        fs::read_dir(&base).unwrap().count() > 1,
        "$HOME's backup stays"
    );
}

/// Another process's write to `p1`'s file, after it was read for the
/// replace.
fn written_by_another(dir: &Path) {
    if dir.file_name().is_some_and(|n| n == "p1") {
        let path = dir.join(".claude.json");
        let mut v: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        v["writtenMeanwhile"] = serde_json::json!(42);
        private(&path, &v.to_string());
    }
}

/// Clears [`BEFORE_REPLACE`] when dropped, a failed test included.
struct Seam;

impl Drop for Seam {
    fn drop(&mut self) {
        BEFORE_REPLACE.with(|s| s.set(None));
    }
}

#[test]
fn a_write_between_the_read_and_the_replace_is_kept_and_the_next_pass_adds_the_pairs() {
    let _env = setting(None);
    let h = host();
    let keys = fleet(&h);
    let rs = RotateState::new(h.store.root());
    let skips = SkipLog::default();
    {
        BEFORE_REPLACE.with(|s| s.set(Some(written_by_another)));
        let _seam = Seam;
        sync(&rs, &h.store, &h.home, &skips);
    }
    let p1 = h.dir("p1");
    assert_eq!(h.json(&p1)["writtenMeanwhile"], serde_json::json!(42));
    assert!(h.json(&p1).get(APPROVED_MOVES).is_none(), "left alone");
    assert_eq!(h.moves(&h.dir("p2")), pairs_of(&keys), "others are written");
    let changed = skip_line_in(Some(&n("p1")), Skip::Changed);
    assert!(h.approval_lines().contains(&changed));
    sync(&rs, &h.store, &h.home, &skips);
    assert_eq!(h.json(&p1)["writtenMeanwhile"], serde_json::json!(42));
    assert_eq!(h.moves(&p1), pairs_of(&keys));
}

#[test]
fn a_folders_skip_is_logged_when_it_starts_or_changes_and_not_at_every_pass() {
    let _env = setting(None);
    let h = host();
    fleet(&h);
    let file = h.dir("p1").join(".claude.json");
    let good = fs::read_to_string(&file).unwrap();
    let rs = RotateState::new(h.store.root());
    let skips = SkipLog::default();
    let pass = |body: &str| {
        private(&file, body);
        sync(&rs, &h.store, &h.home, &skips);
        sync(&rs, &h.store, &h.home, &skips);
        let p1 = [Skip::Home, Skip::Moves].map(|s| skip_line_in(Some(&n("p1")), s));
        let lines = h.approval_lines();
        p1.map(|want| lines.iter().filter(|l| **l == want).count())
    };
    assert_eq!(pass("not JSON"), [1, 0]);
    assert_eq!(pass(r#"{"approvedAccountMoves":[1]}"#), [1, 1], "changed");
    assert_eq!(pass(&good), [1, 1], "written");
    let again = pass(r#"{"approvedAccountMoves":[1]}"#);
    assert_eq!(again, [1, 2], "the same cause, back after a good pass");
}

#[test]
fn a_folder_reached_twice_is_listed_once() {
    let h = host();
    fleet(&h);
    let got = folders(&h.store, &h.home);
    assert_eq!(got.len(), 5);
    let mut dirs: Vec<_> = got
        .iter()
        .map(|f| f.dir().canonicalize().unwrap())
        .collect();
    dirs.sort();
    dirs.dedup();
    assert_eq!(dirs.len(), 5);
    let as_root = folders(&h.store, &h.dir("p1"));
    assert_eq!(
        as_root.len(),
        4,
        "$HOME that is a profile folder counts once"
    );
}
