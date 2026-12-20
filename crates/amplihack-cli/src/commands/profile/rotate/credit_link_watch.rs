//! Issue #3988, review finding 1: the renewal ahead runs only in a cycle, so
//! a recorded link needs a running rotator. Without one, the session on the
//! host and the session on the profile's folder reach the agent CLI's own
//! renewal window together, under two different locks.
//!
//! Issue #4007: every check here is keyed on the link record, whether the
//! link stands intact ([`At::Standing`]) or a write on the profile's side
//! replaced it ([`At::Plain`]). A replaced link waits for a cycle to put it
//! back, and the renewal ahead comes after that, so it needs a running
//! rotator just as much.
//!
//! - [`after_switch`], the one start-or-warn check, runs after a
//!   `profile switch` and after a one-shot `profile rotate` ([`after_cycle`])
//!   that leave a recorded link with no rotator running. It starts one by
//!   the launch's autostart route; when that route starts none (for example
//!   with autostart off), the command says so on stderr.
//! - `rotate status` says so beside its `credit link:` line.
//! - A watch that exits while a link is recorded says so in the log.
//!
//! A running rotator is not enough: with auto-switch off the watch loop
//! skips every cycle (`daemon::watch` runs one only while not
//! [`paused`]), so it never reaches the put back or the renewal ahead.
//! While a link is recorded and auto-switch is off, the commands and
//! `rotate status` say so with [`auto_switch_off`], whether or not a rotator
//! process is alive, and the commands start none: a rotator started then
//! would be just as idle.

use crate::commands::profile::rotate::exhausted::paused;

use super::credit_link::At;
use super::credit_link_words::{recorded, replaced_needs_rotator, replaced_waits};
use crate::commands::profile::rotate::autostart::{self, Deps, Outcome};
use crate::commands::profile::rotate::cycle::Mode;
use crate::commands::profile::rotate::daemon::{DaemonState, state_at};
use crate::commands::profile::rotate::ledger::RotateState;
use std::path::Path;

/// The switch's stderr warning and the `rotate status` line.
pub fn needs_rotator(profile: &str) -> String {
    format!(
        "credit link: the {profile} link's renewal ahead needs a running rotator, and none is running; 'amplihack profile rotate start' starts one"
    )
}

/// The switch's stderr warning and the `rotate status` line while a link
/// stands and auto-switch is off ([`paused`]): no rotator renews the link.
pub fn auto_switch_off(profile: &str) -> String {
    format!(
        "credit link: auto-switch is off, so the rotator does not renew the {profile} link ahead of the agent CLI; 'amplihack profile auto-switch on' turns it on"
    )
}

/// The log line of a watch that exits while the link is recorded, intact
/// or replaced.
pub fn watch_ended(profile: &str) -> String {
    format!(
        "credit link: the rotator stopped while the {profile} link is recorded; its put back and renewal ahead wait for the next rotator"
    )
}

/// Whether `o` leaves a rotator running.
fn runs(o: Outcome) -> bool {
    matches!(
        o,
        Outcome::Started(_) | Outcome::Running | Outcome::Deferred { running: true }
    )
}

/// The start-or-warn check, after a `profile switch` and after a one-shot
/// `profile rotate` ([`after_cycle`]), outside their locks, when a link is
/// recorded, intact or replaced ([`recorded`]):
///
/// - auto-switch off ([`paused`]): writes [`auto_switch_off`] on `d.err` and
///   starts nothing, since no rotator renews ahead while paused. Returns
///   `Running` when a rotator process is alive, else `Off`.
/// - otherwise, when no rotator runs, the launch's autostart steps
///   ([`autostart::run`], with every gate). A run that leaves no rotator
///   writes [`needs_rotator`] on `d.err`.
///
/// `None` when no link is recorded, or auto-switch is on and a rotator runs.
pub fn after_switch(root: &Path, d: Deps<'_>) -> Option<Outcome> {
    let rs = RotateState::new(root);
    let (profile, _) = recorded(&rs)?;
    let running = matches!(
        state_at(&rs, d.proc_root, d.exe_name),
        DaemonState::Running(_)
    );
    if paused(root) {
        // The command stands whether or not its stderr takes the line.
        let _ = writeln!(d.err, "warning: {}", auto_switch_off(&profile));
        return Some(if running {
            Outcome::Running
        } else {
            Outcome::Off
        });
    }
    if running {
        return None;
    }
    let Deps {
        env,
        auto_switch_on,
        docker_env,
        proc_root,
        exe_name,
        spawn,
        home,
        euid,
        err,
    } = d;
    let outcome = autostart::run(
        root,
        false,
        Deps {
            env,
            auto_switch_on,
            docker_env,
            proc_root,
            exe_name,
            spawn,
            home,
            euid,
            err: &mut *err,
        },
    );
    if !runs(outcome) {
        // The command stands whether or not its stderr takes the line.
        let _ = writeln!(err, "warning: {}", needs_rotator(&profile));
    }
    Some(outcome)
}

/// Issue #4007: [`after_switch`] after a one-shot `profile rotate` cycle.
/// `None`, and nothing checked, for any other mode: a dry run moves
/// nothing, and a watch is itself the rotator.
pub fn after_cycle(root: &Path, mode: Mode, d: Deps<'_>) -> Option<Outcome> {
    if mode != Mode::OneShot {
        return None;
    }
    after_switch(root, d)
}

/// The `rotate status` line beside `credit link:`, given the rotator's state:
/// [`auto_switch_off`] while auto-switch is off ([`paused`]) whatever the
/// state, else [`needs_rotator`] when no rotator runs and the link stands.
/// A replaced link with no rotator running gets none: its record line,
/// [`replaced_needs_rotator`], already names `rotate start`.
pub fn status_line(rs: &RotateState, state: DaemonState) -> Option<String> {
    let (profile, at) = recorded(rs)?;
    if paused(&rs.root) {
        return Some(auto_switch_off(&profile));
    }
    (at == At::Standing && !matches!(state, DaemonState::Running(_)))
        .then(|| needs_rotator(&profile))
}

/// The line a watch logs as it exits, while a link is recorded.
pub fn exit_line(rs: &RotateState) -> Option<String> {
    recorded(rs).map(|(p, _)| watch_ended(&p))
}

/// The `rotate status` lines for the credit link: the record's line, then
/// [`status_line`]. Issue #4007: a replaced link says its put back waits,
/// either for a running rotator ([`replaced_needs_rotator`], one line) or,
/// while auto-switch is off, for a rotator cycle ([`replaced_waits`], then
/// [`auto_switch_off`]).
pub fn status_lines(rs: &RotateState, state: DaemonState) -> Vec<String> {
    if let Some((profile, At::Plain)) = recorded(rs) {
        if paused(&rs.root) {
            return vec![replaced_waits(&profile), auto_switch_off(&profile)];
        }
        if !matches!(state, DaemonState::Running(_)) {
            return vec![replaced_needs_rotator(&profile)];
        }
    }
    super::credit_link_words::status_line(rs)
        .into_iter()
        .chain(status_line(rs, state))
        .collect()
}

/// Logs [`exit_line`], when there is one, as a watch exits. The link stays.
pub fn log_on_exit(rs: &RotateState) {
    if let Some(line) = exit_line(rs) {
        crate::commands::profile::rotate::daemon::log_line(rs, &line);
    }
}

/// [`after_switch`] with this process's environment, `/proc`, stderr and
/// the real spawner, as a launch's autostart. Never fails and never writes
/// to stdout.
pub fn after_switch_on_host(root: &Path, home: &Path) {
    autostart::with_host_deps(home, |d| after_switch(root, d));
}

/// Issue #4007: [`after_cycle`] with this process's environment, `/proc`,
/// stderr and the real spawner. Nothing is built or checked for a mode
/// other than [`Mode::OneShot`]. Never fails and never writes to stdout.
pub fn after_cycle_on_host(root: &Path, home: &Path, mode: Mode) {
    if mode != Mode::OneShot {
        return;
    }
    autostart::with_host_deps(home, |d| after_cycle(root, mode, d));
}
