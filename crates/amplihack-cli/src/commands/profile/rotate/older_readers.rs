//! Notices for a running rotator that uses a different executable.

use super::ledger::RotateState;
use std::path::Path;

/// The one line printed when a rotator from another amplihack binary runs.
/// Issue #2339: a rotator that follows the published link switches to the
/// installed binary at its next cycle, so it needs no restart; any other
/// rotator does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForeignNote {
    Switches(u32),
    Restart(u32),
}

impl std::fmt::Display for ForeignNote {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Switches(pid) => write!(
                f,
                "amplihack: the Claude login rotator (pid {pid}) runs another amplihack binary and \
                 switches to the installed one at its next cycle; until then the rotate ledger is \
                 written in the format it reads"
            ),
            Self::Restart(pid) => write!(
                f,
                "amplihack: the Claude login rotator (pid {pid}) runs another amplihack binary, so the \
                 rotate ledger is written in the format it reads; restart it to finish the upgrade: \
                 amplihack profile rotate stop && amplihack profile rotate start"
            ),
        }
    }
}

/// The note for rotator `pid` of `rs`: [`ForeignNote::Switches`] only when
/// its record claims to follow the published link of `home`, the claim
/// `rotate status` reads (issue #2339).
pub fn foreign_note(rs: &RotateState, pid: u32, home: Option<&Path>) -> ForeignNote {
    let link = home.map(super::follow::installed_link);
    match link {
        Some(l) if super::self_record::follows_install(rs, pid, &l) => ForeignNote::Switches(pid),
        _ => ForeignNote::Restart(pid),
    }
}

/// `amplihack install` and one-shot `rotate` (#1659): one line on stderr when
/// the rotator for `root` (default: this environment's root) runs another
/// amplihack binary.
pub(crate) fn warn_foreign_rotator(root: Option<&Path>) {
    let root = match root {
        Some(r) => Some(r.to_path_buf()),
        None => amplihack_utils::rotator_status::resolve_root(),
    };
    let Some(rs) = root.map(|r| RotateState::new(&r)) else {
        return;
    };
    if let Some(pid) = rs.foreign_rotator() {
        let home = super::settings::home_dir().ok();
        eprintln!("{}", foreign_note(&rs, pid, home.as_deref()));
    }
}

#[cfg(test)]
#[path = "tests_issue_2339_note.rs"]
mod tests_note;
