//! Issue #3817: a spend limit met by a step that runs on one model, on a
//! plan login, is a limit on that model. Wired from `step_model.rs`.
//!
//! A plan login with no allowance for a model reports no week for it, and
//! its calls on that model are paid from the organisation's usage credits.
//! Once the organisation's spend limit is met, every call on that model
//! fails while the plan still serves every other model, and the message
//! names no model. Such a stop on a plan login is therefore recorded as the
//! #3706 record for the step's own model (`note_model_limit`), with its
//! ends, and hands on no limit event. The rotator's #3706 rules then move the live
//! login off for that model.
//!
//! It applies only when all of these hold, and every other case is
//! dispatched as before:
//!
//! - the limit is a spend limit whose message names no model and states no
//!   window's reset (a stated window keeps the #3702 event);
//! - the login is positively a plan login: the settings and the profile
//!   kinds were read, and it is neither an entry of `overflow=` nor an
//!   API-key profile (`credit::not_plan`). A credit login keeps #3627 and
//!   #3768, and a login whose kind cannot be read keeps its event;
//! - the step's own model can be told ([`of_tail`]): the last `--model` on
//!   its Claude tail, resolved as the launch resolves it, names exactly one
//!   model. With no `--model`, nothing else is read.
//!
//! Issue #3994, with no block (#3997): a session or weekly limit whose
//! message names no model and states no spend window, met on a positively
//! plan login by a step whose own model can be told, hands on the limit
//! event it hands on for any such stop, and with it the #3706 record of a
//! limit on the step's model ([`note_model_event`]). The record goes by the
//! model hand-off route (`step_handoff`), so the next cycle writes it into
//! `model_limits` under its lock, with one line. A limit that was on the
//! step's model is then not lost when the login's two windows show room
//! again. The record is stated, with the step's `at` and the stated reset
//! held to the kind's window and to seven days, so it ends no later than
//! the limit could. A stop that states no reset, or a stop whose model
//! cannot be told, hands on the event alone.
//!
//! The model is resolved only at such a stop, so a step that meets no limit
//! makes no extra read. Where no login can be checked (no profile root, no
//! login to name), the line names the step's model with no plan check;
//! nothing is written on those paths either way.

use super::super::credit::not_plan;
use crate::commands::launch::model_tiers::step_model_id;
use crate::commands::profile::auto_switch::kit::exists;
use crate::commands::profile::limit_wait::plan::window;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::ledger::RotateState;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::{LimitKind, LimitModel};
use std::path::Path;

/// The model a supervised Claude step runs on, read from its own tail
/// `args`: the id its last `--model` gives the launch
/// ([`step_model_id`]), when that id's words name exactly one model.
/// `None` when the tail has no `--model`, the value resolves to nothing,
/// or the id names no model or more than one.
pub fn of_tail(args: &[String]) -> Option<LimitModel> {
    step_model_id(args).as_deref().and_then(of_id)
}

/// The one model `id` names: its words, split on every character that is
/// not a letter or a digit, compared with each model's noun without regard
/// to ASCII case. `claude-opus-5[1m]` names Opus; `opusplan` names none.
fn of_id(id: &str) -> Option<LimitModel> {
    let mut named = id
        .split(|c: char| !c.is_alphanumeric())
        .filter_map(LimitModel::parse);
    let first = named.next()?;
    named.all(|m| m == first).then_some(first)
}

/// Whether a stop of `kind` stating `window` is one the step's own model
/// is read for: a spend limit that states no window's reset.
fn applies(kind: LimitKind, window: Option<LimitKind>) -> bool {
    kind == LimitKind::Spend && window.is_none()
}

/// The model a line names for a stop whose login cannot be checked: the
/// one the message `named`, else, for a spend limit stating no window, the
/// step's own (`step`, called only then).
pub fn model(
    named: Option<LimitModel>,
    kind: LimitKind,
    window: Option<LimitKind>,
    step: impl FnOnce() -> Option<LimitModel>,
) -> Option<LimitModel> {
    named.or_else(|| applies(kind, window).then(step).flatten())
}

/// Issue #3994: whether a stop of `kind` stating `window` also hands on a
/// record for the step's own model: a session or weekly limit stating no
/// spend window.
fn window_stop(kind: LimitKind, window: Option<LimitKind>) -> bool {
    matches!(kind, LimitKind::Session | LimitKind::Weekly) && window.is_none()
}

/// Whether `login` under `root` is positively a plan login: the settings
/// and the profile kinds were read, and it is in neither set
/// (`credit::not_plan`).
fn plan_login(root: &Path, login: &ProfileName) -> bool {
    not_plan(root, home_dir().as_deref()).is_some_and(|not| !not.contains(login))
}

/// The model a stop on `login` under `root` is recorded for when its
/// message named none: the step's own, for a spend limit stating no window
/// on a plan login. `step` is called only then.
fn on_plan_login(
    root: &Path,
    login: &ProfileName,
    kind: LimitKind,
    window: Option<LimitKind>,
    step: impl FnOnce() -> Option<LimitModel>,
) -> Option<LimitModel> {
    (applies(kind, window) && plan_login(root, login))
        .then(step)
        .flatten()
}

/// A limit whose message named no model, met on `login`: the #3706 record
/// for the step's own model on a plan login (see the module docs), else the
/// limit event it hands on otherwise (`note_window_limit`). Issue #3994: a
/// session or weekly limit on a plan login also hands on the record of a
/// limit on the step's own model when it can be told ([`note_model_event`]).
/// `step` is called at most once, and only at such a stop.
pub fn note_on_login(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    (kind, window): (LimitKind, Option<LimitKind>),
    step: impl FnOnce() -> Option<LimitModel>,
) {
    if window_stop(kind, window) && plan_login(root, login) {
        return match step() {
            Some(model) => note_model_event(root, login, at, until, kind, model),
            None => super::super::note_window_limit(root, login, at, until, kind, window),
        };
    }
    match on_plan_login(root, login, kind, window, step) {
        Some(model) => super::note_model_limit(root, login, at, until, model),
        None => super::super::note_window_limit(root, login, at, until, kind, window),
    }
}

/// A limit whose message named no model, met where the login cannot be
/// told; `began` is the login the attempt was launched on. On a plan login,
/// the line names the step's own model, else the kind as before. Nothing is
/// written either way.
pub fn note_unattributed(
    root: &Path,
    began: &ProfileName,
    at: i64,
    (kind, window): (LimitKind, Option<LimitKind>),
    step: impl FnOnce() -> Option<LimitModel>,
) {
    match on_plan_login(root, began, kind, window, step) {
        Some(model) => super::note_unattributed_model(root, began, at, model),
        None => super::super::note_unattributed(root, began, at, kind),
    }
}

/// Issue #3994 under #3997: a session or weekly limit of `kind` naming no
/// model, met at `at` on the plan login `login` by a step on `model`. The
/// limit event is handed on as for any such stop (`note_window_limit`),
/// and with it the record of a limit on `model`: the step's own record
/// (`model::end`) with its end held to `kind`'s window as well. The next
/// cycle writes the record by the step's insert rules. With no stated
/// reset, or a reset the record's rules refuse, only the event is handed on.
fn note_model_event(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    kind: LimitKind,
    model: LimitModel,
) {
    super::super::note_window_limit(root, login, at, until, kind, None);
    let rs = RotateState::new(root);
    if !exists(&rs.ledger) {
        return;
    }
    let Some(mut rec) = until.and_then(|u| super::end(at, Some(u), false).ok()) else {
        return;
    };
    if let Some(w) = window(kind) {
        rec.until = rec.until.min(at.saturating_add(w));
    }
    super::super::handoff::hand_on_model(&rs, login, model, rec);
}
