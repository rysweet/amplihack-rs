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
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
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

/// The entries of a stored record a cycle keeps, and the names of those it
/// drops: an entry whose name is not a valid profile name, whose fields do
/// not parse, or that comes after the first [`MAX_LOGIN_FILES`].
fn sort(stored: Map<String, Value>) -> (LoginFiles, Vec<String>) {
    let mut kept = LoginFiles::new();
    let mut dropped = Vec::new();
    for (name, entry) in stored {
        let usable = ProfileName::parse(&name).is_ok() && kept.len() < MAX_LOGIN_FILES;
        match serde_json::from_value::<LoginFile>(entry)
            .ok()
            .filter(|_| usable)
        {
            Some(file) => {
                kept.insert(name, file);
            }
            None => dropped.push(name),
        }
    }
    (kept, dropped)
}

/// Loads the record, dropping the entries it cannot use, as `model_limits`
/// does: the record is alert-only, so a damaged entry never makes the rotate
/// ledger unreadable. [`check`] logs what was dropped.
pub fn lenient<'de, D: Deserializer<'de>>(d: D) -> Result<LoginFiles, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Object(stored) => sort(stored).0,
        _ => LoginFiles::new(),
    })
}

/// The line for a stored record with entries [`lenient`] dropped, read from
/// the ledger file itself; `None` when none were. A name that is not a valid
/// profile name is counted, never shown.
fn dropped_line(ctx: &Ctx) -> Option<String> {
    let raw = ctx.rs.read(&ctx.rs.ledger, "rotate ledger").ok()??;
    let doc: Value = serde_json::from_slice(&raw).ok()?;
    let dropped = match doc.get("login_files")? {
        Value::Object(stored) => sort(stored.clone()).1,
        _ => vec![String::new()],
    };
    if dropped.is_empty() {
        return None;
    }
    let (shown, hidden): (Vec<&String>, Vec<&String>) =
        dropped.iter().partition(|n| ProfileName::parse(n).is_ok());
    let mut list: Vec<String> = shown.into_iter().cloned().collect();
    if !hidden.is_empty() {
        list.push(format!("{} without a valid profile name", hidden.len()));
    }
    Some(format!(
        "skip: login file record: dropped {} entries it cannot use ({}); the rest of the \
         rotate ledger is kept",
        dropped.len(),
        list.join(", ")
    ))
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

/// Every stored profile's login file in its current place, at most
/// [`MAX_LOGIN_FILES`], and how many more were left out. Excluded and
/// local-only profiles are read too: only metadata and key presence are.
fn read_all(ctx: &Ctx, ledger: &RotateLedger) -> (LoginFiles, usize) {
    let Ok(names) = ctx.store.list() else {
        return (LoginFiles::new(), 0);
    };
    let home = ctx.home.join(".claude");
    let files: Vec<_> = names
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
        .collect();
    let left_out = files.len().saturating_sub(MAX_LOGIN_FILES);
    (files.into_iter().take(MAX_LOGIN_FILES).collect(), left_out)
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
/// An unreadable or missing ledger checks and records nothing. Entries the
/// stored record dropped on load, and profiles past [`MAX_LOGIN_FILES`], are
/// each logged in one line.
pub fn check(ctx: &Ctx, out: &mut Sink) {
    let Ok(Some(mut ledger)) = ctx.rs.load_ledger() else {
        return;
    };
    let dropped = dropped_line(ctx);
    if let Some(line) = &dropped {
        out.emit(now(), line);
    }
    let journal = journal_present(ctx);
    let (current, left_out) = read_all(ctx, &ledger);
    if left_out > 0 {
        out.emit(now(), &left_out_line(left_out));
    }
    for (name, previous, now_file) in
        changed_outside(&ledger.login_files, &current, ledger.swapped_at, journal)
    {
        out.emit(now(), &changed_alert(name, previous, now_file));
    }
    // A swap under way is finished by recovery; `settle` records after it.
    // A dropped entry is saved away now, so its line is not written again.
    if !journal {
        record(ctx, &mut ledger, current, dropped.is_some(), out);
    }
}

/// The line for a cycle with more stored profiles than the record holds.
fn left_out_line(left_out: usize) -> String {
    format!(
        "skip: login file record: {left_out} profiles left out; it holds at most \
         {MAX_LOGIN_FILES}, and a login of theirs that changes gives no ALERT"
    )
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
    let (current, _) = read_all(ctx, &ledger);
    record(ctx, &mut ledger, current, false, out);
}

/// The line written when the record could not be saved: the next cycle
/// compares against the older record, so an ALERT already written can be
/// written again, and this line says why.
pub fn not_saved(e: &impl std::fmt::Display) -> String {
    format!("skip: login file record not saved; a login-changed ALERT may repeat ({e})")
}

/// Saves `current` as the record when it differs from the ledger's, or
/// always with `rewrite`, which clears dropped entries from the file. A save
/// that fails is logged with [`not_saved`].
fn record(
    ctx: &Ctx,
    ledger: &mut RotateLedger,
    current: LoginFiles,
    rewrite: bool,
    out: &mut Sink,
) {
    if !rewrite && ledger.login_files == current {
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
