//! Issue #3769: the ledger record of a pointer-only `profile switch`.
//!
//! Such a switch leaves `~/.claude` on the login it had, which is usually the
//! one that ran out. Its record must therefore claim neither capacity (the
//! limit-resume hook's `fresh_capacity`) nor room (the usage-limit wait's
//! `fresh_room`), and must keep the ALERT about that login. Both are read
//! through `amplihack_utils::rotator_status`, the reader those callers use.
//! The switch runs with `/proc` unscannable, where every credit login takes
//! the pointer-only path, so these cases run on every Unix.

use super::super::TuneFlags;
use super::super::cycle::Ctx;
use super::super::ledger::LastCycle;
use super::super::settings;
use super::super::switch::{Switched, switch_in};
use super::super::tests_swap::{Env, NOW, env, ino_at, json, n, private};
use super::POINTED;
use crate::commands::profile::auto_switch::kit::{FakeExchange, Liveness, now};
use amplihack_utils::rotator_status::{CycleStatus, parse_cycle};
use std::fs;
use std::path::Path;

const ALERT: &str = "no-capacity:work";

/// The rotator found `work`, the live login, out of room before the switch,
/// and stored its ALERT as a hard one or, with `advisory`, as the advisory
/// one (the ledger holds at most one of the two).
fn spent_home(e: &Env, advisory: bool) {
    let mut l = e.rs.load_ledger().unwrap().unwrap_or_default();
    if advisory {
        l.advisory_alert = Some(ALERT.into());
    } else {
        l.alert = Some(ALERT.into());
    }
    l.last_cycle = Some(LastCycle {
        at: NOW,
        measured_at: Some(NOW),
        outcome: "alerted".into(),
        overflow: None,
        live_room: Some(false),
    });
    e.rs.save_ledger(&l).unwrap();
}

fn switch(e: &Env, name: &str, scan: fn(&Path) -> Liveness) -> Switched {
    let s = settings::resolve(&TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(e.store.clone(), e.home.clone(), s);
    ctx.scan = scan;
    ctx.exchange = FakeExchange::working();
    match switch_in(ctx, &n(name)) {
        Ok(Ok(s)) => s,
        Ok(Err(f)) => panic!("unexpected partial failure: {}", f.what),
        Err(err) => panic!("unexpected refusal: {err}"),
    }
}

fn cycle(e: &Env) -> CycleStatus {
    let raw = fs::read(&e.rs.ledger).unwrap();
    parse_cycle(&raw, now()).expect("the hook reads the ledger the switch wrote")
}

#[test]
fn a_pointer_only_switch_claims_no_room_on_the_unchanged_login() {
    for advisory in [false, true] {
        let e = env();
        private(
            &e.root.join(".auto-switch"),
            "enabled=off\nthreshold=95\noverflow=spare\n",
        );
        spent_home(&e, advisory);
        let live = ino_at(&e.live());
        // A run on `$HOME/.claude` started waiting on its usage limit
        // before the switch.
        let wait_start = now() - 60;

        assert_eq!(
            switch(&e, "spare", |_| Liveness::Unsupported),
            Switched::PointedOnly(n("spare"))
        );
        assert_eq!(ino_at(&e.live()), live, "~/.claude keeps the spent login");

        let l = json(&e.rs.ledger);
        let last = &l["last_cycle"];
        assert_eq!(last["outcome"], POINTED, "{l}");
        assert!(
            last.get("measured_at").is_none(),
            "nothing was measured: {l}"
        );
        assert_eq!(last["live_room"], false, "{l}");
        let kept = if advisory { "advisory_alert" } else { "alert" };
        assert_eq!(l[kept], ALERT, "the ALERT on the spent login stays: {l}");

        let status = cycle(&e);
        assert_eq!(status.alert, !advisory);
        assert!(
            !status.has_capacity(),
            "not capacity for the limit-resume hook"
        );
        assert!(!status.says_room());
        for start in [wait_start, now() - 1, now()] {
            assert!(
                !status.fresh_capacity(start),
                "no resume onto the spent login (limit hit at {start}, advisory {advisory})"
            );
            assert!(
                !status.fresh_room(start),
                "no usage-limit wait ends on it (wait started at {start}, advisory {advisory})"
            );
        }
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_switch_that_moves_the_login_still_wakes_waits_from_before_it() {
    // Control for the case above: the same spent home and the same wait,
    // but the switch moves `spare` into `~/.claude`, so the record is
    // `switched`, clears the ALERT and is room for a wait that began
    // earlier (issue #1691).
    let e = env();
    spent_home(&e, false);
    let wait_start = now() - 60;
    assert!(matches!(
        switch(&e, "spare", |_| Liveness::Known(Default::default())),
        Switched::Moved { .. }
    ));
    let status = cycle(&e);
    assert_eq!(status.outcome.as_deref(), Some("switched"));
    assert!(!status.alert);
    assert!(status.fresh_capacity(wait_start));
    assert!(status.fresh_room(wait_start));
}
