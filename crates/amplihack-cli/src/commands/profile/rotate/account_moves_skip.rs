//! Issues #3884 and #3916: why a write of approved account moves added no
//! pair to a folder's `.claude.json`, and the warning and rotate log line
//! that say so.

use super::super::super::daemon;
use super::super::super::ledger::RotateState;
use super::head;
use crate::commands::profile::name::ProfileName;
use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

/// Why a write that would add pairs adds none. A key once written is
/// never removed, so what cannot be read writes nothing, and says so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// The profile root cannot be listed, or its state opened.
    Root,
    /// The state lock is held by another process.
    Busy,
    /// `.claude.json` is not a readable regular file holding an object.
    Home,
    /// `.claude.json` is not owned by the current user, or others may
    /// write it.
    Unsafe,
    /// Its [`super::APPROVED_MOVES`] value is not an object.
    Moves,
    /// The day's backup of `.claude.json` could not be kept.
    Backup,
    /// Another process wrote `.claude.json` after it was read for the write.
    Changed,
    /// `.claude.json` could not be replaced.
    Write,
}

/// A [`Skip`], with the error behind it when there is one.
#[derive(Debug)]
pub struct Refusal {
    pub skip: Skip,
    pub error: Option<std::io::Error>,
}

impl Refusal {
    pub fn with(skip: Skip, error: std::io::Error) -> Self {
        let error = Some(error);
        Self { skip, error }
    }
}

impl From<Skip> for Refusal {
    fn from(skip: Skip) -> Self {
        Self { skip, error: None }
    }
}

/// The rotate log line for a write into `$HOME/.claude.json` skipped for
/// `s`: what could not be read, and no name or id.
pub fn skip_line(s: Skip) -> String {
    skip_line_in(None, s)
}

/// [`skip_line`] for the folder of `profile`, named by the profile. A
/// command writes where no rotator may run, so no line promises a cycle.
pub fn skip_line_in(profile: Option<&ProfileName>, s: Skip) -> String {
    let file = if profile.is_some() {
        "its .claude.json"
    } else {
        "~/.claude.json"
    };
    let why = match s {
        Skip::Root => "the profile root cannot be read".to_string(),
        Skip::Busy => "the state lock is busy; a running rotator adds them later".to_string(),
        Skip::Home => format!("{file} is not a readable JSON object"),
        Skip::Unsafe => format!("{file} is not the user's own private file"),
        Skip::Moves => format!("its value in {file} is not a JSON object"),
        Skip::Backup => format!("{file} could not be backed up"),
        Skip::Changed => {
            format!("{file} was changed meanwhile; a running rotator adds them later")
        }
        Skip::Write => format!("{file} could not be written"),
    };
    format!("{} no pair added, {why}", head(profile))
}

/// One warning, with the error when there is one, and one rotate log line
/// for a write into the folder of `profile`, or of `$HOME`, refused by `r`.
pub fn skipped(rs: &RotateState, profile: Option<&ProfileName>, r: &Refusal) {
    let line = skip_line_in(profile, r.skip);
    match &r.error {
        Some(e) => eprintln!("warning: {line} ({e})"),
        None => eprintln!("warning: {line}"),
    }
    daemon::log_line(rs, &line);
}

/// Why each folder last got no pair, as this process logged it; `None` is
/// `$HOME`, and any cause that stops every folder. The rotator keeps one
/// across its cycles (`Ctx::approval_skips`), so a lasting cause is logged
/// when it starts or changes. A command starts with an empty one.
#[derive(Default)]
pub struct SkipLog(Mutex<BTreeMap<Option<ProfileName>, Skip>>);

impl SkipLog {
    /// [`skipped`], unless the folder's last line gave the same cause.
    pub fn refused(&self, rs: &RotateState, profile: Option<&ProfileName>, r: &Refusal) {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if last.insert(profile.cloned(), r.skip) != Some(r.skip) {
            skipped(rs, profile, r);
        }
    }

    /// The folder was written or needed nothing: a later cause is new.
    pub fn cleared(&self, profile: Option<&ProfileName>) {
        let mut last = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        last.remove(&profile.cloned());
    }
}
