//! The swap record (issue #2085): `<rotate dir>/swap.json`, written once per
//! rotator swap so the limit-resume hook can resume sessions stopped by a
//! usage limit. The schema and the hook's reader are in
//! `amplihack_utils::rotator_status::swap_record`. A cycle's swap writes
//! one, and so does a `profile switch` that moved a login (issue #3771,
//! [`after_switch`]). An auto-switch swap never does (D2).
//!
//! Issue #3484: a swap onto a marked overflow profile is always recorded
//! once the ledger shows it live, with `overflow` saying its tier and
//! whether a spend block stood on it. Its room is that block state, not its
//! plan figures, which a credit profile in use often has at 100%.
//!
//! Issue #3706: the record lists the models the login made live had no room
//! for at the swap (`no_room_models`), so the hook does not resume a
//! session stopped by one model's limit onto a login without room for it.
//!
//! Issue #3798: every cycle swap is recorded once the ledger shows the
//! target live, whatever its reading. A plan target without a finite
//! measured reading is written with [`plan_figures`]: its known session
//! figure and all-models week, and 100 for each unknown figure.

use super::decide::target::standing_block;
use super::decide::{Reading, Windows};
use super::ledger::high_water;
use super::ledger::model_limit::no_room_models;
use super::ledger::{RotateLedger, RotateState};
use super::log::Sink;
use super::plan_room::no_room;
use super::platform_block;
use super::settings::credit_fallback_hook::credit_room;
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::now;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::PLATFORM_TIER;
use amplihack_utils::rotator_status::swap_record::{
    OverflowTarget, SWAP_FILE, SwapReading, SwapRecord,
};

/// The log line prefix for a swap that wrote no record.
const NOT_WRITTEN: &str = "swap record not written";

/// The log line prefix for a record written with `seq` 1 because the
/// previous one could not be used.
const RESTART: &str = "swap record seq restarts at 1";

/// A percentage as stored: rounded up and clamped to `0..=255`. The caller
/// has checked it is finite.
fn percent(p: f64) -> u8 {
    p.ceil().clamp(0.0, 255.0) as u8
}

/// The figures written for a marked overflow target: each window as read
/// when it is known and finite, and 100 otherwise, so that a reader that
/// judges on the figures alone never takes an unknown window for room.
fn overflow_figures(reading: &Reading) -> (u8, u8) {
    let (session, week) = match *reading {
        Reading::Measured { session, week } => (Some(session), Some(week)),
        Reading::Exhausted { session, week } => (session, week),
        Reading::Failed => (None, None),
    };
    let known = |v: Option<f64>| v.filter(|v| v.is_finite()).map_or(100, percent);
    (known(session), known(week))
}

/// The figures written for a plan target (issue #3798). A `Measured`
/// reading with both figures finite is written as read, as before. Any
/// other reading takes the session from the reading when it is known and
/// finite, then from the probe's session window, then 0 when the probe
/// showed no session limit (D1), and otherwise 100. The week is the probe's
/// all-models week, or 100. The reading's deciding week may be a per-model
/// week, which `no_room_models` carries, so it is never written here: a
/// Fable week at 100% must not read as no room for every model. An unknown
/// figure is never 0 (S8).
fn plan_figures(reading: &Reading, windows: Option<&Windows>) -> (u8, u8) {
    if let Reading::Measured { session, week } = *reading
        && session.is_finite()
        && week.is_finite()
    {
        return (percent(session), percent(week));
    }
    let finite = |v: Option<f64>| v.filter(|v| v.is_finite());
    let read_session = match *reading {
        Reading::Measured { session, .. } => Some(session),
        Reading::Exhausted { session, .. } => session,
        Reading::Failed => None,
    };
    let session = finite(read_session)
        .or_else(|| finite(windows.and_then(|w| w.session).map(|w| w.used)))
        .map_or_else(
            || {
                if windows.is_some_and(|w| w.no_session_limit) {
                    0
                } else {
                    100
                }
            },
            percent,
        );
    let week = finite(windows.and_then(|w| w.week).map(|w| w.used)).map_or(100, percent);
    (session, week)
}

/// Issue #3867: the tier [`after_swap`] is given for a move onto the credit
/// fallback for want of plan room, written as the record's overflow tier.
/// No marked overflow profile has it (they are 1 to 9, or 10 for the API key).
pub(super) use amplihack_utils::rotator_status::swap_record::CREDIT_FALLBACK_TIER as FALLBACK_TIER;

/// Whether a spend block stands on the marked overflow profile `to`, at
/// `tier`, at `now`: its own block in `overflow_blocked`, or the API-key
/// block for the API-key profile. These are the decision's own tests of a
/// standing block. A cycle that leaves such a profile live records its room
/// with this same test (issue #3754).
pub(super) fn spend_blocked(l: &RotateLedger, to: &ProfileName, tier: u8, now: i64) -> bool {
    standing_block(&l.overflow_blocked, to, now).is_some()
        || (tier == PLATFORM_TIER && platform_block::active(l, now).is_some())
}

/// Which rotator move a swap record says the cycle made (issues #3777 and
/// #3851). A hand switch and an API-key move are [`RotatorMove::None`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RotatorMove {
    /// Not a rotator move the `move-resume` hook acts on.
    None,
    /// Between two plan logins: `rotator_plan_move`.
    Plan,
    /// To or from a credit login: `rotator_credit_move`.
    Credit,
}

/// Writes the record for a swap from `from` to `to` at `t`, whose target
/// reading `reading` was measured from `measured_at`, with the figures from
/// [`plan_figures`] and no probe windows: a figure that is not known and
/// finite is written as 100 (S8: a NaN must never read as 0% used). `seq` is the previous
/// record's plus one, or 1 when there is none or it cannot be read; a
/// previous record that exists but cannot be read or parsed is one line on
/// `out`. The write is private (0600) and atomic.
#[cfg(test)]
pub(super) fn record_swap(
    rs: &RotateState,
    out: &mut Sink,
    from: &ProfileName,
    to: &ProfileName,
    reading: &Reading,
    measured_at: i64,
    t: i64,
) -> Result<(), ProfileError> {
    record_with_affinity(
        rs,
        out,
        from,
        to,
        reading,
        None,
        measured_at,
        t,
        None,
        None,
        false,
        None,
        Vec::new(),
        RotatorMove::None,
    )
}

/// `record_swap` with the organisations and, for a marked overflow
/// target (issue #3484), `overflow`. With `overflow` the figures are from
/// [`overflow_figures`]; without, from [`plan_figures`] with `windows`, the
/// target's probe windows when it was read (issue #3798). The record is
/// always written unless the write itself fails. `no_room_models` (issue
/// #3706) is written as given.
#[allow(clippy::too_many_arguments)]
fn record_with_affinity(
    rs: &RotateState,
    out: &mut Sink,
    from: &ProfileName,
    to: &ProfileName,
    reading: &Reading,
    windows: Option<&Windows>,
    measured_at: i64,
    t: i64,
    from_org: Option<&str>,
    to_org: Option<&str>,
    explicit: bool,
    overflow: Option<OverflowTarget>,
    no_room_models: Vec<String>,
    rotator_move: RotatorMove,
) -> Result<(), ProfileError> {
    let (session, week) = match overflow {
        Some(_) => overflow_figures(reading),
        None => plan_figures(reading, windows),
    };
    let from_org = from_org.filter(|id| amplihack_utils::organisation_affinity::valid_id(id));
    let to_org = to_org.filter(|id| amplihack_utils::organisation_affinity::valid_id(id));
    let previous = match rs.read(&rs.dir.join(SWAP_FILE), "swap record") {
        Ok(None) => None,
        Ok(Some(raw)) => match serde_json::from_slice::<SwapRecord>(&raw) {
            Ok(p) => Some(p),
            Err(_) => {
                out.emit(now(), &format!("{RESTART}: previous unparsable"));
                None
            }
        },
        Err(e) => {
            out.emit(now(), &format!("{RESTART}: previous unreadable ({e})"));
            None
        }
    };
    let record = SwapRecord {
        from_org: from_org.map(str::to_owned),
        to_org: to_org.map(str::to_owned),
        affinity: explicit
            .then(|| amplihack_utils::organisation_affinity::Affinity::between(from_org, to_org)),
        seq: previous.map_or(1, |p| p.seq.saturating_add(1)),
        live_login: to.as_str().to_string(),
        from_login: from.as_str().to_string(),
        swapped_at: t,
        reading: SwapReading {
            session,
            week,
            measured_at,
        },
        overflow,
        no_room_models,
        rotator_plan_move: rotator_move == RotatorMove::Plan,
        rotator_credit_move: rotator_move == RotatorMove::Credit,
    };
    let bytes = serde_json::to_vec(&record)
        .map_err(|e| ProfileError::Io(std::io::Error::other(e.to_string())))?;
    rs.write(SWAP_FILE, &bytes)?;
    Ok(())
}

/// After a cycle's swap is saved, under the rotate lock: writes the record
/// when the ledger on disk shows `to` live. Only a ledger that cannot be
/// loaded or does not show `to` live, or a failed write, leaves it
/// unwritten, each with one log line; the swap stands and the cycle outcome
/// is unchanged. The target's reading never prevents the write (issue
/// #3798): a target with no reading in `others` is recorded as
/// `Reading::Failed`, with the figures from its probe windows.
/// `swapped_at` is when `swap_with` returned, never the cycle's start time.
///
/// `tier` is `to`'s tier when it is a marked overflow profile (issue #3484).
/// Such a target is recorded with whether a spend block stands on it in the
/// ledger just loaded.
///
/// Issue #3706: `models` is `to`'s probe windows from the cycle, if it was
/// read, and `--week-at`; with the ledger's records they give the models
/// `to` has no room for (`model_limit::no_room_models`). The windows also
/// give a plan target's figures when its reading is not finite and measured
/// (issue #3798).
///
/// Issues #3777, #3867 and #3851: `rotator_move`, decided by the cycle, is
/// written as `rotator_plan_move` (plan logins, the credit fallback at tier
/// [`FALLBACK_TIER`] among them) or `rotator_credit_move` (to or from a
/// credit login, no API-key login). Only this writer ever writes either.
#[allow(clippy::too_many_arguments)]
pub(super) fn after_swap(
    rs: &RotateState,
    out: &mut Sink,
    from: &ProfileName,
    to: &ProfileName,
    others: &[(ProfileName, Reading)],
    measured_at: i64,
    swapped_at: i64,
    organisations: (Option<&str>, Option<&str>),
    tier: Option<u8>,
    models: (Option<&Windows>, u8),
    rotator_move: RotatorMove,
) {
    let ledger = match rs.load_ledger() {
        Ok(l) => l.filter(|l| l.live.as_deref() == Some(to.as_str())),
        Err(e) => {
            out.emit(now(), &format!("{NOT_WRITTEN}: ledger: {e}"));
            return;
        }
    };
    let Some(l) = ledger else {
        out.emit(
            now(),
            &format!("{NOT_WRITTEN}: the ledger does not show {to} live"),
        );
        return;
    };
    // Issue #3867: the credit fallback, taken for want of plan room, is on
    // credits: only a spend-limit or credit-limit block takes its room.
    let overflow = tier.map(|tier| OverflowTarget {
        tier,
        spend_block: if tier == FALLBACK_TIER {
            !credit_room(&l, to, swapped_at)
        } else {
            spend_blocked(&l, to, tier, swapped_at)
        },
    });
    let reading = others
        .iter()
        .find(|(n, _)| n == to)
        .map_or(Reading::Failed, |(_, r)| *r);
    let no_room = no_room_models(&l, to, models.0, models.1, swapped_at);
    if let Err(e) = record_with_affinity(
        rs,
        out,
        from,
        to,
        &reading,
        models.0,
        measured_at,
        swapped_at,
        organisations.0,
        organisations.1,
        true,
        overflow,
        no_room,
        rotator_move,
    ) {
        out.emit(now(), &format!("{NOT_WRITTEN}: {e}"));
    }
}

/// The figures written for a hand switch onto `to` at `t` (issue #3771).
/// The switch reads no usage, so they come from the ledger's own evidence:
/// 100 on both windows while the ledger's no-room record names `to`, and
/// otherwise each window's open high-water peak for `to`, or 0 when the
/// ledger holds none. The person chose the login, so a login the ledger
/// knows nothing against counts as having room, as the switch's ledger
/// record already says (`switch::record_switch`).
fn switch_figures(l: &RotateLedger, to: &ProfileName, t: i64) -> (u8, u8) {
    if no_room::holding(l.no_room.as_ref(), t)
        .iter()
        .any(|n| n == to.as_str())
    {
        return (100, 100);
    }
    let peaks = l.high_water.applicable(to.as_str(), None, None, t);
    let figure = |p: Option<high_water::Peak>| {
        p.map(|p| p.used)
            .filter(|u| u.is_finite())
            .map_or(0, percent)
    };
    (figure(peaks.session), figure(peaks.week))
}

/// Issue #3771: after a `profile switch` moved the login from `from` to
/// `to` at `t`, under the rotate lock, writes the swap record the
/// limit-resume hook waits on, so a session stopped on a limit before the
/// switch resumes as it would after a rotator swap. Before this a switch
/// wrote only the ledger's last cycle, which no waiting hook watches, and
/// those waits logged nothing until a person typed.
///
/// The figures are [`switch_figures`]. `tier` is `to`'s tier when it is a
/// marked overflow profile, recorded with whether a spend block stands on
/// it. `no_room_models` is the ledger's standing model records for `to`.
/// No organisation outcome is written: a hand switch has no organisation
/// rule. Any reason it is not written is one log line, and the switch
/// stands.
pub(super) fn after_switch(
    rs: &RotateState,
    out: &mut Sink,
    from: &ProfileName,
    to: &ProfileName,
    t: i64,
    tier: Option<u8>,
    week_at: u8,
) {
    let l = match rs.load_ledger() {
        Ok(l) => l.unwrap_or_default(),
        Err(e) => {
            out.emit(now(), &format!("{NOT_WRITTEN}: ledger: {e}"));
            return;
        }
    };
    let (session, week) = switch_figures(&l, to, t);
    let overflow = tier.map(|tier| OverflowTarget {
        tier,
        spend_block: spend_blocked(&l, to, tier, t),
    });
    let reading = Reading::Measured {
        session: f64::from(session),
        week: f64::from(week),
    };
    let no_room = no_room_models(&l, to, None, week_at, t);
    if let Err(e) = record_with_affinity(
        rs,
        out,
        from,
        to,
        &reading,
        None,
        t,
        t,
        None,
        None,
        false,
        overflow,
        no_room,
        RotatorMove::None,
    ) {
        out.emit(now(), &format!("{NOT_WRITTEN}: {e}"));
    }
}
