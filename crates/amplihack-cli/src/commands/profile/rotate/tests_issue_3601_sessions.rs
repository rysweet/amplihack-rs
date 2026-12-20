//! The cycle observes and revalidates against one private process table.
//! Helpers leave credit available; genuine sessions protect its login.

use super::*;
use crate::commands::profile::probe_sandbox::PROBE_CHILD_ENV;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use std::io::Write;

fn reading(full: bool) -> Probed {
    let session = if full { 100.0 } else { 10.0 };
    let reset = Some(clock() + 86_400);
    Probed {
        reading: if full {
            Reading::Exhausted {
                session: Some(session),
                week: Some(30.0),
            }
        } else {
            Reading::Measured {
                session,
                week: 30.0,
            }
        },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: 30.0,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

/// One cycle through the real process scan. Issue #3988: on a host that
/// can make a link (`linkable`), no session keeps a profile out; one that
/// cannot also cannot swap.
fn cycle(f: &Fleet, linkable: bool) -> CycleOutcome {
    use crate::commands::profile::auto_switch::kit::FakeExchange;
    run_tuned(
        f,
        reporter(),
        reading(true),
        &[("spare", reading(true)), ("credit", reading(false))],
        &[],
        Mode::Watch,
        &|ctx| {
            ctx.scan = scan_system;
            ctx.exchange = if linkable {
                FakeExchange::working()
            } else {
                FakeExchange::absent()
            };
        },
    )
}

#[test]
fn a_probe_or_command_helper_leaves_credit_eligible_through_the_swap() {
    for probe in [false, true] {
        let f = fleet(&["credit"], &[]);
        f.mark_overflow("credit");
        f.block("work", "spend_limit", clock() + 86_400);
        let t = Table::new();
        if probe {
            t.process(
                &f,
                PID,
                "claude",
                &["claude", "-p", "/usage", "--no-session-persistence"],
                "credit",
            );
            let mut env = fs::OpenOptions::new()
                .append(true)
                .open(t.root.join(format!("{PID}/environ")))
                .unwrap();
            write!(env, "{PROBE_CHILD_ENV}=1\0").unwrap();
        } else {
            t.process(
                &f,
                PID,
                "amplihack",
                &["amplihack", "profile", "usage"],
                "credit",
            );
        }
        let _proc = override_proc_root(&t.root);
        let snap = snap_of(&scanning(&f));
        assert!(!running(&snap, "credit"));
        assert!(snap.candidates.contains(&name("credit")));
        assert_eq!(cycle(&f, true), CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("credit"));
        let ledger = f.e.rs.load_ledger().unwrap().unwrap();
        assert_eq!(ledger.last_cycle.unwrap().overflow.as_deref(), Some("in"));
    }
}

#[test]
fn a_genuine_session_excludes_credit_and_preserves_the_blocked_live_login() {
    for argv in [
        &["claude", "--resume"][..],
        &["claude", "-p", "Complete the work."][..],
    ] {
        let f = fleet(&["credit"], &[]);
        f.mark_overflow("credit");
        f.block("work", "spend_limit", clock() + 86_400);
        let t = Table::new();
        t.process(&f, PID, "claude", argv, "credit");
        let _proc = override_proc_root(&t.root);
        assert!(running(&snap_of(&scanning(&f)), "credit"));
        assert_eq!(cycle(&f, false), CycleOutcome::Alerted, "{}", f.log());
        assert!(f.live_is("work"));
        let ledger = f.e.rs.load_ledger().unwrap().unwrap();
        assert!(ledger.overflow_blocked.contains_key("work"));
        assert_ne!(ledger.last_cycle.unwrap().overflow.as_deref(), Some("in"));
    }
}

/// Issue #3988: on a host that can make a link, the same session keeps
/// nothing out; the move onto credit leaves a link in its folder.
#[test]
fn a_genuine_session_on_a_linkable_host_takes_the_link() {
    let f = fleet(&["credit"], &[]);
    f.mark_overflow("credit");
    f.block("work", "spend_limit", clock() + 86_400);
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "credit");
    let _proc = override_proc_root(&t.root);
    assert_eq!(cycle(&f, true), CycleOutcome::Swapped, "{}", f.log());
    assert!(f.live_is("credit"));
    assert!(crate::commands::profile::rotate::swap_check::credit_linked(
        &f.e.root.join("credit").join(".credentials.json")
    ));
}
