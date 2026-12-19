//! Issue #3988: the hand switch takes the credit link. A switch onto the
//! named fallback while a session runs on its folder takes the move in, and
//! a switch away from the linked fallback takes the move away. Without the
//! atomic exchange the old `session running` refusal stands.

use super::credit_link;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness};
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::settings::{self, CreditFallback};
use crate::commands::profile::rotate::switch::{Switched, switch_in};
use crate::commands::profile::rotate::tests_swap::{Env, env, ino_at, n};
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::MetadataExt;

/// A hand switch's context, as `switch_live` builds it, with `spare` named
/// as the fallback and a session seen on its folder.
fn switch(e: &Env, to: &str, exchange: bool) -> Result<Switched, ProfileError> {
    let s = settings::resolve(&super::super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.settings.credit_fallback = CreditFallback::named(&n("spare"));
    ctx.scan = |_| Liveness::Known(BTreeSet::from(["spare".to_string()]));
    ctx.exchange = if exchange {
        FakeExchange::working()
    } else {
        FakeExchange::absent()
    };
    match switch_in(ctx, &n(to)) {
        Ok(Ok(s)) => Ok(s),
        Ok(Err(f)) => panic!("unexpected partial failure: {}", f.what),
        Err(err) => Err(err),
    }
}

fn is_link(p: &std::path::Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

#[test]
fn the_named_setting_names_the_profile() {
    let f = CreditFallback::named(&n("spare"));
    assert!(f.is(&n("spare")));
    assert_eq!(f.name(), Some("spare"));
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_onto_the_fallback_with_a_session_leaves_a_link() {
    let e = env();
    let (plan, credit) = (
        ino_at(&e.live()).unwrap(),
        ino_at(&e.slot("spare")).unwrap(),
    );
    assert_eq!(
        switch(&e, "spare", true).unwrap(),
        Switched::Moved {
            from: n("work"),
            to: n("spare")
        }
    );
    assert_eq!(
        ino_at(&e.live()),
        Some(credit),
        "the host reads the credit login"
    );
    assert_eq!(
        ino_at(&e.slot("work")),
        Some(plan),
        "the plan login went home"
    );
    let p = e.slot("spare");
    assert!(is_link(&p), "the fallback's folder holds a link");
    assert_eq!(fs::read_link(&p).unwrap(), e.live());
    assert_eq!(
        fs::metadata(&p).unwrap().ino(),
        credit,
        "both read one file"
    );
    let rec = credit_link::load(&e.rs).unwrap().unwrap();
    assert!(rec.stands_for("spare"));
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(
        log.contains("credit link: spare folder links to the host sign-in"),
        "{log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn a_hand_switch_away_from_the_linked_fallback_ends_the_link() {
    let e = env();
    let (plan, credit) = (
        ino_at(&e.live()).unwrap(),
        ino_at(&e.slot("spare")).unwrap(),
    );
    switch(&e, "spare", true).unwrap();
    assert_eq!(
        switch(&e, "work", true).unwrap(),
        Switched::Moved {
            from: n("spare"),
            to: n("work")
        }
    );
    let p = e.slot("spare");
    assert!(!is_link(&p), "the credit login has its own name again");
    assert_eq!(ino_at(&p), Some(credit), "nothing was copied");
    assert_eq!(ino_at(&e.live()), Some(plan));
    // Widened: the switch onto `work` leaves its own link and record.
    assert!(
        is_link(&e.slot("work")),
        "the incoming folder holds the link"
    );
    assert_eq!(
        credit_link::load(&e.rs).unwrap().map(|r| r.profile),
        Some("work".to_string()),
        "the record names the incoming login"
    );
    let log = fs::read_to_string(&e.rs.log).unwrap_or_default();
    assert!(log.contains("credit link: ended for spare"), "{log}");
    assert!(
        log.contains("credit link: work folder links to the host sign-in"),
        "{log}"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn without_the_exchange_the_hand_switch_keeps_the_session_refusal() {
    let e = env();
    let before = (ino_at(&e.live()), ino_at(&e.slot("spare")));
    let err = switch(&e, "spare", false).unwrap_err().to_string();
    assert!(err.contains("(link not possible)"), "{err}");
    assert_eq!((ino_at(&e.live()), ino_at(&e.slot("spare"))), before);
    assert!(!is_link(&e.slot("spare")));
    assert_eq!(credit_link::load(&e.rs).unwrap(), None);
}
