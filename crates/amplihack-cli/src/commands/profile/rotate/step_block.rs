//! The block a failed agent step records for the login it ran under (issues
//! #2890, #2911).
//!
//! The rotator's `/usage` probe cannot see an individual spend limit, and it
//! learns of a session or weekly limit only on its own cycle, minutes after
//! the step that met one. The step is the first witness either way, so it
//! writes the block itself, into the same `overflow_blocked` map and with
//! the same `spend_limit` reason the rotator already uses. Nothing else
//! changes: `active_blocks` and `prune_blocks` expire it at its end (the
//! stated reset, held to the kind's window), `profile overflow clear`
//! removes it, and every reader that already honours a block honours this
//! one.
//!
//! The reason stays `spend_limit` for every kind on purpose. `valid_overflow`
//! refuses a whole ledger holding a block with any other reason, so a host
//! still running an older binary would lose its rotator on the first cycle
//! after reading a ledger this writer had widened. The *kind* is not lost: it
//! names the limit in the ALERT line and on the step's own stderr, and
//! (issue #3505) the record states it in `kind`, a field every reader that
//! reads blocks ignores when it does not know it (`OverflowBlock` has ignored
//! unknown fields since #1695). A session or week block then ends as soon as
//! a later reading shows its window has reset (`spend_blocks::window_reset`);
//! an older rotator that saves the ledger drops the field, and the block then
//! stands until its end, as before.
//!
//! Issues #3277 and #3627: for a `$HOME/.claude` step, the block is written
//! for the login the attempt started on, read in `~/.claude` at its launch
//! ([`refused_login`]). A limit the attempt meets after the rotator swapped
//! `~/.claude` is still that login's, so a block for the login live at the
//! end would be written for the wrong login. When the starting login cannot
//! be told, nothing is written and the reason is `live login unknown`,
//! because a block on the wrong login keeps a login with room out of
//! rotation while the full one stays live.
//!
//! Issue #3537: two limits write no block. A session, week or credits limit
//! met on a credit login (a login in the overflow order that is not an
//! API-key profile, [`credit::is_credit_login`]) that the ledger does not
//! record as live is that login's own probe's to judge: a full window is its
//! normal state while it serves overflow. Issue #3568: on the live credit
//! login such a limit writes a block, as on a plan login, so the cycle leaves
//! a login that declines calls; `live` is read again under the lock. Issue
//! #3627: a spend limit writes a block on any credit login, live or not,
//! because the probe cannot see one. A limit on one model, such as
//! the Fable limit ([`note_model_limit`]), leaves the login free for every
//! other model; issue #3706: it is recorded per login and model instead
//! (`step_model.rs`). Each gives one line, on stderr and in the rotate log. A
//! step's block on a plan login ends once a reading taken after its `at`
//! shows both windows below 100% (`spend_blocks::window_reset`), and the
//! auto-switch readers read it the same way ([`standing_blocks`]).
//!
//! This is data the rotator reads, not a gate. [`note_limit_block`] returns
//! `()` so that no caller can branch on the outcome: whatever happens here,
//! the step goes on to plan its wait exactly as it would have. Every failure
//! is reported and nothing is stored. Most failures give one line on stderr
//! and in the rotate log. Some give a line on stderr only: no ledger under
//! the root (step 0), a ledger gone before the load (step 4), a block that
//! already stands (step 5), and, issue #3763, a limit with no login to name
//! or no kind to read (`step_no_login.rs`), and a limit on one model with no
//! login to name (`step_model.rs`). Issue #3392: `note-limit` logs steps 4
//! and 5, and a block handed on, in the rotate log too (`step_logged.rs`).
//!
//! The order is fixed, and each step exists for a reason:
//!
//! 0. **The ledger exists** under the root the caller gave, which callers
//!    take from [`ledger_root`] (issue #3663). A step never creates the
//!    rotator's state, and a host with no rotator writes nothing to any
//!    rotate log; issue #3663: the step's stderr says no block was written,
//!    with no path. It is asked before the reset is resolved, so an
//!    unresolvable reset on such a host writes no log line either. Then,
//!    issue #3537: a credit login that is not live writes nothing for a
//!    limit other than a spend limit (#3627), with one line. It is asked
//!    before the reset, so such a login's message that states none gets
//!    that line and not the no-reset one.
//! 1. **The reset resolves** ([`resolved_until`]). A spend limit that states
//!    none falls back to the monthly reset the rotator already assumes; any
//!    other kind with no stated reset writes nothing, because a block with
//!    an invented end would hold a healthy login out of rotation.
//! 2. **The span is valid, and the block is held to its kind's window**
//!    ([`bounded`]). The stated reset must pass [`valid_span`], the loader's
//!    own rule: a block outside it would make the whole ledger unreadable on
//!    the next load, which would stop the rotator's prelude on every cycle.
//!    Then a session block is cut to at most five hours and a weekly block
//!    to at most seven days, however far away the message put the reset.
//!    The step cannot tell the harness's own message from a model that
//!    printed one as its last line, so this is what limits how long a forged
//!    session or weekly message can keep a healthy login out of rotation. A
//!    genuine reset always falls inside its window, so a genuine message is
//!    never shortened. A spend or credit limit has no fixed window and keeps
//!    the span rule alone.
//! 3. **The lock**, waited for at most [`CLEAR_LOCK_WAIT`] and then given
//!    up. A busy rotator can hold a step up for that long and no longer;
//!    there is no retry, so the wait has a ceiling even under contention.
//!    The block is then handed to the rotator instead ([`handoff`], issue
//!    #3515), which applies it under the lock at its next cycle by the same
//!    rules ([`apply`]). Only a hand-off that cannot be written is lost.
//! 4. **Load**; a ledger that disappeared between 0 and 3 is left alone,
//!    with a line on stderr (issue #3755).
//! 5. **Expired blocks are pruned**, so that a block left for this login is
//!    an active one. **It is then kept as it is**: never extended, never
//!    alerted about twice. Issue #3755: the step's stderr says so.
//! 6. **The cardinality cap**, before the insert.
//! 7. **Save**; the lock is released as `store` returns.
//! 8. **Log**, outside the lock.

use super::control::CLEAR_LOCK_WAIT;
pub use super::control::ledger_root;
use super::ledger::{
    MAX_BLOCKS, OverflowBlock, RotateLedger, RotateState, SPEND_LIMIT, prune_blocks, spend_reset,
};
use super::log::msg;
use super::spend_blocks::{CREDIT_LIMIT, SESSION_LIMIT, WEEK_LIMIT, valid_span};
use crate::commands::profile::auto_switch::kit::{State, exists};
use crate::commands::profile::limit_wait::plan::window;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::usage_cmd::home_dir;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use std::path::Path;

/// Issue #3515: the block a step could not store because the rotator held
/// the lock, handed to the rotator to apply. Wired from here rather than
/// from `rotate/mod.rs`, which is at its 400-line budget.
#[path = "step_handoff.rs"]
pub(in crate::commands::profile) mod handoff;

/// Issue #3277: which login a `$HOME/.claude` step's limit was met on.
#[path = "step_attribution.rs"]
mod attribution;
pub(crate) use attribution::login_moved;
pub use attribution::no_store_line;
pub use attribution::{note_unattributed, refused_login, started_on_credit_login, writes_block};

/// Issues #3537 and #3706: a limit on one model writes no block; it is
/// recorded per login and model, and never dropped without a line.
#[path = "step_model.rs"]
pub(super) mod model;
/// Issue #3768: the marker a step holds while it waits on a limit naming a model.
pub(in crate::commands::profile) use super::spend_blocks::model_wait::hold as hold_model_wait;
pub use model::{no_store_model_line, note_credit_model_limit, note_model_limit};
pub use model::{note_model_no_login, note_unattributed_model, spend};

#[path = "step_logged.rs"]
mod logged;
/// Issue #3755: the lines for a limit that stores no block and has no other.
/// Issue #3763: on stderr only. Issue #3392: logged for `note-limit`.
#[path = "step_no_login.rs"]
mod no_login;
pub use logged::every_outcome_logged;
#[cfg(test)]
pub(super) use no_login::SAID;
#[cfg(test)]
#[path = "step_test_hook.rs"]
mod test_hook;
pub use no_login::{note_no_kind, note_no_login};
#[cfg(test)]
pub(super) use test_hook::BEFORE_STORE;

/// Issue #3537: credit logins, on which a step writes no block.
#[path = "step_credit.rs"]
pub(super) mod credit;
pub use credit::note_window_block;

/// Issue #3537: the blocks the auto-switch readers act on.
#[path = "step_room.rs"]
pub(crate) mod room;
pub use room::earliest_end;
pub(crate) use room::{full_reading, standing_blocks};

/// Why a block was not stored. A closed set of fixed strings: the ALERT
/// lines interpolate one of these, a parsed [`ProfileName`], a
/// [`LimitKind`]'s own noun and a formatted time, and nothing else. No
/// limit-message text, no reset as read, no process output and no path can
/// reach the log through them.
const OUT_OF_RANGE: &str = "stated reset out of range";
const ALREADY_PASSED: &str = "stated reset already passed";
const NO_RESET: &str = "no stated reset";
const BUSY: &str = "rotator busy";
const UNREADABLE: &str = "ledger unreadable";
const NOT_WRITTEN: &str = "ledger not written";
const TOO_MANY: &str = "too many blocks";
/// Issue #3568: under the lock, the credit login was not live; it gives its own line.
const NOT_LIVE: &str = "credit login not live";
/// Records `login` as blocked from `at` until `until` in the rotate ledger
/// under `root`, with one ALERT naming `kind`.
///
/// `at` is the real clock and `until` the reset the limit message stated,
/// moved onto the same clock by the caller, or `None` when the message
/// stated none. Both are checked here before anything is written.
///
/// Never ends, delays or refuses the run, and never panics: every outcome
/// but a stored block is a line on stderr, and in the rotate log unless the
/// module docs name it as stderr only. The return type is what enforces
/// that; there is nothing for a caller to branch on.
pub fn note_limit_block(
    root: &Path,
    login: &ProfileName,
    at: i64,
    until: Option<i64>,
    kind: LimitKind,
) {
    let rs = RotateState::new(root);
    // 0. No ledger: the rotator has never run under this root, so there is
    //    nothing that reads a block and nothing to create. Hoisted above the
    //    resolution below so that a host with no rotator writes nothing to
    //    any rotate log whatever the message said; issue #3663: stderr says
    //    so, with no path.
    if !exists(&rs.ledger) {
        return no_login::stderr_line(&attribution::no_ledger_line(login, kind));
    }
    // Issues #3537 and #3568: a credit login is blocked only while it is live.
    // Issue #3627: for a spend limit it is blocked whether live or not.
    let home = home_dir();
    let credit = kind != LimitKind::Spend && credit::is_credit_login(root, home.as_deref(), login);
    if credit && !credit::live_in(&rs, login) {
        return report(&rs, at, &msg::step_limit_on_credit_login(login, kind));
    }
    let until = match resolved_until(until, at, kind)
        .ok_or(NO_RESET)
        .and_then(|until| bounded(at, until, kind))
    {
        Ok(until) => until,
        Err(why) => {
            let line = msg::step_limit_block_not_written(login, kind, why);
            return report(&rs, at, &line);
        }
    };
    #[cfg(test)]
    test_hook::before_store(&rs);
    let logged = |line: &str| logged::stderr_only(&rs, at, line, no_login::stderr_line);
    match store(&rs, login, at, until, kind, credit) {
        Ok(Some(until)) => report(&rs, at, &msg::alert_step_limit_block(login, kind, until)),
        Ok(None) => logged(&no_login::not_stored_line(login, kind, no_login::STANDS)),
        Err(no_login::GONE) => logged(&no_login::not_stored_line(login, kind, no_login::GONE)),
        Err(NOT_LIVE) => report(&rs, at, &msg::step_limit_on_credit_login(login, kind)),
        // Issue #3515: the rotator held the lock; the block is handed to it,
        // not lost, and the rotator logs one line when it applies the block.
        Err(BUSY) if handoff::hand_on(&rs, login, at, until, kind) => {
            logged(&msg::step_limit_block_handed_on(login, kind))
        }
        Err(why) => report(
            &rs,
            at,
            &msg::step_limit_block_not_written(login, kind, why),
        ),
    }
}

/// The end of the block to write, or `None` when none can be known.
///
/// A spend limit that states no reset falls back to [`spend_reset`], the
/// month boundary the rotator already assumes for one; that is the only
/// assumption made anywhere here. Every other kind writes nothing rather
/// than invent an end, because a block that outlives the limit keeps a
/// healthy login out of rotation.
fn resolved_until(until: Option<i64>, at: i64, kind: LimitKind) -> Option<i64> {
    match (until, kind) {
        (Some(u), _) => Some(u),
        (None, LimitKind::Spend) => Some(spend_reset(at)),
        (None, _) => None,
    }
}

/// Step 2: the end of the block to store, or one of the fixed reasons
/// above.
///
/// The loader's span rule is applied to the reset as stated, before the
/// kind's window shortens it, so a reset the loader would refuse is still
/// reported as out of range. The window then gives the end that is stored:
/// the stated reset or the kind's [`window`] from `at`, whichever comes
/// first. The usage-limit wait holds a stated reset to the same windows.
fn bounded(at: i64, until: i64, kind: LimitKind) -> Result<i64, &'static str> {
    // A reset the clock has already gone past is named separately:
    // `valid_span` refuses it for the same reason it refuses a reset beyond
    // its 62 days, but the two read nothing alike to whoever finds the
    // ALERT, so the lapsed one is taken first and `OUT_OF_RANGE` keeps the
    // rest.
    if until <= at {
        return Err(ALREADY_PASSED);
    }
    if !valid_span(&OverflowBlock::spend_limit_until(at, until)) {
        return Err(OUT_OF_RANGE);
    }
    Ok(match window(kind) {
        Some(window) => until.min(at.saturating_add(window)),
        None => until,
    })
}

/// The token the record states its limit with (issue #3505): the kinds
/// `spend_blocks` already names.
fn kind_token(kind: LimitKind) -> &'static str {
    match kind {
        LimitKind::Session => SESSION_LIMIT,
        LimitKind::Weekly => WEEK_LIMIT,
        LimitKind::Spend => SPEND_LIMIT,
        LimitKind::Credits => CREDIT_LIMIT,
    }
}

/// Steps 3 to 7, for an end [`bounded`] has already checked.
/// `Ok(Some(until))` stored a block, `Ok(None)` found one standing,
/// `Err(why)` is one of the fixed reasons above (issue #3755: a ledger
/// gone since step 0 is `GONE`, and gets a stderr line only). The lock is released on
/// every path before this returns, so the log append never holds it.
/// `credit`: `login` is a credit login, stored only while it is live.
fn store(
    rs: &RotateState,
    login: &ProfileName,
    at: i64,
    until: i64,
    kind: LimitKind,
    credit: bool,
) -> Result<Option<i64>, &'static str> {
    // 3. The rotate state lock, as `profile overflow clear` takes it. No
    //    retry loop: a rotator that holds it longer is handed the block
    //    (issue #3515).
    let state = State::new(&rs.root).map_err(|e| {
        eprintln!("amplihack: could not open the rotate state: {e}");
        NOT_WRITTEN
    })?;
    let _lock = match state.try_lock(CLEAR_LOCK_WAIT) {
        Ok(Some(lock)) => lock,
        Ok(None) => return Err(BUSY),
        Err(e) => {
            eprintln!("amplihack: could not take the rotate state lock: {e}");
            return Err(NOT_WRITTEN);
        }
    };
    // 4. Load under the lock. A ledger removed since step 0 is left alone:
    //    returning here is what keeps the writer from creating one.
    let mut l = match rs.load_ledger() {
        Ok(Some(l)) => l,
        Ok(None) => return Err(no_login::GONE),
        Err(e) => {
            eprintln!("amplihack: could not read the rotate ledger: {e}");
            return Err(UNREADABLE);
        }
    };
    // Issue #3568: the rotator may have left the credit login meanwhile.
    if credit && !credit::is_live(rs, &l, login.as_str()) {
        return Err(NOT_LIVE);
    }
    // 5. and 6., shared with the rotator's hand-off path.
    if !apply(&mut l, login.as_str(), at, until, kind, at)? {
        return Ok(None);
    }
    // 7. Save. The lock is released as this returns, before the log
    //    append in `report`.
    rs.save_ledger(&l).map_err(|e| {
        eprintln!("amplihack: could not write the rotate ledger: {e}");
        NOT_WRITTEN
    })?;
    Ok(Some(until))
}

/// Steps 5 and 6 on a ledger loaded under the lock: `Ok(true)` inserted
/// the block, `Ok(false)` found an active one for `login` and kept it as it
/// is, `Err(TOO_MANY)` met the cap. `now` is the time blocks are pruned at:
/// the step's own `at`, or the rotator's cycle time for a hand-off.
fn apply(
    l: &mut RotateLedger,
    login: &str,
    at: i64,
    until: i64,
    kind: LimitKind,
    now: i64,
) -> Result<bool, &'static str> {
    // 5. Pruning first leaves only blocks in force at `now`, so the
    //    membership test below is the active-block test. An active block
    //    stands as it is: no extension and no second ALERT, so a run of
    //    failing steps writes one line, not one per step.
    prune_blocks(l, now);
    if l.overflow_blocked.contains_key(login) {
        return Ok(false);
    }
    // 6. The cap the loader enforces, checked before the insert.
    if l.overflow_blocked.len() >= MAX_BLOCKS {
        return Err(TOO_MANY);
    }
    // Issue #3505: the record states its kind; older readers ignore it.
    let block = OverflowBlock {
        kind: Some(kind_token(kind).to_string()),
        ..OverflowBlock::spend_limit_until(at, until)
    };
    l.overflow_blocked.insert(login.to_string(), block);
    Ok(true)
}

/// One line on stderr, where the step's own output goes, and one in the
/// rotate log, beside the rotator's own spend-block lines. A log that cannot
/// be written is a warning and nothing more.
pub(in crate::commands::profile) fn report(rs: &RotateState, at: i64, line: &str) {
    eprintln!("{line}");
    let wrote = rs.ensure().map_err(|e| e.to_string()).and_then(|()| {
        let mut log = super::log::RotateLog::open(&rs.log, &rs.log1).map_err(|e| e.to_string())?;
        log.write(at, line).map_err(|e| e.to_string())
    });
    if let Err(e) = wrote {
        eprintln!("warning: could not write the rotate log: {e}");
    }
}
