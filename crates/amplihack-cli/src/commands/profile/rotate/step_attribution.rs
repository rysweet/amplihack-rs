//! Issue #3277: which login a `$HOME/.claude` step's limit was met on, and
//! the line written when that cannot be told. Wired from `step_block.rs`,
//! which is at its 400-line budget.

use super::super::ledger::RotateState;
use super::super::log::msg;
use super::report;
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::limit_wait::fingerprint::Source;
use crate::commands::profile::name::ProfileName;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

/// Issue #3277: the step cannot tell which login was in `~/.claude` when
/// the attempt started.
pub(super) const LIVE_UNKNOWN: &str = "live login unknown";

/// Issues #3277 and #3627: which login a `$HOME/.claude` step's limit was
/// met on, or [`LIVE_UNKNOWN`].
///
/// It is the login the attempt started on: `start_key`, the live login read
/// in `~/.claude` before the attempt was launched. A swap the rotator makes
/// while the attempt runs does not change it. A missing key, or a name that
/// fails [`ProfileName::parse`], is unknown. Pure: it reads no file and no
/// clock.
pub fn refused_login(start_key: Option<&(Source, String)>) -> Result<ProfileName, &'static str> {
    let (_, name) = start_key.ok_or(LIVE_UNKNOWN)?;
    ProfileName::parse(name).map_err(|_| LIVE_UNKNOWN)
}

/// Issue #3627: whether `login`, the login a step's attempt started on
/// ([`refused_login`]), is a credit login under `root`: an entry of the
/// `overflow=` order that is not an API-key profile. It decides only which
/// wait a spend limit earns a `$HOME/.claude` step
/// (`limit_wait::plan::credit_login_wait`); a step under an inherited
/// profile is not asked. When the settings or the profile kinds cannot be
/// read it is false, and the step takes the wait a plan login takes.
pub fn started_on_credit_login(root: &Path, login: &ProfileName) -> bool {
    let home = crate::commands::profile::usage_cmd::home_dir();
    super::credit::is_credit_login(root, home.as_deref(), login)
}

/// Issue #3277: reports a limit a `$HOME/.claude` step met when
/// [`refused_login`] could not tell which login it was met on. `began` is
/// the login the attempt was launched on, named only so the line says which
/// step it was. Nothing is written. As [`note_limit_block`], a host with no
/// rotate ledger says nothing.
pub fn note_unattributed(root: &Path, began: &ProfileName, at: i64, kind: LimitKind) {
    let rs = RotateState::new(root);
    if !exists(&rs.ledger) {
        return;
    }
    let line = msg::step_limit_block_not_written(began, kind, LIVE_UNKNOWN);
    report(&rs, at, &line);
}
