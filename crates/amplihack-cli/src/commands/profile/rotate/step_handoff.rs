//! Issues #3515 and #3997: a limit a step, the stop hook, `profile
//! note-limit` or an API-key error met, handed to the next rotate cycle as a
//! one-time event, and a step's model record the rotator writes for it.
//!
//! The writer takes no lock and waits for nothing. It writes the event into
//! a file of its own in `<root>/.auto-switch.d/rotate/handoff/` and goes on.
//! One file per hand-off needs no lock: concurrent writers never write the
//! same file, and one that stops part-way leaves only a temporary file,
//! which nothing here reads.
//!
//! The rotator reads every finished hand-off in its cycle's prelude, under
//! the lock, before the snapshot ([`read_pending`]). A limit event is used
//! once: the cycle that decides counts the login as having no room for that
//! cycle only (`Extra::limited`), with one line, and only then is the file
//! removed ([`Pending::consume`]), whether or not the cycle moves. A prelude
//! that stops before the decision (hand-fix guidance, a live login it cannot
//! use, an error) removes nothing and says so in one line, so the next cycle
//! that decides reads the event. Nothing of it is stored. The watch loop
//! wakes for a new hand-off (`daemon::wake`), so a rotator that is waiting
//! reads it at once.
//!
//! Issue #3537: an event for a credit login that the ledger does not record
//! as live is removed with one line and never counted, by the rule the step
//! itself follows (`credit::is_credit_login`, `credit::is_live`), unless it
//! is a spend limit (issue #3627).
//!
//! Issue #3706: a step's record of a limit on one model is handed on the
//! same way, with `model` and `stated` in place of `kind`, when the step
//! could not take the lock. The rotator applies it into `model_limits` by
//! the step's own rules (`model_limit::insert`) and removes the file once
//! the ledger that holds it is saved. A file that is not a hand-off this
//! user wrote is removed unread, without following a symlink, and never
//! stops a cycle.

use super::super::ledger::model_limit::{self, ModelLimit};
use super::super::ledger::{MAX_RECORDS, RotateLedger, RotateState, trusted};
use super::super::log::{Sink, msg};
use super::super::spend_blocks::{
    CREDIT_LIMIT, KEY_EXHAUSTED, KEY_RATE_LIMITED, KEY_REVOKED, SESSION_LIMIT, SPEND_LIMIT,
    WEEK_LIMIT,
};
use super::credit::{credit_logins, is_live};
use super::{ALREADY_PASSED, OUT_OF_RANGE};
use crate::commands::profile::auto_switch::kit::{
    ensure_private_dir, read_bounded_nofollow, write_private_atomic,
};
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::LimitModel;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

/// The folder under the rotate directory.
const DIR: &str = "handoff";
/// The one version a hand-off is written and read at.
const VERSION: u32 = 1;
/// A hand-off is a few dozen bytes; anything larger is not one.
const MAX_FILE: u64 = 1024;
/// The suffix of a finished hand-off. A temporary file starts with a dot.
const SUFFIX: &str = ".json";

/// One hand-off as written. A limit event has `kind`; `until` is the reset
/// its message stated, or `at`, kept so that older readers parse the file.
/// Issue #3706: a model record has `model` and `stated` and no `kind`, and
/// `until` is the record's end.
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

/// What a valid hand-off records: a limit event, by its kind token, or a
/// model record.
#[derive(Clone, Copy)]
enum What {
    Limit(&'static str),
    Model(LimitModel),
}

/// The hand-off folder under `rs`.
pub fn dir(rs: &RotateState) -> PathBuf {
    rs.dir.join(DIR)
}

/// Creates the hand-off folder, private, if it is missing. The rotator
/// calls this before it watches the folder, and a writer before it writes.
pub fn ensure(rs: &RotateState) -> std::io::Result<()> {
    ensure_private_dir(&dir(rs))
}

/// Issue #3997: writes the limit event `token` (a limit kind token) for
/// `login`, met at `at`, whose message stated `reset`. `true` when it was
/// written; `false` after a line on stderr.
pub(in super::super) fn hand_on(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    reset: Option<i64>,
    token: &'static str,
) -> bool {
    let body = Handoff {
        version: VERSION,
        login: login.to_string(),
        at,
        until: reset.unwrap_or(at),
        kind: kind_word(token).to_string(),
        model: None,
        stated: false,
        credit: false,
    };
    write(rs, login, &body)
}

/// Issue #3706: writes a hand-off for `login`'s record `rec` of a limit on
/// `model`, as [`hand_on`] does for a limit event.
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
            eprintln!("amplihack: could not hand the limit to the rotator: {e}");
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

/// This cycle's limit events, each login with its kind token: what
/// [`apply_pending`] returns, and the cycle's `Extra::limited`.
pub type Events = BTreeMap<ProfileName, &'static str>;

/// This cycle's limit events as read, with the hand-off files they came
/// from. The files stay until [`Pending::consume`], so an event a cycle read
/// but did not decide on is read again by the next one (issue #3997).
#[derive(Default)]
pub struct Pending {
    events: Events,
    files: Vec<String>,
}

impl Pending {
    /// No limit event was read.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The cycle decides on these events: one line for each login, the files
    /// removed, and the events returned for `Extra::limited`.
    pub fn consume(self, rs: &RotateState, now: i64, out: &mut Sink) -> Events {
        for (login, token) in &self.events {
            out.emit(now, &msg::limit_event(login, token));
        }
        for name in &self.files {
            remove(rs, name);
        }
        self.events
    }

    /// The cycle stopped before its decision: the files are left for the next
    /// cycle, with one line saying how many.
    pub fn keep(self, now: i64, out: &mut Sink) {
        if !self.is_empty() {
            out.emit(now, &msg::limit_events_kept(self.files.len()));
        }
    }
}

/// Reads the waiting hand-offs under `rs` and consumes the limit events at
/// once ([`read_pending`] then [`Pending::consume`]): what the prelude does
/// on its way to a decision, for tests that stand in for it.
#[cfg(test)]
pub fn apply_pending(rs: &RotateState, now: i64, out: &mut Sink) -> Events {
    read_pending(rs, now, out).consume(rs, now, out)
}

/// Reads the waiting hand-offs under `rs`, oldest first and at most
/// [`MAX_RECORDS`] of them. The caller holds the rotate state lock.
///
/// Issue #3997: each limit event is returned in [`Pending`], its file left in
/// place until the cycle consumes it; a later event for the same login
/// replaces an earlier one. A malformed file, and an event for a credit login
/// that is not live, are removed here with their line, since nothing decides
/// on them. Issue #3706: model records are applied to the ledger and saved
/// once; a ledger that is missing, cannot be read or cannot be saved leaves
/// those files waiting.
pub fn read_pending(rs: &RotateState, now: i64, out: &mut Sink) -> Pending {
    let mut events = Pending::default();
    let names = pending(rs);
    if names.is_empty() {
        return events;
    }
    let mut ledger = rs.load_ledger().ok().flatten();
    let mut read: Vec<(String, Option<Handoff>)> = names
        .into_iter()
        .map(|n| (n.clone(), read_one(rs, &n)))
        .collect();
    read.sort_by_key(|(n, h)| (h.as_ref().map_or(i64::MIN, |h| h.at), n.clone()));
    read.truncate(MAX_RECORDS);
    let mut inserted = Vec::new();
    let credit = credit_logins(&rs.root, home_dir().as_deref());
    for (name, h) in read {
        match h.and_then(|h| valid(&h).map(|(login, what)| (h, login, what))) {
            None => {
                remove(rs, &name);
                out.emit(now, msg::HANDOFF_REMOVED);
            }
            Some((_, login, What::Limit(token))) => {
                let live = ledger
                    .as_ref()
                    .is_some_and(|l| is_live(rs, l, login.as_str()));
                if token != SPEND_LIMIT && credit.contains(&login) && !live {
                    remove(rs, &name);
                    out.emit(now, &msg::limit_on_credit_login(&login, token));
                } else {
                    events.events.insert(login, token);
                    events.files.push(name);
                }
            }
            Some((h, login, What::Model(model))) => {
                let Some(l) = ledger.as_mut() else { continue };
                match one(l, &h, &login, model, now) {
                    Ok(true) => inserted.push((name, login, model, h.until)),
                    Ok(false) => remove(rs, &name),
                    Err(why) => {
                        remove(rs, &name);
                        out.emit(now, &msg::step_model_limit_not_recorded(&login, model, why));
                    }
                }
            }
        }
    }
    let Some(l) = ledger.filter(|_| !inserted.is_empty()) else {
        return events;
    };
    if let Err(e) = rs.save_ledger(&l) {
        eprintln!("amplihack: could not write the rotate ledger: {e}");
        out.emit(now, msg::HANDOFF_NOT_SAVED);
        return events;
    }
    for (name, login, model, until) in inserted {
        remove(rs, &name);
        out.emit(now, &msg::handed_on_model_limit(&login, model, until));
    }
    events
}

/// Issue #3706: one model record against the ledger: the record's own span,
/// an end the cycle has already passed, then the step's own insert rules
/// into `model_limits`.
fn one(
    l: &mut RotateLedger,
    h: &Handoff,
    login: &ProfileName,
    model: LimitModel,
    now: i64,
) -> Result<bool, &'static str> {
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
    model_limit::insert(l, login, model, rec, now)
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
/// not one this module writes or the version is another. A limit event names
/// its kind and no model; a model record (issue #3706) names its model and
/// no kind.
fn valid(h: &Handoff) -> Option<(ProfileName, What)> {
    if h.version != VERSION {
        return None;
    }
    let what = match (&h.model, h.kind.is_empty()) {
        (Some(word), true) => What::Model(LimitModel::parse(word)?),
        (None, false) if !h.stated && !h.credit => What::Limit(kind_of(&h.kind)?),
        _ => return None,
    };
    Some((ProfileName::parse(&h.login).ok()?, what))
}

/// Removes a hand-off. `remove_file` unlinks a symlink and never follows
/// it. A removal that fails leaves the file for the next cycle.
fn remove(rs: &RotateState, name: &str) {
    if let Err(e) = std::fs::remove_file(dir(rs).join(name)) {
        eprintln!("amplihack: could not remove a limit hand-off: {e}");
    }
}

/// The word a limit kind token is written with. The four step limits keep
/// the words older binaries read; the API-key errors are written as their
/// own tokens.
fn kind_word(token: &'static str) -> &'static str {
    match token {
        SESSION_LIMIT => "session",
        WEEK_LIMIT => "weekly",
        SPEND_LIMIT => "spend",
        CREDIT_LIMIT => "credits",
        other => other,
    }
}

/// The limit kind token a written word names, or `None` for any other word.
fn kind_of(word: &str) -> Option<&'static str> {
    Some(match word {
        "session" => SESSION_LIMIT,
        "weekly" => WEEK_LIMIT,
        "spend" => SPEND_LIMIT,
        "credits" => CREDIT_LIMIT,
        KEY_EXHAUSTED => KEY_EXHAUSTED,
        KEY_REVOKED => KEY_REVOKED,
        KEY_RATE_LIMITED => KEY_RATE_LIMITED,
        _ => return None,
    })
}
