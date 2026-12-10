//! Issue #3748: an ALERT when a stored profile's login file loses its OAuth
//! tokens between two rotate cycles and no amplihack step wrote it.
//!
//! Each rotate cycle reads, for every stored profile, whether its login file
//! holds OAuth tokens, its size, its modification time and where it is (its
//! folder, or `~/.claude` for the live profile). The reading is kept in the
//! rotate ledger's `login_files`. The next cycle compares its own reading
//! with that record before it refreshes or moves anything. A file that held
//! OAuth tokens and now holds none, in the same place, with the ledger's
//! `swapped_at` unchanged and no swap journal present, was changed outside
//! amplihack, and the cycle writes one ALERT for it.
//!
//! Only metadata and the presence of keys are read. No file content and no
//! token is logged or stored.

use super::cycle::Ctx;
use super::identify::{LoginKind, login_kind};
use super::ledger::RotateLedger;
use super::log::Sink;
use crate::commands::profile::auto_switch::kit::{CREDS, now};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_direct::{self, reason};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

/// The most profiles the record holds, as for `lost_login`.
pub const MAX_LOGIN_FILES: usize = super::hand_fields::MAX_LOST_LOGIN;

/// One profile's login file as a cycle found it. Holds no content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginFile {
    /// The file holds an OAuth login with an access token.
    pub oauth: bool,
    /// Its size in bytes.
    pub size: u64,
    /// Its modification time, in epoch seconds.
    pub mtime: i64,
    /// It is `~/.claude/.credentials.json`, the live login, and not the file
    /// in the profile's folder.
    pub live: bool,
    /// The ledger's `swapped_at` when this was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swapped_at: Option<i64>,
}

/// The record, by profile name.
pub type LoginFiles = BTreeMap<String, LoginFile>;

/// A loaded record must name valid profiles, at most [`MAX_LOGIN_FILES`].
pub fn valid(files: &LoginFiles) -> bool {
    files.len() <= MAX_LOGIN_FILES && files.keys().all(|n| ProfileName::parse(n).is_ok())
}

/// The login file in `dir`, or `None` when it is missing, unreadable, not a
/// regular file, or its tokens cannot be judged. `lost.rs` and the identity
/// checks report those cases.
fn read_one(dir: &Path, live: bool, swapped_at: Option<i64>) -> Option<LoginFile> {
    let path = dir.join(CREDS);
    let oauth = match login_kind(&path) {
        LoginKind::NoOAuth => false,
        LoginKind::OAuth => match usage_direct::token_present(dir) {
            Ok(()) => true,
            Err(why) if why == reason::NO_TOKEN => false,
            Err(_) => return None,
        },
        LoginKind::Missing | LoginKind::Unreadable => return None,
    };
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(LoginFile {
        oauth,
        size: meta.len(),
        mtime: meta.mtime(),
        live,
        swapped_at,
    })
}

/// Every stored profile's login file in its current place. Excluded and
/// local-only profiles are read too: only metadata and key presence are.
fn read_all(ctx: &Ctx, ledger: &RotateLedger) -> LoginFiles {
    let Ok(names) = ctx.store.list() else {
        return LoginFiles::new();
    };
    let home = ctx.home.join(".claude");
    names
        .into_iter()
        .filter_map(|name| {
            let live = ledger.live.as_deref() == Some(name.as_str());
            let dir = if live {
                home.clone()
            } else {
                ctx.store.root().join(&name)
            };
            read_one(&dir, live, ledger.swapped_at).map(|file| (name, file))
        })
        .take(MAX_LOGIN_FILES)
        .collect()
}

/// Whether a swap journal, the rotator's or auto-switch's, is present.
fn journal_present(ctx: &Ctx) -> bool {
    let auto = ctx.store.root().join(".auto-switch.d").join("journal.json");
    [ctx.rs.journal.as_path(), auto.as_path()]
        .iter()
        .any(|p| std::fs::symlink_metadata(p).is_ok())
}

/// The profiles whose login lost its OAuth tokens outside amplihack between
/// `before` and `now`: it held them, holds none now, is in the same place,
/// and no swap ran since (`swapped_at` unchanged) or is under way (`journal`).
pub fn changed_outside<'a>(
    before: &'a LoginFiles,
    now: &'a LoginFiles,
    swapped_at: Option<i64>,
    journal: bool,
) -> impl Iterator<Item = (&'a String, &'a LoginFile, &'a LoginFile)> {
    now.iter().filter_map(move |(name, current)| {
        let previous = before.get(name)?;
        let lost = previous.oauth && !current.oauth;
        let unmoved =
            previous.live == current.live && previous.swapped_at == swapped_at && !journal;
        (lost && unmoved).then_some((name, previous, current))
    })
}

/// The ALERT for `name`, whose login file changed at `current.mtime`.
pub fn changed_alert(name: &str, previous: &LoginFile, current: &LoginFile) -> String {
    let changed = chrono::DateTime::from_timestamp(current.mtime, 0).map_or_else(
        || "unknown".to_string(),
        |at| at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
    );
    format!(
        "ALERT: profile {name} login changed outside amplihack: the OAuth login was replaced \
         by one without OAuth tokens; changed {changed}; size {} -> {} bytes; the login needs \
         a new sign-in (amplihack profile login {name})",
        previous.size, current.size
    )
}

/// At the start of a rotate cycle, under the lock and before anything is
/// refreshed, recovered or moved: one ALERT for each login changed outside
/// amplihack since the last record, then the record is brought up to date.
/// An unreadable or missing ledger checks and records nothing.
pub fn check(ctx: &Ctx, out: &mut Sink) {
    let Ok(Some(mut ledger)) = ctx.rs.load_ledger() else {
        return;
    };
    let journal = journal_present(ctx);
    let current = read_all(ctx, &ledger);
    for (name, previous, now_file) in
        changed_outside(&ledger.login_files, &current, ledger.swapped_at, journal)
    {
        out.emit(now(), &changed_alert(name, previous, now_file));
    }
    // A swap under way is finished by recovery; `settle` records after it.
    if !journal {
        record(ctx, &mut ledger, current, out);
    }
}

/// After the cycle's own refresh, recovery, hand-change step and seed: the
/// record is taken again, so those writes are the next cycle's starting
/// point and never read as a change from outside.
pub fn settle(ctx: &Ctx, out: &mut Sink) {
    let Ok(Some(mut ledger)) = ctx.rs.load_ledger() else {
        return;
    };
    if journal_present(ctx) {
        return;
    }
    let current = read_all(ctx, &ledger);
    record(ctx, &mut ledger, current, out);
}

/// The line written when the record could not be saved: the next cycle
/// compares against the older record, so an ALERT already written can be
/// written again, and this line says why.
pub fn not_saved(e: &impl std::fmt::Display) -> String {
    format!("skip: login file record not saved; a login-changed ALERT may repeat ({e})")
}

/// Saves `current` as the record when it differs from the ledger's. A save
/// that fails is logged with [`not_saved`].
fn record(ctx: &Ctx, ledger: &mut RotateLedger, current: LoginFiles, out: &mut Sink) {
    if ledger.login_files == current {
        return;
    }
    ledger.login_files = current;
    if let Err(e) = ctx.rs.save_ledger(ledger) {
        out.emit(now(), &not_saved(&e));
    }
}

#[cfg(all(test, unix))]
#[path = "tests_issue_3748_cycle.rs"]
mod tests_issue_3748_cycle;
