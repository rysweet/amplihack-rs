//! Issue #3848 with #3392: the reads of one cycle, login by login.
//!
//! One `profile rotate` makes both reads these changes add. #3392 reads the
//! live login from the usage endpoint in every cycle, never from a stored
//! reading. #3848 takes a swap target only on a read made for the swap. The
//! two never fall on the same login, and neither is made twice: the live
//! login gets one request, the target one, and a candidate the decision did
//! not choose gets none while a stored reading ranks it.
//!
//! The case runs the real binary on the shared rotate fixture: a temporary
//! HOME and profile root, fake logins and the loopback usage stand-in, which
//! counts the direct usage requests for each login. No sleeps.

#![cfg(target_os = "linux")]

use crate::support::profile_rotate::*;

const PASSIVE_ENV: &str = "AMPLIHACK_PROFILE_USAGE_PASSIVE_MAX_AGE_SECS";

#[test]
fn issue_3848_one_cycle_reads_the_live_login_and_the_swap_target_once_each() {
    let f = Fixture::new();
    // Another host has used the live login almost to its limit.
    f.usage_direct("work", 99, 40);
    f.usage_direct("spare", 10, 20);
    f.usage_direct("extra", 50, 50);
    // This host's stored figures: low for the live login, and the
    // candidates as the endpoint gives them.
    f.passive(&[("work", 20, 40), ("spare", 10, 20), ("extra", 50, 50)]);
    let out = f
        .cmd(&["profile", "rotate"])
        .env(PASSIVE_ENV, "300")
        .output()
        .unwrap();
    assert_no_secrets(&out);
    assert!(out.status.success(), "{}", text(&out.stderr));
    assert_eq!(
        f.home_account(),
        "uuid-spare",
        "moved to the login with room"
    );
    assert_eq!(
        f.direct_usage_requests("work"),
        1,
        "the live login is read fresh once (#3392)"
    );
    assert_eq!(
        f.direct_usage_requests("spare"),
        1,
        "the target is read once, for the swap (#3848)"
    );
    assert_eq!(
        f.direct_usage_requests("extra"),
        0,
        "a candidate not chosen is ranked on its stored reading"
    );
}
