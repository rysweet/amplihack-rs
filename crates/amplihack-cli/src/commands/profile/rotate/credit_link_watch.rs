//! Issue #3988, review finding 1: the renewal ahead runs only in a cycle, so
//! a standing link needs a running rotator. Without one, the session on the
//! host and the session on the profile's folder reach the agent CLI's own
//! renewal window together, under two different locks.
//!
//! - A `profile switch` that leaves a link with no rotator running starts
//!   one by the launch's autostart route; when that route starts none (for
//!   example with autostart off), the switch says so on stderr.
//! - `rotate status` says so beside its `credit link:` line.
//! - A watch that exits while a link stands says so in the log.

use super::credit_link_words::standing;
use crate::commands::profile::rotate::autostart::{self, Deps, Outcome};
use crate::commands::profile::rotate::daemon::{DaemonState, state_at};
use crate::commands::profile::rotate::ledger::RotateState;
use std::path::Path;

/// The switch's stderr warning and the `rotate status` line.
pub fn needs_rotator(profile: &str) -> String {
    format!(
        "credit link: the {profile} link's renewal ahead needs a running rotator, and none is running; 'amplihack profile rotate start' starts one"
    )
}

/// The log line of a watch that exits while the link stands.
pub fn watch_ended(profile: &str) -> String {
    format!(
        "credit link: the rotator stopped while the {profile} link stands; its renewal ahead waits for the next rotator"
    )
}

/// Whether `o` leaves a rotator running.
fn runs(o: Outcome) -> bool {
    matches!(
        o,
        Outcome::Started(_) | Outcome::Running | Outcome::Deferred { running: true }
    )
}

/// After a `profile switch`, outside its lock: when a link stands and no
/// rotator runs, the launch's autostart steps ([`autostart::run`], with every
/// gate). A run that leaves no rotator writes [`needs_rotator`] on `d.err`.
/// `None` when no link stands or a rotator already runs.
pub fn after_switch(root: &Path, d: Deps<'_>) -> Option<Outcome> {
    let rs = RotateState::new(root);
    let profile = standing(&rs)?;
    if matches!(
        state_at(&rs, d.proc_root, d.exe_name),
        DaemonState::Running(_)
    ) {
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
        // The switch stands whether or not its stderr takes the line.
        let _ = writeln!(err, "warning: {}", needs_rotator(&profile));
    }
    Some(outcome)
}

/// The `rotate status` line beside `credit link:`, given the rotator's state.
pub fn status_line(rs: &RotateState, state: DaemonState) -> Option<String> {
    if matches!(state, DaemonState::Running(_)) {
        return None;
    }
    standing(rs).map(|p| needs_rotator(&p))
}

/// The line a watch logs as it exits, while a link stands.
pub fn exit_line(rs: &RotateState) -> Option<String> {
    standing(rs).map(|p| watch_ended(&p))
}

/// The `rotate status` lines for the credit link: the record's line, then
/// [`status_line`].
pub fn status_lines(rs: &RotateState, state: DaemonState) -> Vec<String> {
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
