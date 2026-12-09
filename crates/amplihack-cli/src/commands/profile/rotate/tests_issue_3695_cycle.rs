//! Issue #3695: the optional shared exclude file, through the real watch
//! cycle and the harness of `tests_issue_3728_walk.rs` (its parent module):
//! stand-in readers and test call, a synthetic clock, and a scratch HOME
//! and profile root. Every login is invented; no request is made.
//!
//! - (a) A login named only in the file, given by the `exclude_file=`
//!   setting, is never read or chosen.
//! - (b) With no file named, the decision and the exclude list are as
//!   before.
//! - (c) A file that is missing or unsafe leaves the local list in force,
//!   leaves a login in neither list eligible, writes a rotate-log entry and
//!   does not pause the cycle.
//! - (d) The overflow and last-good-reading walk of #3731 neither reads,
//!   calls nor chooses a login named only in the file.

use super::*;
use crate::commands::profile::auto_switch::config::{self, ReadMode};
use crate::commands::profile::usage_cmd::{SHARED_EXCLUDE_UNREADABLE, exclude_list};
use std::os::unix::fs::PermissionsExt;

/// Writes `.auto-switch` with the local `exclude` list and, when given, the
/// `exclude_file=` setting.
fn settings(f: &Fleet, local: &[&str], file: Option<&str>) {
    config::update(&f.e.root, ReadMode::Editable, |c| {
        c.exclude = local.iter().map(|n| name(n)).collect();
        c.exclude_file = file.map(str::to_string);
        Ok(())
    })
    .unwrap();
}

/// Writes the shared exclude file `rel`, under the profile root, with
/// `mode`.
fn shared(f: &Fleet, rel: &str, body: &str, mode: u32) {
    let path = f.e.root.join(rel);
    std::fs::write(&path, body).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// `work` is live at its session threshold; `aspen` shows the most room,
/// then `birch`, then `spare`.
fn readings(t: i64) {
    set("work", rd(t, 96.0, 20.0));
    set("aspen", rd(t, 0.0, 5.0));
    set("birch", rd(t, 10.0, 30.0));
    set("spare", rd(t, 20.0, 40.0));
}

fn entries(log: &str) -> usize {
    log.lines()
        .filter(|l| l.contains(SHARED_EXCLUDE_UNREADABLE))
        .count()
}

/// Test (a): `aspen`, named only in the shared file, would be the target
/// on its reading; it is never read and never chosen.
#[test]
fn a_login_named_only_in_the_shared_file_is_never_read_or_chosen() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        settings(&f, &[], Some("shared-exclude"));
        shared(&f, "shared-exclude", "# team\naspen\n", 0o600);
        let mut c = watch(&f);
        readings(t);
        let outcome = cycle(&mut c, t, Mode::Watch);
        assert_eq!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert_eq!(reads("aspen"), 0, "never read");
        assert!(!f.live_is("aspen"));
        assert!(f.live_is("birch"), "{}", f.log());
        assert_eq!(entries(&f.log()), 0, "the file was read");
        let list = exclude_list(&f.e.root, |w| panic!("{w}")).unwrap();
        assert_eq!(list, vec![name("aspen")]);
    });
}

/// Test (b): no file named. The decision and the list are the local list's
/// alone, as before the setting existed.
#[test]
fn with_no_shared_file_named_the_decision_and_the_list_are_unchanged() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        settings(&f, &["birch"], None);
        let text = std::fs::read_to_string(f.e.root.join(config::FILE)).unwrap();
        assert!(!text.contains("exclude_file"), "{text}");
        let mut c = watch(&f);
        readings(t);
        assert_eq!(cycle(&mut c, t, Mode::Watch), CycleOutcome::Swapped);
        assert!(f.live_is("aspen"), "{}", f.log());
        assert_eq!(reads("birch"), 0);
        assert_eq!(entries(&f.log()), 0);
        let list = exclude_list(&f.e.root, |w| panic!("{w}")).unwrap();
        assert_eq!(list, vec![name("birch")]);
    });
}

/// Test (c): the file is missing, then writable by others. The local list
/// still excludes `aspen`, `birch` (in neither list) is still chosen, the
/// cycle writes one rotate-log entry and is not paused.
#[test]
fn an_unreadable_shared_file_keeps_the_local_list_logs_once_and_does_not_pause() {
    for unsafe_file in [false, true] {
        let f = fleet(&["aspen", "birch"], &[]);
        private_run(&f, |t| {
            settings(&f, &["aspen"], Some("shared-exclude"));
            if unsafe_file {
                shared(&f, "shared-exclude", "spare\n", 0o666);
            }
            let mut c = watch(&f);
            readings(t);
            let outcome = cycle(&mut c, t, Mode::Watch);
            let log = f.log();
            assert_ne!(outcome, CycleOutcome::Alerted, "{log}");
            assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
            assert_eq!(reads("aspen"), 0, "the local list holds");
            assert!(f.live_is("birch"), "{log}");
            assert_eq!(entries(&log), 1, "one entry per cycle: {log}");
            let mut warned = Vec::new();
            let list = exclude_list(&f.e.root, |w| warned.push(w.to_string())).unwrap();
            assert_eq!(list, vec![name("aspen")], "never empty, never every login");
            assert_eq!(warned, vec![SHARED_EXCLUDE_UNREADABLE.to_string()]);
        });
    }
}

/// Test (d), modelled on the second event of #3728: `work` is a credit login
/// whose week is spent and every plan login's read answers HTTP 429.
/// `alder`, named only in the shared file, has a last good reading with the
/// most room; the walk neither reads it, makes a test call on it nor moves
/// to it.
#[test]
fn the_overflow_and_last_good_reading_walk_skips_a_login_named_in_the_shared_file() {
    let f = fleet(&["alder", "birch"], &[]);
    private_run(&f, |t| {
        let mut c = watch(&f);
        second_event(&f, &mut c, t);
        settings(&f, &[], Some("shared-exclude"));
        shared(&f, "shared-exclude", "alder\n", 0o600);
        let _ = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(reads("alder"), 0, "never read: {log}");
        assert!(!calls().contains(&"alder".to_string()), "never called");
        assert!(!f.live_is("alder"), "{log}");
        assert!(
            !lines_with(&log, "alder").iter().any(|l| l.contains("swap")),
            "never judged a target: {log}"
        );
    });
}

/// The stand-in measurement of the test below: before measuring, it makes
/// the shared file unsafe, as an outside tool rewriting it mid-cycle would.
fn measure_after_shared_file_turns_unsafe(
    ctx: &Ctx,
    snap: &Snap,
) -> Result<Measurement, ProfileError> {
    let path = ctx.store.root().join("shared-exclude");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
    measure(ctx, snap)
}

/// The shared file is read once per cycle. It becomes unsafe after the
/// cycle's first read and before the measurement: the cycle still measures
/// and chooses on the list it first read, so `aspen` is never read and no
/// warning is logged. The next cycle reads the file afresh and logs it.
#[test]
fn a_shared_file_that_changes_during_a_cycle_does_not_change_that_cycles_list() {
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |t| {
        settings(&f, &[], Some("shared-exclude"));
        shared(&f, "shared-exclude", "aspen\n", 0o600);
        let mut c = watch(&f);
        c.measure = Some(measure_after_shared_file_turns_unsafe);
        readings(t);
        let outcome = cycle(&mut c, t, Mode::Watch);
        let log = f.log();
        assert_eq!(outcome, CycleOutcome::Swapped, "{log}");
        assert_eq!(reads("aspen"), 0, "measured on the first read: {log}");
        assert!(f.live_is("birch"), "{log}");
        assert_eq!(entries(&log), 0, "the cycle's read was good: {log}");
        let mut warned = Vec::new();
        let list = exclude_list(&f.e.root, |w| warned.push(w.to_string())).unwrap();
        assert!(list.is_empty(), "outside a cycle the file is read afresh");
        assert_eq!(warned, vec![SHARED_EXCLUDE_UNREADABLE.to_string()]);
        let _ = cycle(&mut c, t + 600, Mode::Watch);
        assert_eq!(entries(&f.log()), 1, "the next cycle logs it: {}", f.log());
    });
}

/// `auto-switch status`: the `exclude:` line is the list in force, the
/// local list with the shared names, and a `shared exclude file:` line
/// names what the file adds, or says it is unreadable. With no file named
/// there is no such line.
#[test]
fn auto_switch_status_shows_the_list_in_force_and_the_shared_file_apart() {
    use crate::commands::profile::auto_switch::cli::status;
    let f = fleet(&["aspen", "birch"], &[]);
    private_run(&f, |_| {
        settings(&f, &["birch"], None);
        let out = status(&f.e.store).unwrap();
        assert!(out.contains("\nexclude: birch\n"), "{out}");
        assert!(!out.contains("shared exclude file"), "{out}");

        settings(&f, &["birch"], Some("shared-exclude"));
        shared(&f, "shared-exclude", "aspen\nbirch\n", 0o600);
        let out = status(&f.e.store).unwrap();
        assert!(out.contains("\nexclude: birch, aspen\n"), "{out}");
        assert!(
            out.contains("\nshared exclude file: aspen, birch\n"),
            "{out}"
        );

        shared(&f, "shared-exclude", "aspen\n", 0o666);
        let out = status(&f.e.store).unwrap();
        assert!(out.contains("\nexclude: birch\n"), "{out}");
        let line = "\nshared exclude file: unreadable; only the local list applies\n";
        assert!(out.contains(line), "{out}");
        // `auto-switch exclude` changes the local list only.
        let text = std::fs::read_to_string(f.e.root.join(config::FILE)).unwrap();
        assert!(text.contains("exclude=birch\n"), "{text}");
    });
}
