//! Issue #3916: every ordered pair of the known accounts, across
//! organizations and plan and credit logins, goes into the `.claude.json`
//! of every config folder: `$HOME` and each profile's own folder. An
//! account without a uuid or an organization is in no pair. A folder that
//! cannot be written does not stop the others, and each folder keeps its
//! own daily backup.

use super::claude_json_backup::{DIR as BACKUPS, PROFILES};
use super::tests_issue_3916_fixture::{A, B, Host, host, key, n, pairs_of, private, setting};
use super::{Skip, at_sign_in, folders, skip_line_in, sync};
use crate::commands::profile::rotate::ledger::RotateState;
use std::fs;
use std::os::unix::fs::PermissionsExt;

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
    sync(&rs, &h.store, &h.home, &[]);
    let account = h.profile("p5", Some("acct-5"), Some(B));
    at_sign_in(&h.store, &h.home, &account);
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
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
    for dir in h.folders() {
        let got = h.moves(&dir);
        assert_eq!(got, pairs_of(&keys), "{}", dir.display());
        assert!(!got.iter().any(|k| k.contains("acct-9") || k.contains('@')));
    }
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
    let only_known = serde_json::json!({"numStartups": 1, "knownAccounts": [
        {"accountUuid": "acct-7", "organizationUuid": A},
        {"accountUuid": "acct-1", "organizationUuid": A},
    ]});
    private(&h.home.join(".claude.json"), &only_known.to_string());
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
    keys.push(key("acct-7", A));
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
/// `acct-7`, and `sync` is given no extra account.
#[test]
fn an_account_only_a_profile_record_names_is_paired_everywhere() {
    let _env = setting(None);
    let h = host();
    let mut keys = fleet(&h);
    h.record_only("p6", "acct-6", A, Some(r#"{"numStartups":3}"#));
    h.record_only("p7", "acct-7", B, None);
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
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
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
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
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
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
    sync(&RotateState::new(h.store.root()), &h.store, &h.home, &[]);
    let rs = RotateState::new(h.store.root());
    let dated = |d: &std::path::Path| -> Vec<Vec<u8>> {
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
