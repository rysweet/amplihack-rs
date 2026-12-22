//! The rotate ledger for an older amplihack (#1659): which fields a rotator
//! from another binary cannot read, and the note printed when one runs, and
//! where it is printed. Kept
//! apart from `ledger.rs` to hold that file within its line budget.

use super::ledger::{RotateLedger, RotateState};
use std::path::Path;

/// The ledger as written for its readers. With `older` (a rotator from
/// another binary runs), fields added after the ledger first shipped are
/// left out, because amplihack before #1659 rejects unknown ledger fields:
/// - `last_cycle.measured_at`, without which the limit-resume hook falls
///   back to its 60-second margin;
/// - `last_cycle.overflow` (issue #1606). An older rotator never moves onto
///   an overflow profile, so it has no use for it;
/// - `guidance`, `home_unreadable_since` and `lost_login` (issue #1693),
///   which only `rotate status` and this binary's hand-change recovery read;
/// - `no_room` (issue #1804), set on every measuring cycle. Only this
///   binary's auto-switch reads it, as advice on whether a plan login was
///   measured. Without it auto-switch counts the rotator's live login as
///   unread and holds the API key back, which fails safe. Unlike
///   `live_kind`, nothing is gained by keeping it for a
///   rotator that would refuse the whole ledger;
/// - `advisory_alert` (issue #1907). Without it an older rotator logs the
///   advisory ALERT once more; `alert` stays empty, so no hook is blocked;
/// - `last_cycle.live_room` (issue #2857). Only this binary's usage-limit
///   wait reads it, and without it a wait sleeps to its reset instead of
///   waking on a login change, which is the safe direction;
/// - `live_login_at` (issue #2218). Only this binary's local proof of an
///   excluded live login reads it, and without it that proof falls back to
///   `swapped_at`, which only ever makes rule 2 apply more often: nothing
///   is moved on evidence that is not proof.
/// - `high_water` (issue #3181), read only by this binary's cycle and
///   `profile usage`. An older rotator then ranks on the figures it reads.
/// - `model_limits` (issue #3706), read only by this binary's cycle and
///   limit-resume record. An older rotator then judges the login's models
///   on the weeks it reads, as before.
/// - `sign_in_end_alerts` (issue #3750), read only by this binary's cycle.
///   Without it, this binary writes each sign-in end ALERT once more.
/// - `login_files` (issue #3748), read only by this binary's cycle. Without
///   it no login-changed ALERT is written, which loses an alert and moves
///   nothing.
/// - `login_files_left_out` (issue #3887), read only by this binary's cycle.
///   Without it the line naming the profiles past the record's cap is
///   written once more.
/// - `switch_reread` (issue #3774), read only by this binary's cycle.
///   Without it the first cycle after a switch decides on the cached live
///   reading, as before.
/// - `live_credentials` (issue #3808), proof of the file installed by a
///   completed swap. Without it ended-login recovery must refuse.
///
/// `needs_sign_in` is kept. A preserved login must stay ineligible; older
/// strict readers must refuse rather than silently lose that protection.
///
/// The two limit maps older binaries kept are no longer written at all
/// (issue #3997, which ends the trade-off of #2890 and #3105). A limit a
/// failed agent step meets is handed to the next cycle as a one-time limit
/// event in `rotate/handoff/`, read and removed there, and nothing about it
/// is stored in the ledger, so there is nothing to keep or drop here. An
/// older rotator finds neither field and so holds no stored block on any
/// login: it decides on its readings alone, and may move onto a login that
/// met a limit until it reads that login itself. One built before #1659
/// still refuses the other new fields, and refuses loudly until restarted,
/// which the note below already asks for. One built between #1659 and #1695
/// ignores the fields it does not know, which this binary cannot prevent.
pub fn for_older_readers(l: &RotateLedger, older: bool) -> RotateLedger {
    let mut out = l.clone();
    if older {
        if let Some(c) = &mut out.last_cycle {
            c.measured_at = None;
            c.overflow = None;
            c.live_room = None;
        }
        out.guidance = None;
        out.home_unreadable_since = None;
        out.lost_login.clear();
        out.no_room = None;
        // Full identity provenance is optional; legacy strict readers reject it.
        out.login_identity = None;
        out.live_credentials = None; // Issue #3808: legacy state cannot authorize recovery.
        out.ended_observation = None; // Display evidence only; old readers ignore it.
        // Issue #1870: only this binary's freshness gate reads it.
        out.swapped_away.clear();
        // Issue #3181: only this binary reads the highest readings.
        out.high_water = Default::default();
        out.model_limits = Default::default(); // Issue #3706.
        out.sign_in_end_alerts.clear(); // Issue #3750.
        out.login_files.clear(); // Issue #3748.
        out.login_files_left_out.clear(); // Issue #3887.
        out.switch_reread = None; // Issue #3774.
        out.models_no_room.clear(); // Issue #4026.
        out.advisory_alert = None;
        // Issue #2218: only this binary's local proof of an excluded live
        // login reads it.
        out.live_login_at = None;
    }
    out
}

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
/// amplihack binary, which keeps reading the ledger in its own format until
/// it switches or is restarted.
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
