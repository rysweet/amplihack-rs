//! Issue #3997, case C: a move onto the API-key profile needs an accepted
//! call on it in the same cycle, as a move onto a credit login does. An
//! exhausted key then stays out on every cycle that would move onto it,
//! and nothing is stored between cycles.
//!
//! The real `run_cycle` runs on the #1804 cycle fixture: `work` live and at
//! 100% of its session, `api-key` marked as the API-key profile, a private
//! HOME and profile root, the login check passing (`Ctx.key_check`), and
//! the accepted-call check a stub (`Ctx.call_check`) that counts its calls.
//! No `claude` starts and no request is made. The tests assert on the
//! outcome, the live login, the stub's calls and the saved ledger, and pin
//! no wording.

use super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::tests_issue_1804_cycle::{KEY, fx};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::CallAnswer;
use std::sync::Mutex;

/// What the stub answers, and the logins it was called on.
static ANSWER: Mutex<CallAnswer> = Mutex::new(CallAnswer::Declined);
static CALLED: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The stub's state is shared, so these tests run one at a time.
static SERIAL: Mutex<()> = Mutex::new(());

fn stub(_: &Ctx, who: &ProfileName, _live: bool, _: std::time::Duration) -> CallAnswer {
    CALLED.lock().unwrap().push(who.as_str().to_string());
    *ANSWER.lock().unwrap()
}

fn called() -> Vec<String> {
    std::mem::take(&mut *CALLED.lock().unwrap())
}

/// The keys older binaries stored their marks under.
const OLD_KEYS: [&str; 2] = ["overflow_blocked", "platform_block"];

#[cfg(target_os = "linux")]
#[test]
fn an_exhausted_key_stays_out_on_every_cycle_that_would_move_onto_it() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let f = fx();
    *ANSWER.lock().unwrap() = CallAnswer::Declined;
    called();
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(stub);
    for cycle in 1..=2 {
        let got = run_cycle(&mut c, Mode::Watch).unwrap();
        assert_ne!(
            got,
            CycleOutcome::Swapped,
            "cycle {cycle}: {:?}",
            f.logged()
        );
        assert_eq!(
            f.home_login(),
            Some(f.live),
            "cycle {cycle}: work stays live"
        );
        assert_eq!(
            called(),
            vec![KEY.to_string()],
            "cycle {cycle}: one call on the key"
        );
        let l = f.rs.load_ledger().unwrap().unwrap();
        assert_eq!(l.live.as_deref(), Some("work"), "cycle {cycle}");
    }
    let raw = std::fs::read_to_string(&f.rs.ledger).unwrap();
    for key in OLD_KEYS {
        assert!(!raw.contains(key), "the ledger stores no mark: {raw}");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_key_whose_call_is_accepted_is_moved_onto_after_one_call() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let f = fx();
    *ANSWER.lock().unwrap() = CallAnswer::Accepted;
    called();
    let mut c = f.ctx(|_| Ok("fake"));
    c.call_check = Some(stub);
    let got = run_cycle(&mut c, Mode::Watch).unwrap();
    assert_eq!(got, CycleOutcome::Swapped, "{:?}", f.logged());
    assert_eq!(f.home_login(), Some(f.key), "the key's login is live");
    assert_eq!(called(), vec![KEY.to_string()], "one call on the key");
}
