//! The wait itself (issue #1618), over a `WaitDeps` so tests drive it with
//! their own clock.
//!
//! The wait blocks until something it could end on may have happened
//! ([`WaitDeps::block`]): a write to one of the files its checks read, a
//! stop signal, the exit of the process that started the step, or the
//! wait's deadline, which only a wait for a stated reset has. It reads its
//! files once when it begins, and after that only after such a write, never
//! on an interval, and it launches nothing. Issue #2911 asks for a wait
//! woken by limit events, and each check below reads the file that records
//! one: the rotator's ledger and swap record, the auto-switch readings and
//! ledger, `.claude.json` and the credentials file (`wake`).
//!
//! After a write it checks, in order: the rotator's capacity, the login
//! fingerprint, another login's capacity, then the named login key. One
//! rotator write both swaps the login and records the cycle's room, and such
//! a wait ends `rotator capacity`, the reason auto-drive and operators read.
//! The pass reads the rotate ledger more than once, so before it ends
//! `login changed` on a wait that reads capacity it reads the rotator's
//! capacity again (issue #3124). The end is then `rotator capacity` whether
//! the rotator's rename landed before the pass began or part-way through it.
//! Another login's capacity ends a wait of any kind, not only a capacity wait
//! (issue #2694): a step whose own reset is hours away still moves to a login
//! with room as soon as one is seen, unless its own login changed in the
//! same write. A stop signal, the end of the step's session and the deadline
//! are checked on every wake, before the files.
//!
//! The one exception is a login-change wait (issue #2731), where both
//! capacity sources are skipped: it is waiting for an organisation spend
//! limit to be replaced by another organisation's credit, and no capacity
//! reading reports credit. The plan says so with
//! [`Plan::capacity_may_end`].
//!
//! Issue #3627: a login-change wait for a credit login's spend limit, on a
//! `$HOME/.claude` step or under an inherited credit profile, also ends when
//! the block on the login that the wait read standing no longer stands
//! ([`WaitDeps::block_ended`]), read from the rotate ledger by the rule the
//! rotator uses: `block lifted` when it ended before its own end, which the
//! rotator does when a call on the login is accepted, and `block ended` when
//! it reached its own end with no call accepted, after which the rotator
//! makes no more calls for it. That is checked last, so a login that changed
//! in the same write ends the wait `login changed`.
//!
//! Issue #3768: a wait for a one-model limit met on a credit login also ends
//! `record ended` when the login's record for the model, read standing
//! during the wait, no longer stands ([`WaitDeps::record_ended`]). It is
//! checked after everything else.
//!
//! Issue #3733: a `$HOME/.claude` step's wait also ends `credit pointer`
//! when the rotator's default pointer names an in-use credit login that the
//! pointer did not name when the attempt was launched
//! ([`WaitDeps::credit_pointed`]). The rotator writes that pointer when the
//! live login is spent and no swap can help, and the retry resolves its
//! launch again, so it runs on the credit login. It is checked after the
//! login change and other logins' capacity, so neither is renamed, and
//! before a change to a full login, which would otherwise end the wait with
//! no retry.
//!
//! Issue #3754: a change the room gate holds back because the rotator
//! records the login now live with no room ends the wait `login full`
//! ([`WaitDeps::login_full`]), after every check that could end it with a
//! retry and after one more read of the rotator's capacity. It earns no
//! retry; the caller starts that login's own wait (`full_login`).
//!
//! # The login fingerprint
//!
//! The baseline is the fingerprint read when the wait starts. A change is a
//! later reading that differs from it. A reading that could not be made,
//! such as a `.claude.json` read while another process is half-way through
//! writing it, is not a reading: it neither changes the baseline nor ends
//! the wait, and the write that completes the file wakes the wait again. A
//! baseline that could not be read is taken from the first reading that
//! can.
//!
//! For a `$HOME/.claude` step the wait also watches
//! [`WaitDeps::login_changed`], the named login key, which is anchored on a
//! reading taken *before the attempt was launched*, so a swap the
//! fingerprint's baseline absorbed is seen too. It is read last, so it
//! renames no end that already had a name.
//!
//! # The progress line
//!
//! A `progress` line is written every [`PROGRESS_SECS`] while the wait
//! lasts, so the wait wakes then too. That wake reads no file, checks no
//! account and launches nothing: it writes the line and blocks again. It is
//! there because a supervisor that watches a child for output (the idle
//! watchdog, `AMPLIHACK_IDLE_TIMEOUT_SECS`) would otherwise end a step that
//! is waiting hours for a reset, and because the line is how an operator
//! sees that the step is waiting rather than hung.
//!
//! Where no file event can be had, the wait says so once and reads nothing
//! more: it cannot see a write, so it ends on its reset, a stop signal or
//! the end of its session, and a wait with no reset waits for one of the
//! last two (`wake`). The progress wake never reads a file.

use super::events::{Event, line};
use super::plan::Plan;

/// How often a `progress` line is written.
pub(crate) const PROGRESS_SECS: i64 = 60;

/// What the wait needs from the world.
pub(crate) trait WaitDeps {
    /// The login fingerprint; only compared, never shown.
    type Print: Eq;
    /// Unix seconds.
    fn now(&mut self) -> i64;
    /// Blocks until a file the checks read may have changed, a stop signal
    /// arrives, the step's session ends, or `until` (unix seconds) comes,
    /// whichever is first. `until` is the wait's deadline or its next
    /// progress line. Returns whether the files should be read again: true
    /// after a write to one of them, false when only the time came or a
    /// signal or the session's end woke it, which the wait checks itself.
    fn block(&mut self, until: i64) -> bool;
    /// The login fingerprint, or `None` when it could not be read.
    fn fingerprint(&mut self) -> Option<Self::Print>;
    /// The login in `$HOME/.claude` is no longer the one this step's
    /// attempt ran on (issue #2731); always false for a step whose login
    /// the rotator never changes.
    ///
    /// Unlike [`WaitDeps::fingerprint`] this needs no baseline: it is
    /// anchored on a login key read before the attempt was launched. It
    /// compares names the rotator itself wrote and fails closed, so a
    /// reading that cannot be made is not a change.
    fn login_changed(&mut self) -> bool;
    /// A stop signal received, if any.
    fn signal(&mut self) -> Option<i32>;
    /// The process that started the step is gone, so nobody is left to
    /// use the retry's result.
    fn session_ended(&mut self) -> bool;
    /// The rotator recorded a cycle with capacity after `start`.
    fn rotator_capacity(&mut self, start: i64) -> bool;
    /// A reading taken after `start` shows another stored login has capacity.
    fn other_capacity(&mut self, start: i64) -> bool;
    /// Whether a login change that has been seen may end this wait: the
    /// login now live has room (issue #2857).
    ///
    /// Asked only once a change has been seen, and last in the conjunction,
    /// so a wait that sees no change makes no extra reading. A change the
    /// answer holds back is not forgotten: the wait keeps its baseline and
    /// ends on the change at the first wake where the answer is yes, which
    /// is the rotator's next write to its ledger.
    ///
    /// It has no default body on purpose. An implementor that forgot it
    /// would fail open, which is the one direction this must not fail in,
    /// so such an implementor does not compile.
    fn change_may_end(&mut self) -> bool;
    /// Issue #3754: whether a login change that [`WaitDeps::change_may_end`]
    /// held back is a change to another login the rotator records with no
    /// room. Asked only after that answer was no.
    ///
    /// True only when the rotate ledger can be read, names a login other
    /// than the one this wait is for, and records no room for it. A ledger
    /// that cannot be read, a change of fingerprint with the same login
    /// live, and every step that is not on `$HOME/.claude` answer false, so
    /// the wait goes on as before. The wait then ends `login full` and the
    /// caller starts that login's own wait.
    ///
    /// No default body, for the reason `change_may_end` has none.
    fn login_full(&mut self) -> bool;
    /// Issue #3627: how the block on the credit login this step's
    /// spend-limit wait is for, read standing during the wait, has since
    /// stopped standing, if it has: lifted before its own end, after a call
    /// on the login was accepted or a person cleared it, or ended at its own
    /// end. Always `None` for any other wait, and whenever the block cannot
    /// be read.
    fn block_ended(&mut self) -> Option<BlockEnd>;
    /// Issue #3768: the record of a one-model limit on the credit login
    /// this step's attempt started on, read standing during the wait, no
    /// longer stands (`model_record`). False for every other wait, and by
    /// default, so a wait with no such record is unchanged.
    fn record_ended(&mut self) -> bool {
        false
    }
    /// Issue #3733: the rotator's default pointer names an in-use credit
    /// login now, and did not name it when the attempt was launched, so a
    /// retry would resolve its launch to that login. False for every step
    /// not on `$HOME/.claude`, and by default.
    fn credit_pointed(&mut self) -> bool {
        false
    }
    fn log(&mut self, line: &str);
}

/// Issue #3627: how the block on the credit login a spend-limit wait is for
/// stopped standing, once the wait has read it standing (`credit_block`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BlockEnd {
    /// Before its own `until`: an accepted call lifted it, or a person ran
    /// `amplihack profile overflow clear`.
    Lifted,
    /// At or after its own `until`, the rotator's own rule for a block's
    /// end, with no call on the login accepted. The rotator calls a login
    /// only while its block stands, so it makes no more calls for this one.
    Ended,
}

/// Why the wait ended.
///
/// Every end is an event (issue #2911). Only a wait for a stated reset has
/// a deadline, and reaching it is that reset passing (`reset reached`); a
/// wait whose limit stated no usable reset has none, so no end here means
/// that time ran out.
///
/// Issue #3757: a wait for a full login that kept the deadline of the wait
/// it replaced ends there `inherited deadline`, not `reset reached`: that
/// deadline is the replaced login's, and nothing recorded room on the login
/// now live. A kept `bound=earliest_reset+margin` deadline is another
/// login's recorded block end and still ends `reset reached`
/// (`plan::after_full_login`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    ResetReached,
    /// Issue #3757: the deadline this wait kept from the wait it replaced
    /// when the login swapped to a full one ([`Plan::is_inherited`]). It
    /// earns one retry but claims nothing about the login now live.
    InheritedDeadline,
    LoginChanged,
    RotatorCapacity,
    /// A reading showed that another stored login has capacity.
    OtherCapacity,
    /// Issue #3627: the block on the credit login the wait was for ended
    /// before its own end, after a call on that login was accepted.
    BlockLifted,
    /// Issue #3627: that block reached its own end with no call on the login
    /// accepted, so the rotator makes no more calls for it, and the wait
    /// does not outlive it.
    BlockEnded,
    /// Issue #3768: the record of a one-model limit on the credit login the
    /// wait was for no longer stands: a call naming the model was accepted,
    /// or the record reached its end. It says to try now.
    RecordEnded,
    /// Issue #3754: the login in `$HOME/.claude` changed to another login
    /// the rotator records with no room. It earns no retry: the caller ends
    /// this wait and starts one for that login.
    LoginFull,
    /// Issue #3733: the rotator pointed new launches at an in-use credit
    /// login, so the retry resolves its launch to that login.
    CreditPointer,
    SessionEnded,
    Signal(i32),
}

impl End {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            End::ResetReached => "reset reached",
            End::InheritedDeadline => "inherited deadline",
            End::LoginChanged => "login changed",
            End::RotatorCapacity => "rotator capacity",
            End::OtherCapacity => "login capacity",
            End::BlockLifted => "block lifted",
            End::BlockEnded => "block ended",
            End::RecordEnded => "record ended",
            End::LoginFull => "login full",
            End::CreditPointer => "credit pointer",
            End::SessionEnded => "session ended",
            End::Signal(_) => "signal",
        }
    }

    /// Whether this end claimed the retry it earns should work, so a limit
    /// on that retry contradicts it (issue #2857).
    ///
    /// A reset that arrived, the rotator's capacity, a login change,
    /// another login's room and an accepted call on the login each say *try
    /// now*. A credit login's block that ended at its own end claims
    /// nothing: no call on the login was accepted while it stood. The
    /// session's end and a stop signal claim nothing, and run no retry, and
    /// nor does a change to a full login (issue #3754). A deadline kept from
    /// a replaced wait claims nothing either (issue #3757): it was the
    /// replaced login's deadline, and nothing recorded room on the login now
    /// live.
    pub(crate) fn said_try_now(self) -> bool {
        matches!(
            self,
            End::ResetReached
                | End::RotatorCapacity
                | End::LoginChanged
                | End::OtherCapacity
                | End::BlockLifted
                | End::RecordEnded
                | End::CreditPointer
        )
    }
}

/// Waits until `plan.until`, a login change, rotator capacity, another
/// login's capacity, the rotator's credit pointer (issue #3733), the end of
/// a credit login's block (issue #3627), the
/// end of the step's session or a stop signal. A plan
/// with no `until` ends only on one of the others. Writes only `progress`
/// lines; `start`, `end` and `resume` are the caller's.
///
/// At the deadline it ends `inherited deadline` when the plan kept that
/// deadline from a replaced wait (issue #3757), and `reset reached`
/// otherwise.
///
/// On a capacity wait the reset is the failed login's own, so reaching it
/// means that login has recovered and the step is retried.
pub(crate) fn wait<D: WaitDeps>(plan: &Plan, deps: &mut D) -> End {
    let start = deps.now();
    let mut base = deps.fingerprint();
    let mut next_progress = start.saturating_add(PROGRESS_SECS);
    // The files are read once as the wait begins, for anything written
    // between the limit and the watches being made, and then only after a
    // write.
    let mut read = true;
    loop {
        if let Some(sig) = deps.signal() {
            return End::Signal(sig);
        }
        if deps.session_ended() {
            return End::SessionEnded;
        }
        let now = deps.now();
        if plan.until.is_some_and(|until| now >= until) {
            return if plan.is_inherited() {
                End::InheritedDeadline
            } else {
                End::ResetReached
            };
        }
        if read && let Some(end) = read_files(plan, start, &mut base, deps) {
            return end;
        }
        if now >= next_progress {
            let remaining = plan
                .until
                .map(|until| u64::try_from(until.saturating_sub(now)).unwrap_or(0));
            deps.log(&line(&Event::Progress { remaining }, &chrono::Local));
            next_progress = now.saturating_add(PROGRESS_SECS);
        }
        read = deps.block(plan.until.map_or(next_progress, |u| u.min(next_progress)));
    }
}

/// The checks made after a write to one of the wait's files, in their
/// order; `Some` with the end they found.
fn read_files<D: WaitDeps>(
    plan: &Plan,
    start: i64,
    base: &mut Option<D::Print>,
    deps: &mut D,
) -> Option<End> {
    // Both capacity sources, or neither (#2731). They are read on a reset
    // wait as well as a capacity wait (#2694): whether the step may move at
    // all is `other_capacity`'s own decision, and it is false for a step
    // with no auto-switch candidate. A login-change wait reads neither,
    // because neither reports what it is waiting for.
    let capacity = plan.capacity_may_end();
    if capacity && deps.rotator_capacity(start) {
        return Some(End::RotatorCapacity);
    }
    // Issue #2857: the fingerprint says the login moved, not that the one
    // it moved to can be used. The baseline is kept when the room gate says
    // no, so the change still ends the wait at the first wake where the
    // login now live has room.
    //
    // Issue #3754: a change held back because the rotator records the new
    // login with no room ends this wait `login full`, after every check
    // that could end it with a retry, and the caller starts that login's
    // own wait. A change held back for any other reason, an unreadable
    // ledger above all, keeps the baseline as before.
    let mut full = false;
    if let Some(probe) = deps.fingerprint() {
        match base {
            None => *base = Some(probe),
            Some(b) => {
                if probe != *b {
                    if deps.change_may_end() {
                        return Some(login_change_end(capacity, start, deps));
                    }
                    full = deps.login_full();
                }
            }
        }
    }
    if capacity && deps.other_capacity(start) {
        return Some(End::OtherCapacity);
    }
    // The named login key last, so it changes no wait's reported reason,
    // and gated on room as the fingerprint is (issue #2857). The key is read
    // first, so a wait that sees no change asks nothing about room.
    if deps.login_changed() {
        if deps.change_may_end() {
            return Some(login_change_end(capacity, start, deps));
        }
        full = full || deps.login_full();
    }
    // Issue #3733: before a change to a full login, which earns no retry,
    // since the retry this earns runs on the credit login.
    if deps.credit_pointed() {
        return Some(End::CreditPointer);
    }
    if full {
        return Some(full_end(capacity, start, deps));
    }
    // Issue #3627: last, so a change of login names the end. Only a credit
    // login's spend-limit wait reads it; every other wait answers `None`.
    if let Some(e) = deps.block_ended() {
        return Some(match e {
            BlockEnd::Lifted => End::BlockLifted,
            BlockEnd::Ended => End::BlockEnded,
        });
    }
    // Issue #3768: last of all, for the same reason. Only a credit login's
    // one-model wait reads it.
    deps.record_ended().then_some(End::RecordEnded)
}

/// The end of a pass that saw the login change, once the room read has
/// said the change may end the wait.
///
/// The rotator swaps the login and records the cycle's room in one rename
/// of its ledger, and the pass reads that ledger more than once. A rename
/// that lands after the pass's first capacity read but before its change
/// check would otherwise end the wait `login changed` (issue #3124). So a
/// wait that reads capacity reads it once more here: this read sees the
/// ledger the room read saw or a newer one, and room recorded after the
/// wait's start ends the pass `rotator capacity`. A login-change wait reads
/// no capacity and ends `login changed`, as before.
fn login_change_end<D: WaitDeps>(capacity: bool, start: i64, deps: &mut D) -> End {
    if capacity && deps.rotator_capacity(start) {
        End::RotatorCapacity
    } else {
        End::LoginChanged
    }
}

/// The end of a pass that saw the login change to a login the rotator
/// records with no room (issue #3754). The rotator's capacity is read once
/// more first, for the reason [`login_change_end`] reads it (issue #3124):
/// room recorded since the pass began ends the wait `rotator capacity`, with
/// a retry, as it would have without the change.
fn full_end<D: WaitDeps>(capacity: bool, start: i64, deps: &mut D) -> End {
    if capacity && deps.rotator_capacity(start) {
        End::RotatorCapacity
    } else {
        End::LoginFull
    }
}
