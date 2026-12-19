//! Issue #3515: a limit block a step could not store because the rotator
//! held the state lock, handed to the rotator rather than lost.
//!
//! The step does not wait longer, retry or poll. After its one bounded wait
//! for the lock ([`super::store`]) it writes the block it had already
//! resolved and bounded into a file of its own in
//! `<root>/.auto-switch.d/rotate/handoff/`, without the lock, and goes on.
//! One file per hand-off needs no lock: concurrent steps never write the
//! same file, and a step that stops part-way leaves only a temporary file,
//! which nothing here reads.
//!
//! The rotator applies every finished hand-off in its cycle's prelude,
//! under the lock, after the ledger has loaded and before the snapshot, so
//! the same cycle reads the login as blocked and moves off it. It applies
//! each by the rules the step itself uses ([`super::bounded`] and
//! [`super::apply`]): the span check and the kind's window, pruning at the
//! cycle's time, an active block kept as it is, and the cardinality cap.
//! The watch loop wakes for a new hand-off (`daemon::wake`), so a rotator
//! that is waiting applies it at once.
//!
//! Issue #3537: a hand-off for a credit login that the ledger does not
//! record as live when the hand-off is applied is removed with one line and
//! never applied, by the rule the step itself follows
//! (`credit::is_credit_login`, `credit::is_live`). Issue #3568: a hand-off
//! for the live credit login is applied as any other. Issue #3627: so is a
//! hand-off for a spend limit on any credit login.
//!
//! Issue #3706: a step's record of a limit on one model is handed on the
//! same way, with `model` and `stated` in place of `kind`. The rotator
//! applies it into `model_limits` by the step's own rules
//! (`model_limit::insert`), never into `overflow_blocked`, and the spend
//! wait's reader ([`waiting_for`]) ignores it.
//!
//! A file is removed only once its outcome is settled: after the ledger
//! that holds its block is saved, or once it is dropped. A rotator that
//! stops between the save and the removal finds the block already in the
//! ledger at its next cycle and keeps it, so nothing is applied twice.
//! A file that is not a hand-off this user wrote is removed unread, without
//! following a symlink, and never stops a cycle.

use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::ledger::{RotateLedger, RotateState, trusted};
use super::super::log::{Sink, msg};
use super::credit::{credit_logins, is_live};
use super::{ALREADY_PASSED, OUT_OF_RANGE, apply, bounded};
use crate::commands::profile::auto_switch::kit::{
    ensure_private_dir, exists, read_bounded_nofollow, write_private_atomic,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::PathBuf;

/// The folder under the rotate directory.
const DIR: &str = "handoff";
/// The one version a hand-off is written and read at.
const VERSION: u32 = 1;
/// A hand-off is a few dozen bytes; anything larger is not one.
const MAX_FILE: u64 = 1024;
/// The suffix of a finished hand-off. A temporary file starts with a dot.
const SUFFIX: &str = ".json";

/// One hand-off as written. `until` is the end the step resolved and held
/// to its kind's window; `kind` names the limit for the log line only.
/// Issue #3706: a model record has `model` and `stated` and no `kind`.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Handoff {
    version: u32,
    login: String,
    at: i64,
    until: i64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    stated: bool,
    /// Issue #3768: a credit login's model record.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    credit: bool,
}

/// What a valid hand-off records.
#[derive(Clone, Copy)]
enum What {
    Block(LimitKind),
    Model(LimitModel),
}

/// The hand-off folder under `rs`.
pub fn dir(rs: &RotateState) -> PathBuf {
    rs.dir.join(DIR)
}

/// Creates the hand-off folder, private, if it is missing. The rotator
/// calls this before it watches the folder, and a step before it writes.
pub fn ensure(rs: &RotateState) -> std::io::Result<()> {
    ensure_private_dir(&dir(rs))
}

/// Writes a hand-off for `login`. `true` when it was written; `false` after
/// a line on stderr, and the caller then reports the block as lost.
pub(in super::super) fn hand_on(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    until: i64,
    kind: LimitKind,
) -> bool {
    let body = Handoff {
        version: VERSION,
        login: login.to_string(),
        at,
        until,
        kind: kind_word(kind).to_string(),
        model: None,
        stated: false,
        credit: false,
    };
    write(rs, login, &body)
}

/// Issue #3706: writes a hand-off for `login`'s record `rec` of a limit on
/// `model`, as [`hand_on`] does for a block.
pub(in super::super) fn hand_on_model(
    rs: &RotateState,
    login: &ProfileName,
    model: LimitModel,
    rec: ModelLimit,
) -> bool {
    let body = Handoff {
        version: VERSION,
        login: login.to_string(),
        at: rec.at,
        until: rec.until,
        kind: String::new(),
        model: Some(model.noun().to_string()),
        stated: rec.stated,
        credit: rec.credit,
    };
    write(rs, login, &body)
}

/// Writes one hand-off file, without the lock.
fn write(rs: &RotateState, login: &ProfileName, body: &Handoff) -> bool {
    let at = body.at;
    let model = body
        .model
        .as_deref()
        .map_or(String::new(), |m| format!("{m}."));
    let name = format!("{login}.{at}.{model}{}{SUFFIX}", std::process::id());
    let wrote = serde_json::to_vec(body)
        .map_err(std::io::Error::other)
        .and_then(|bytes| {
            ensure(rs)?;
            write_private_atomic(&dir(rs), &name, &bytes)
        });
    match wrote {
        Ok(()) => true,
        Err(e) => {
            eprintln!("amplihack: could not hand the limit record to the rotator: {e}");
            false
        }
    }
}

/// The names of the finished hand-offs waiting in the folder: regular files
/// and symlinks whose names end in `.json` and do not start with a dot. A
/// missing or unreadable folder has none.
pub fn pending(rs: &RotateState) -> BTreeSet<String> {
    let Ok(entries) = std::fs::read_dir(dir(rs)) else {
        return BTreeSet::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file() || t.is_symlink()))
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(SUFFIX) && !n.starts_with('.'))
        .collect()
}

/// Applies the waiting hand-offs to the ledger under `rs`, oldest first and
/// at most [`super::MAX_BLOCKS`] of them, and saves it once. The caller
/// holds the rotate state lock. A ledger that is missing or cannot be read
/// leaves every hand-off waiting and says nothing: the cycle reports an
/// unreadable ledger itself.
pub fn apply_pending(rs: &RotateState, now: i64, out: &mut Sink) {
    let names = pending(rs);
    if names.is_empty() {
        return;
    }
    let Ok(Some(mut l)) = rs.load_ledger() else {
        return;
    };
    let mut read: Vec<(String, Option<Handoff>)> = names
        .into_iter()
        .map(|n| (n.clone(), read_one(rs, &n)))
        .collect();
    read.sort_by_key(|(n, h)| (h.as_ref().map_or(i64::MIN, |h| h.at), n.clone()));
    read.truncate(super::MAX_BLOCKS);
    let mut inserted = Vec::new();
    let credit = credit_logins(&rs.root, home_dir().as_deref());
    for (name, h) in read {
        match h.and_then(|h| valid(&h).map(|(login, what)| (h, login, what))) {
            None => {
                remove(rs, &name);
                out.emit(now, msg::HANDOFF_REMOVED);
            }
            Some((_, login, What::Block(kind)))
                if kind != LimitKind::Spend
                    && credit.contains(&login)
                    && !is_live(rs, &l, login.as_str()) =>
            {
                remove(rs, &name);
                out.emit(now, &msg::step_limit_on_credit_login(&login, kind));
            }
            Some((h, login, what)) => match one(&mut l, &h, &login, what, now) {
                Ok(true) => inserted.push((name, login, what, h.until)),
                Ok(false) => remove(rs, &name),
                Err(why) => {
                    remove(rs, &name);
                    out.emit(now, &not_written(&login, what, why));
                }
            },
        }
    }
    if inserted.is_empty() {
        return;
    }
    if let Err(e) = rs.save_ledger(&l) {
        eprintln!("amplihack: could not write the rotate ledger: {e}");
        out.emit(now, msg::HANDOFF_NOT_SAVED);
        return;
    }
    for (name, login, what, until) in inserted {
        remove(rs, &name);
        let line = match what {
            What::Block(kind) => msg::alert_handed_on_limit_block(&login, kind, until),
            What::Model(model) => msg::handed_on_model_limit(&login, model, until),
        };
        out.emit(now, &line);
    }
}

/// The line for a hand-off that was not applied, and why.
fn not_written(login: &ProfileName, what: What, why: &str) -> String {
    match what {
        What::Block(kind) => msg::step_limit_block_not_written(login, kind, why),
        What::Model(model) => msg::step_model_limit_not_recorded(login, model, why),
    }
}

/// Issue #3627: the finished hand-off for `login` still waiting in the
/// folder that ends last, as `(at, until)`. Read without the lock by a
/// step's spend-limit wait (`limit_wait::credit_block`), for which a block
/// handed to a busy rotator stands from the moment it is handed on, so a
/// cycle that applies it and lifts it before the wait next reads the ledger
/// still ends that wait. Only a file this user wrote that parses as a
/// hand-off for `login` counts; nothing is removed.
pub(in crate::commands::profile) fn waiting_for(
    rs: &RotateState,
    login: &ProfileName,
) -> Option<(i64, i64)> {
    let prefix = format!("{login}.");
    pending(rs)
        .iter()
        .filter(|n| n.starts_with(&prefix))
        .filter_map(|n| read_one(rs, n))
        .filter(|h| valid(h).is_some_and(|(l, w)| &l == login && matches!(w, What::Block(_))))
        .map(|h| (h.at, h.until))
        .max_by_key(|&(_, until)| until)
}

/// One hand-off against the ledger: the step's own span and window check,
/// an end the cycle has already passed, then the step's own insert rules.
/// Issue #3706: a model record is checked against the record's own span
/// and goes into `model_limits`, never into the blocks.
fn one(
    l: &mut RotateLedger,
    h: &Handoff,
    login: &ProfileName,
    what: What,
    now: i64,
) -> Result<bool, &'static str> {
    let kind = match what {
        What::Block(kind) => kind,
        What::Model(model) => {
            let rec = ModelLimit {
                at: h.at,
                until: h.until,
                stated: h.stated,
                credit: h.credit,
            };
            if !rec.valid() {
                return Err(OUT_OF_RANGE);
            }
            if rec.until <= now {
                return Err(ALREADY_PASSED);
            }
            return model_limit::insert(l, login, model, rec, now);
        }
    };
    let until = bounded(h.at, h.until, kind)?;
    if until <= now {
        return Err(ALREADY_PASSED);
    }
    apply(l, login.as_str(), h.at, until, (kind, None), now)
}

/// A hand-off file as this user wrote it, or `None` for anything else: a
/// symlink, a file someone else owns or others can write, an oversized
/// file, or one that does not parse.
fn read_one(rs: &RotateState, name: &str) -> Option<Handoff> {
    match read_bounded_nofollow(&dir(rs).join(name), MAX_FILE) {
        Ok(Some((raw, m))) if trusted(&m) => serde_json::from_slice(&raw).ok(),
        _ => None,
    }
}

/// The login and what a parsed hand-off records, or `None` when either is
/// not one this module writes or the version is another. A block names its
/// kind and no model; a model record (issue #3706) names its model and no
/// kind.
fn valid(h: &Handoff) -> Option<(ProfileName, What)> {
    if h.version != VERSION {
        return None;
    }
    let what = match (&h.model, h.kind.is_empty()) {
        (Some(word), true) => What::Model(LimitModel::parse(word)?),
        (None, false) if !h.stated && !h.credit => What::Block(kind_of(&h.kind)?),
        _ => return None,
    };
    Some((ProfileName::parse(&h.login).ok()?, what))
}

/// Removes a hand-off. `remove_file` unlinks a symlink and never follows
/// it. A removal that fails leaves the file for the next cycle, which
/// finds its block already in force and keeps that block as it is.
fn remove(rs: &RotateState, name: &str) {
    if let Err(e) = std::fs::remove_file(dir(rs).join(name)) {
        eprintln!("amplihack: could not remove a limit hand-off: {e}");
    }
}

fn kind_word(kind: LimitKind) -> &'static str {
    match kind {
        LimitKind::Session => "session",
        LimitKind::Weekly => "weekly",
        LimitKind::Spend => "spend",
        LimitKind::Credits => "credits",
    }
}

fn kind_of(word: &str) -> Option<LimitKind> {
    Some(match word {
        "session" => LimitKind::Session,
        "weekly" => LimitKind::Weekly,
        "spend" => LimitKind::Spend,
        "credits" => LimitKind::Credits,
        _ => return None,
    })
}

/// Issue #3627: the block for a spend-limit answer to the rotator's own
/// entry call on `login`. With a ledger it is written as a step's block is
/// ([`super::note_limit_block`]). Before the rotator's first ledger exists
/// it is handed on, and the next cycle applies it under the lock, so the
/// answer is never lost on a first cycle.
pub(in super::super) fn entry_block(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    reset: Option<i64>,
) {
    let kind = LimitKind::Spend;
    if exists(&rs.ledger) {
        return super::note_limit_block(&rs.root, login, at, reset, kind);
    }
    let until = super::resolved_until(reset, at, kind).map(|u| bounded(at, u, kind));
    if let Some(Ok(until)) = until {
        hand_on(rs, login, at, until, kind);
    }
}
