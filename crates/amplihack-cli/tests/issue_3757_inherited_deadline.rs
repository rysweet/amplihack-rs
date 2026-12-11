//! Issue #3757: a full login's wait that reaches the deadline it kept from
//! the wait it replaced ends `inherited deadline`, not `reset reached`.
//!
//! When the rotator swaps a step's `~/.claude` onto a login that is also full
//! and has no recorded reset, the step's new wait keeps the deadline of the
//! wait it replaced (issue #3754). Nothing records room on that login at that
//! deadline, so the end reason says where the deadline came from. The step
//! still retries once, and a limit on that retry is not a re-entry after a
//! wrong signal, so no `reentered` line is written.
//!
//! The contrast: the same swap with a block recorded on the new login that
//! ends before the replaced deadline. That deadline is the login's own, the
//! wait ends `reset reached`, and a limit on the retry is a re-entry.
//!
//! The harness is issue #3754's: a private fixture HOME, a stand-in rotator
//! that writes the rotate ledger and swap record privately and by rename,
//! a sped-up test clock, and stages fired by lines the step writes, never by
//! a delay. Assertions read `key=value` fields, event tokens, call counts and
//! the exit status, never wording.

#![cfg(unix)]

use crate::issue_1618_fixture::{Fixture, describe};
use crate::issue_1618_wait_profiles::with_profiles;
use crate::issue_1801_capacity_wait::real_now;
use crate::issue_3754_swap_ends_wait::{
    Line, On, Stage, ends, home_step, recipe_lines, replace, run_on_lines, session_message, starts,
    stderr_lines, swap, swap_record,
};
use std::path::{Path, PathBuf};
use std::process::Output;

fn events<'a>(lines: &'a [Line], event: &str) -> Vec<&'a Line> {
    lines.iter().filter(|l| l.event == event).collect()
}

/// The swap onto Y: it read 95%, above `--session-at`, so the rotator
/// records no room for it.
fn full_swap(profiles: &Path) {
    swap(profiles, "Y", "swapped", None, false, (95, 40), None);
}

/// The same swap with a block on Y recorded in the rotate ledger, ending
/// `ends_in` seconds from now: a reset of Y's own that the ledger records.
fn full_swap_with_block(profiles: &Path, ends_in: i64) {
    swap_record(profiles, "Y", 95, 40, None);
    let at = real_now();
    let until = at + ends_in;
    replace(
        profiles,
        "ledger.json",
        &format!(
            r#"{{"version":1,"live":"Y","alert":null,"last_cycle":{{"at":{at},"measured_at":{at},"outcome":"swapped","live_room":false}},"overflow_blocked":{{"Y":{{"at":{},"until":{until},"reason":"spend_limit"}}}}}}"#,
            at - 60
        ),
    );
}

// --- (a) the inherited deadline ---------------------------------------------

#[test]
fn a_full_logins_wait_at_its_inherited_deadline_ends_inherited_deadline() {
    let f = with_profiles();
    let (mut c, log) = home_step(&f, &session_message());
    let p = f.profiles.clone();
    let full: Stage = Box::new(move || full_swap(&p));
    let out = run_on_lines(&f, &mut c, vec![(On::Progress(2), full)]);
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(f.count("0"), 2, "one retry: {}", describe(&out));
    let recipe = recipe_lines(&log);
    assert_eq!(
        ends(&recipe),
        ["login full", "inherited deadline"],
        "{recipe:?}"
    );
    let s = starts(&recipe);
    assert_eq!(s.len(), 2, "{recipe:?}");
    assert_eq!(s[1].get("account"), "Y", "{recipe:?}");
    assert_eq!(s[1].get("until"), s[0].get("until"), "{recipe:?}");
    let stderr = stderr_lines(&out);
    assert_eq!(
        ends(&stderr),
        ["login full", "inherited deadline"],
        "{}",
        describe(&out)
    );
}

// --- (b) and (c): a limit on the retry ----------------------------------------

/// The step is limited twice. The first wait on X is replaced at the swap
/// the stage `full` builds for the profile root makes, by a wait for Y,
/// which runs to its deadline. The retry meets the limit again, and that
/// third wait, for Y, ends when the stand-in rotator swaps to a
/// credit-backed overflow login with room once that wait's `start` line is
/// seen. The step then succeeds.
///
/// A swap, not a record of room for Y: that wait's freshness is read on the
/// sped-up clock, which by then runs well ahead of the real time a stage
/// stamps, while the room gate a login change passes reads no clock.
fn limited_again_with(full: impl FnOnce(PathBuf) -> Stage) -> (Fixture, Output, Vec<Line>) {
    let f = with_profiles();
    let full = full(f.profiles.clone());
    let (mut c, log) = home_step(&f, &session_message());
    c.env("LIMIT_CALLS", "2");
    let p = f.profiles.clone();
    let room: Stage = Box::new(move || {
        swap(
            &p,
            "credits",
            "swapped",
            Some("in"),
            true,
            (0, 100),
            Some(false),
        );
    });
    let out = run_on_lines(
        &f,
        &mut c,
        vec![(On::Progress(2), full), (On::Start(3), room)],
    );
    assert!(out.status.success(), "{}", describe(&out));
    assert_eq!(
        f.count("0"),
        3,
        "two limits, two retries: {}",
        describe(&out)
    );
    let recipe = recipe_lines(&log);
    let s = starts(&recipe);
    assert_eq!(s.len(), 3, "the retry's own wait started: {recipe:?}");
    assert_eq!(s[2].get("account"), "Y", "{recipe:?}");
    (f, out, recipe)
}

#[test]
fn a_limit_on_the_retry_after_an_inherited_deadline_is_not_a_reentry() {
    let (_f, out, recipe) = limited_again_with(|p| Box::new(move || full_swap(&p)));
    let e = ends(&recipe);
    assert_eq!(&e[..2], ["login full", "inherited deadline"], "{recipe:?}");
    assert!(events(&recipe, "reentered").is_empty(), "{recipe:?}");
    let stderr = stderr_lines(&out);
    assert!(
        events(&stderr, "reentered").is_empty(),
        "{}",
        describe(&out)
    );
}

#[test]
fn a_limit_on_the_retry_after_the_logins_own_reset_is_a_reentry() {
    // Y's block ends five minutes on, before the replaced wait's deadline.
    let (_f, out, recipe) = limited_again_with(|p| Box::new(move || full_swap_with_block(&p, 300)));
    let e = ends(&recipe);
    assert_eq!(&e[..2], ["login full", "reset reached"], "{recipe:?}");
    assert_eq!(events(&recipe, "reentered").len(), 1, "{recipe:?}");
    let stderr = stderr_lines(&out);
    assert_eq!(events(&stderr, "reentered").len(), 1, "{}", describe(&out));
}
