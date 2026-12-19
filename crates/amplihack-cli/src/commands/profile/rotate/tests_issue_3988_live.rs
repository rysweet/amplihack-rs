//! Issue #3988: while the rotator's recorded credit link stands, the
//! fallback's folder holds no login of its own, so `default_live::detect`
//! names it live from the ledger. Before this, the link counted as an own
//! login: the live profile was not detected, and each watch cycle printed
//! that the login in ~/.claude changed while it was probed and kept no
//! usage reading for it. Any other link still counts as an own login.

use super::credit_link_move::LINK_IN;
use crate::commands::profile::default_live::{OWN_LOGIN_WARNING, detect};
use crate::commands::profile::rotate::swap::{Source, swap};
use crate::commands::profile::rotate::tests_swap::{Env, NOW, env, n};
use std::fs;

fn link_in(e: &Env) {
    LINK_IN.with(|c| *c.borrow_mut() = Some(n("spare")));
    let out = swap(
        &e.store,
        &e.rs,
        &e.home,
        Source::Profile(n("work")),
        &n("spare"),
        NOW,
    );
    LINK_IN.with(|c| *c.borrow_mut() = None);
    assert_eq!(out.unwrap(), n("work"));
}

fn live_named(e: &Env, name: &str) {
    let mut l = e.rs.load_ledger().unwrap().unwrap_or_default();
    l.live = Some(name.to_string());
    e.rs.save_ledger(&l).unwrap();
}

#[test]
fn the_recorded_link_is_not_a_login_of_its_own() {
    let e = env();
    link_in(&e);
    live_named(&e, "spare");
    let (live, warning) = detect(&e.store, Some(&e.home));
    assert_eq!(warning, None);
    assert_eq!(live.map(|l| l.name), Some(n("spare")));
}

#[test]
fn another_link_at_the_fallbacks_path_is_still_its_own_login() {
    let e = env();
    link_in(&e);
    live_named(&e, "spare");
    let p = e.root.join("spare/.credentials.json");
    // Made under another name while the recorded link still stands, so the
    // new link cannot take the recorded link's freed inode number, then
    // renamed over it.
    let tmp = e.root.join("spare/.credentials.json.other-link");
    std::os::unix::fs::symlink(e.home.join(".claude/.credentials.json"), &tmp).unwrap();
    fs::rename(&tmp, &p).unwrap();
    let (live, warning) = detect(&e.store, Some(&e.home));
    assert_eq!(live, None);
    assert_eq!(warning, Some(OWN_LOGIN_WARNING));
}
