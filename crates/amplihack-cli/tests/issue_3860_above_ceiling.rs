//! Issue #3860: when the live login has no room, no plan login is under
//! `--target-week-max` and no credit login is usable, the rotator takes the
//! plan login above the ceiling with the most room instead of staying. A
//! usable credit login still comes first, and a login under the ceiling is
//! always preferred over one above it.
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

/// Case B: as case A, with a usable credit login. The credit login comes
/// first. Every reading resets in three hours, so the plan logins are not
/// about to regain capacity.
#[test]
fn a_usable_credit_login_still_comes_before_an_above_ceiling_login() {
    let f = Fixture::new();
    f.add_logged_in("credits", 10, 10);
    f.ok(&["profile", "overflow", "add", "credits"]);
    let credits_ino = ino(&f.slot("credits"));
    assert!(credits_ino.is_some());
    f.usage_resetting("work", 100, 50, 3);
    f.usage_resetting("spare", 10, 97, 3);
    f.usage_resetting("extra", 10, 98, 3);
    f.usage_resetting("credits", 10, 10, 3);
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
