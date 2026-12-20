//! Synthetic login fixtures exercise normal and interrupted swap completion.
use super::LiveCredentials;
use crate::commands::profile::rotate::ledger::{Phase, for_older_readers, refused_field};
use crate::commands::profile::rotate::swap::RecoverOutcome;
use crate::commands::profile::rotate::tests_swap::{env, ino_at, private};
use std::fs;
use std::os::unix::fs::MetadataExt;

#[test]
fn completed_swap_retains_the_incoming_inode_and_owner() {
    let e = env();
    let dev = fs::symlink_metadata(e.slot("spare")).unwrap().dev();
    e.swap().unwrap();
    let l = e.rs.load_ledger().unwrap().unwrap();
    assert_eq!(
        l.live_credentials,
        Some(LiveCredentials {
            profile: "spare".into(),
            dev,
            ino: e.t,
        })
    );
    e.assert_finished();
    assert_eq!(for_older_readers(&l, false), l);
    assert!(for_older_readers(&l, true).live_credentials.is_none());
}

#[test]
fn every_post_exchange_phase_retains_the_journalled_inode() {
    for phase in [Phase::J0, Phase::S1, Phase::S2, Phase::S3, Phase::S4] {
        let e = env();
        let j = e.journal(phase);
        e.rs.save_journal(&j).unwrap();
        e.exchanged();
        if matches!(phase, Phase::S2 | Phase::S3 | Phase::S4) {
            fs::rename(e.slot("spare"), e.slot("work")).unwrap();
        }
        assert!(matches!(
            e.recover().unwrap(),
            RecoverOutcome::RolledForward { .. }
        ));
        let proof =
            e.rs.load_ledger()
                .unwrap()
                .unwrap()
                .live_credentials
                .unwrap();
        assert_eq!(proof.profile, "spare", "{phase:?}");
        assert_eq!(proof.ino, j.target_ino, "{phase:?}");
        assert_eq!(Some(proof.dev), j.target_dev, "{phase:?}");
        e.assert_recovered();
    }
}

#[test]
fn interrupted_swap_does_not_claim_a_replacement_inode_as_the_installed_file() {
    let e = env();
    e.rs.save_journal(&e.journal(Phase::S1)).unwrap();
    e.exchanged();
    let body = fs::read_to_string(e.live()).unwrap();
    fs::rename(e.live(), e.root.join("original-incoming")).unwrap();
    private(&e.live(), &body);
    let replacement = ino_at(&e.live()).unwrap();
    assert_ne!(replacement, e.t);
    assert!(matches!(
        e.recover().unwrap(),
        RecoverOutcome::RolledForward { .. }
    ));
    assert_eq!(ino_at(&e.live()), Some(replacement));
    assert!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .live_credentials
            .is_none()
    );
}

#[test]
fn missing_or_mismatched_device_proof_never_creates_ledger_provenance() {
    for legacy in [true, false] {
        let e = env();
        let mut j = e.journal(Phase::S1);
        j.target_dev = if legacy {
            None
        } else {
            Some(j.target_dev.unwrap().wrapping_add(1))
        };
        e.rs.save_journal(&j).unwrap();
        e.exchanged();
        assert!(matches!(
            e.recover().unwrap(),
            RecoverOutcome::RolledForward { .. }
        ));
        assert!(
            e.rs.load_ledger()
                .unwrap()
                .unwrap()
                .live_credentials
                .is_none()
        );
    }
}

#[test]
fn rollback_does_not_manufacture_proof_for_the_outgoing_login() {
    let e = env();
    e.rs.save_journal(&e.journal(Phase::J0)).unwrap();
    assert!(matches!(
        e.recover().unwrap(),
        RecoverOutcome::RolledBack { .. }
    ));
    assert!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .live_credentials
            .is_none()
    );
    e.assert_unchanged();
}

#[test]
fn legacy_ledger_is_readable_without_proof_and_invalid_proof_is_refused() {
    let e = env();
    let original = fs::read_to_string(&e.rs.ledger).unwrap();
    assert!(
        e.rs.load_ledger()
            .unwrap()
            .unwrap()
            .live_credentials
            .is_none()
    );
    for proof in [
        serde_json::json!({"profile":"../escape", "dev":1, "ino":2}),
        serde_json::json!({"profile":"work", "dev":1, "ino":0}),
        serde_json::json!({"profile":"work", "ino":2}),
    ] {
        let mut v: serde_json::Value = serde_json::from_str(&original).unwrap();
        v["live_credentials"] = proof;
        private(&e.rs.ledger, &v.to_string());
        let before = fs::read(&e.rs.ledger).unwrap();
        assert!(e.rs.load_ledger().is_err());
        assert_eq!(fs::read(&e.rs.ledger).unwrap(), before);
    }
}

#[test]
fn invalid_needs_sign_in_is_refused_without_disclosing_or_changing_stored_values() {
    let e = env();
    let original = fs::read_to_string(&e.rs.ledger).unwrap();
    for (name, ino, nanos) in [
        ("../PRIVATE-PROFILE", 2, 0),
        ("work", 0, 0),
        ("work", 2, -1),
        ("work", 2, 1_000_000_000),
    ] {
        let mut value: serde_json::Value = serde_json::from_str(&original).unwrap();
        value["needs_sign_in"] = serde_json::json!({
            name: {"dev": 1, "ino": ino, "size": 42, "modified": [123, nanos]}
        });
        private(&e.rs.ledger, &value.to_string());
        let before = fs::read(&e.rs.ledger).unwrap();
        let error = e.rs.load_ledger().unwrap_err();
        assert_eq!(refused_field(&error), Some("invalid needs_sign_in"));
        assert_eq!(
            error.to_string(),
            "rotate state is inconsistent: rotate ledger: invalid needs_sign_in"
        );
        assert_eq!(fs::read(&e.rs.ledger).unwrap(), before);
    }
}

#[test]
fn issue_3808_invalid_display_observation_is_refused_without_disclosing_stored_values() {
    let e = env();
    let original = fs::read_to_string(&e.rs.ledger).unwrap();
    for (ino, nanos) in [(0, 0), (2, -1), (2, 1_000_000_000)] {
        let mut value: serde_json::Value = serde_json::from_str(&original).unwrap();
        value["ended_observation"] = serde_json::json!({
            "dev": 1, "ino": ino, "size": 42, "modified": [123, nanos]
        });
        private(&e.rs.ledger, &value.to_string());
        let before = fs::read(&e.rs.ledger).unwrap();
        let error = e.rs.load_ledger().unwrap_err();
        assert_eq!(refused_field(&error), Some("invalid ended_observation"));
        assert_eq!(
            error.to_string(),
            "rotate state is inconsistent: rotate ledger: invalid ended_observation"
        );
        assert_eq!(fs::read(&e.rs.ledger).unwrap(), before);
    }
}
