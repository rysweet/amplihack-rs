//! Issue #3702, fault 4: a swap whose line shows a finite target reading
//! writes its swap record from that reading. A target the gate accepted
//! without a fresh reading (`Unconfirmed`) had its record written from the
//! reading the decision held for it, which a newer held reading or the
//! gate's rejected set made unknown while the line showed the probe.
//!
//! The record is written by the real writer (`swap_record::after_swap`) on
//! a private profile root in a temporary folder. No login, rotator or usage
//! request is used. The tests assert on the record's fields, never on a
//! line's wording. Wired from `target_msg.rs`.

use super::super::super::ledger::{RotateLedger, RotateState};
use super::super::super::log::Sink;
use super::super::super::swap_record::{RotatorMove, after_swap};
use super::super::target_confirm::{Limit, Unconfirmed};
use super::super::target_seen::Seen;
use super::super::{Probed, Reading};
use super::line_reading;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::rotator_status::swap_record::{SWAP_FILE, SwapRecord};
use std::fs;
use std::os::unix::fs::PermissionsExt;

const T: i64 = 1_797_000_000;

fn n(s: &str) -> ProfileName {
    ProfileName::parse(s).unwrap()
}

fn read_at(session: f64, at: i64) -> Probed {
    Probed {
        reading: Reading::Measured {
            session,
            week: 54.0,
        },
        observed_at: Some(at),
        ..Probed::failed()
    }
}

/// `to` taken unread at the decision's one confirmation, its reading 0 minutes old.
fn accepted_unread(to: &ProfileName) -> Seen {
    let why = Unconfirmed::NotTried {
        limit: Limit::Confirmation,
        age: 0,
    };
    Seen {
        unconfirmed: Some((to.clone(), why)),
        ..Seen::default()
    }
}

/// The record `after_swap` writes for a swap `work -> to` with `used`, in a
/// private root whose ledger shows `to` live. `None` when none was written.
fn record(to: &ProfileName, used: &[(ProfileName, Reading)]) -> Option<SwapRecord> {
    let tmp = tempfile::tempdir().unwrap();
    fs::set_permissions(tmp.path(), fs::Permissions::from_mode(0o700)).unwrap();
    let rs = RotateState::new(tmp.path());
    rs.ensure().unwrap();
    let ledger = RotateLedger {
        live: Some(to.as_str().to_owned()),
        ..RotateLedger::default()
    };
    rs.save_ledger(&ledger).unwrap();
    let mut quiet = Sink::new(None, false, false);
    let work = n("work");
    after_swap(
        &rs,
        &mut quiet,
        &work,
        to,
        used,
        T - 30,
        T,
        (None, None),
        None,
        (None, 90),
        RotatorMove::None,
    );
    let raw = fs::read(rs.dir.join(SWAP_FILE)).ok()?;
    Some(serde_json::from_slice(&raw).unwrap())
}

#[test]
fn a_target_accepted_unread_behind_a_newer_held_reading_writes_the_reading_its_line_shows() {
    let k = n("k");
    let p = read_at(98.0, T - 40);
    let mut seen = accepted_unread(&k);
    // A reading of `k` newer than its probe is held: the decision's own
    // reading of it is unknown, while the line shows the probe.
    seen.extra.newest.insert(k.clone(), T - 10);
    let shown = line_reading(&seen, &k, &p);
    assert!(matches!(shown, Reading::Measured { session, .. } if session == 98.0));
    let others = [(k.clone(), Reading::Failed)];
    let used = seen.used(&others, Some(&[(k.clone(), p)]));
    assert_eq!(used, [(k.clone(), shown)]);
    let rec = record(&k, &used).expect("the swap record is written");
    assert_eq!((rec.reading.session, rec.reading.week), (98, 54));
    assert_eq!(rec.live_login, "k");
}

#[test]
fn a_target_accepted_unread_after_a_rejection_writes_the_reading_its_line_shows() {
    let k = n("k");
    let p = read_at(98.0, T - 40);
    let mut seen = accepted_unread(&k);
    seen.extra.rejected.insert(k.clone());
    let used = seen.used(
        &[(k.clone(), Reading::Failed)],
        Some(&[(k.clone(), p.clone())]),
    );
    assert_eq!(used, [(k.clone(), line_reading(&seen, &k, &p))]);
    let rec = record(&k, &used).expect("the swap record is written");
    assert_eq!(rec.reading.session, 98);
}

#[test]
fn a_target_whose_line_shows_no_figures_is_recorded_with_unknown_figures() {
    // Issue #3798: every cycle swap is recorded; unknown figures are 100.
    let k = n("k");
    let seen = accepted_unread(&k);
    let p = Probed::failed();
    assert_eq!(line_reading(&seen, &k, &p), Reading::Failed);
    let used = seen.used(&[(k.clone(), Reading::Failed)], Some(&[(k.clone(), p)]));
    let rec = record(&k, &used).expect("the swap record is written");
    assert_eq!((rec.reading.session, rec.reading.week), (100, 100));
    assert_eq!(rec.live_login, "k");
}

#[test]
fn a_confirmed_target_keeps_the_cycles_reading() {
    let (k, j) = (n("k"), n("j"));
    let seen = accepted_unread(&j);
    let read = Reading::Measured {
        session: 12.0,
        week: 30.0,
    };
    let used = seen.used(&[(k.clone(), read)], Some(&[(k.clone(), read_at(80.0, T))]));
    assert_eq!(used, [(k, read)]);
}
