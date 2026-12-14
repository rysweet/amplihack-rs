//! Issue #3860: a plan login above `--target-week-max` that still has
//! session room and a week below 100% is weekly capacity. Off a spent live
//! login, when no plan login under the ceiling can take the work, the
//! rotator takes the one with the most room, before a credit login. A credit
//! login is the fallback only when no plan login has such room, and a login
//! under the ceiling is always preferred over one above it.
//!
//! End to end against the rotate fixture: a private HOME and profile root,
//! the stand-in `claude` and its canned `/usage` output, and one `profile
//! rotate` cycle. Each test asserts only which login is live afterwards, by
//! the inode in `~/.claude`, and that nothing secret was printed. No message
//! wording is asserted.

use crate::support::profile_rotate::*;

/// One `profile rotate` cycle with `flags`, which must succeed and print no
/// secret.
fn cycle(f: &Fixture, flags: &[&str]) {
    let mut args = vec!["profile", "rotate"];
    args.extend_from_slice(flags);
    let out = f.run(&args);
    assert!(
        out.status.success(),
        "{}\n{}",
        text(&out.stdout),
        text(&out.stderr)
    );
    assert_no_secrets(&out);
}

/// Case A: the live login is spent, both other plan logins are above the
/// ceiling with some room, and no credit login exists. The cycle moves to
/// the one with the most room.
#[test]
fn a_spent_live_login_moves_to_the_above_ceiling_login_with_the_most_room() {
    let f = Fixture::new();
    f.usage("work", 100, 50);
    f.usage("spare", 10, 97);
    f.usage("extra", 10, 98);
    cycle(&f, &[]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.spare_ino),
        "spare is live\n{}",
        f.log()
    );
}

/// A fleet with a usable credit login, the spent live login `work`, and
/// `spare` and `extra` above the default ceiling of 95% at `session`% of
/// their sessions. Every reading resets in three hours, so no plan login is
/// about to regain capacity. Returns the credit login's inode.
fn credit_fleet(f: &Fixture, session: u32) -> Option<u64> {
    f.add_logged_in("credits", 10, 10);
    f.ok(&["profile", "overflow", "add", "credits"]);
    let credits_ino = ino(&f.slot("credits"));
    assert!(credits_ino.is_some());
    f.usage_resetting("work", 100, 50, 3);
    f.usage_resetting("spare", session, 97, 3);
    f.usage_resetting("extra", session, 98, 3);
    f.usage_resetting("credits", 10, 10, 3);
    credits_ino
}

/// Case B: as case A, with a usable credit login. The plan logins above the
/// ceiling have session room, so they are weekly capacity and come first:
/// the cycle takes the one with the most room.
#[test]
fn a_plan_login_above_the_ceiling_with_session_room_comes_before_credits() {
    let f = Fixture::new();
    credit_fleet(&f, 10);
    cycle(&f, &[]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.spare_ino),
        "spare is live\n{}",
        f.log()
    );
}

/// Case B2: the same, with no plan login that has session room: both are at
/// 84% of their sessions, short of the default `--session-at 85` less the
/// default `--margin 5`. The cycle takes the credit login.
#[test]
fn with_no_plan_login_with_session_room_the_credit_login_is_taken() {
    let f = Fixture::new();
    let credits_ino = credit_fleet(&f, 84);
    cycle(&f, &[]);
    assert_eq!(
        ino(&f.home_login()),
        credits_ino,
        "the credit login is live\n{}",
        f.log()
    );
}

/// Case C: one login under the ceiling and one above it with more room. The
/// login under the ceiling is taken.
#[test]
fn a_login_under_the_ceiling_beats_one_above_it_with_more_room() {
    let f = Fixture::new();
    f.usage("work", 100, 50);
    f.usage("spare", 75, 20);
    f.usage("extra", 10, 65);
    cycle(&f, &["--target-week-max", "60"]);
    assert_eq!(
        ino(&f.home_login()),
        Some(f.spare_ino),
        "spare is live\n{}",
        f.log()
    );
}
