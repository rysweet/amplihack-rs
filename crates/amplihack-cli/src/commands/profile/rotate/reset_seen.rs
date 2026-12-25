//! Issue #4031, point 2: the end of a peak before its window resets.
//!
//! A login's owner can have its allowance reset in the middle of a window.
//! Its figures then fall while the window's stated end stays ahead, and the
//! peak (`high_water.rs`) would hide the new figures until that end.
//!
//! One low reading is not enough to tell that from an old answer: a direct
//! read has returned a stored figure before (issue #3392). So the first
//! direct reading below a peak is only noted, and a second one, made in a
//! later cycle, ends the peak. A direct reading that is not low clears the
//! note. A passive or kept reading, a failed read and a reading of an earlier
//! window say nothing either way. The session and the week are judged apart.
//!
//! Issue #4125: a direct reading that another process stored in `usage.json`
//! counts once (`Low::seen`), as of the time it was read, when it is newer than
//! the last one that counted. While others store them, the watch makes none.
//!
//! A `/usage` text answer is not a direct reading, so it counts as neither of
//! the two. One text answer ends the week's peak alone when its week is below
//! it and its session shows that the answer is current: a point or more above
//! the session's peak in the same window, or in a later session window
//! (`usage_older::current`, the rule the live step uses too). The live login
//! is often read by the text alone, which gives no direct reading. The ledger
//! drops a session peak when its window ends, so the watch holds the session
//! it last read of each login (`Low::last`).
//!
//! The login's model figures observed before the first low reading go with
//! the peak, except one that was read after the reset ([`fallen_since`]).
//!
//! The ledger keeps a bounded number of logins (`high_water.rs`), so a login
//! can have no week peak. Its model figures would then outlive a reset. The
//! watch therefore holds the highest week it has read of each login in its
//! window (`Low::top`), and one direct reading a point or more below that,
//! with no peak above the reading, ends the model figures from before it. A
//! text answer is compared with it too. In the first direct reading that a watch
//! counts, a stored model week from before the reset ([`StoredWeek::before`])
//! shows it. One is enough here: a login with no figure for a model is read
//! for it before it is taken (issue #4026), so an old answer costs one text.
//!
//! The login the cycle read for `walk_recheck.rs` is decided on that reading
//! from the first low one. Its kept reading had no room, and so has its peak,
//! so it would otherwise not come back into use in the cycle that reads it.
//! The peak stays in the ledger until the second. A login the rotator left
//! while it was full (`swapped_away`) waits for the second, so that one old
//! answer straight after a swap cannot bring it back (issue #3181).
//!
//! The notes and the highest figures are held in memory (`Stored::lows`), so a
//! restart costs one more low reading and the ledger's format is unchanged.

use super::super::RotateLedger;
use super::{Peak, Peaks, Win, figures, open, resets};
use crate::commands::profile::auto_switch;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::rotate::cycle::Ctx;
use crate::commands::profile::rotate::decide::Probed;
use crate::commands::profile::rotate::decide::target_seen::Extra;
use crate::commands::profile::rotate::fresh::live::{Window, window};
use crate::commands::profile::rotate::fresh::made_read;
use crate::commands::profile::rotate::fresh_msg::{self, ResetBy};
use crate::commands::profile::rotate::observe::model_evidence::{Known, StoredWeek};
use crate::commands::profile::rotate::observe::{Probes, Snap};
use crate::commands::profile::usage_older::{Figure, above, current, older_of};
use amplihack_utils::limit_model::LimitModel;
use std::collections::HashMap;

/// How far below a peak a reading is low, in points, so that rounding does
/// not end one.
const LOWER_BY: f64 = 1.0;

/// The first direct reading below a peak.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Mark {
    /// When it was read, or its cycle started measuring, epoch seconds.
    at: i64,
    /// From when the login's model figures count, once it ends the peak.
    since: i64,
    /// Whether the login is decided on its reading as read.
    as_read: bool,
}

/// The marks of a login's two windows.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Low {
    session: Option<Mark>,
    week: Option<Mark>,
    /// The highest all-models week read of the login in its window.
    top: Option<Figure>,
    /// The same for its session, for when the ledger has no session peak.
    last: Option<Figure>,
    /// When its week was last read as high as `top`.
    top_at: Option<i64>,
    /// Issue #4125: up to when its direct readings have counted.
    seen: Option<i64>,
}

impl Low {
    /// Whether a first low reading waits for a second one.
    pub fn waits(&self) -> bool {
        self.since().is_some()
    }

    /// The earlier mark's: model figures from before it are not counted.
    fn since(&self) -> Option<i64> {
        [self.session, self.week]
            .iter()
            .flatten()
            .map(|m| m.since)
            .min()
    }
}

/// The marks by login, for the life of the watch process.
pub type Lows = HashMap<ProfileName, Low>;

/// The login a cycle read for `walk_recheck.rs`, and how: by its `/usage`
/// text, or directly.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Rechecked {
    pub name: ProfileName,
    pub text: bool,
}

/// The cycle a reading was made in.
#[derive(Clone, Copy)]
pub struct Read<'a> {
    /// When the cycle started measuring, epoch seconds.
    pub at: i64,
    /// The login it read for `walk_recheck.rs`, and its view of `usage.json`.
    pub extra: &'a Extra,
}

/// The mark of one window after a reading of `used` in the window resetting
/// at `resets`, and whether the reading ends `peak`. `new` is the mark a
/// first low reading leaves. The mark of an ended peak is kept, for the
/// caller to drop with the peak.
fn judge(
    mark: Option<Mark>,
    peak: Option<Peak>,
    (used, resets): (Option<f64>, Option<i64>),
    new: Mark,
) -> (Option<Mark>, bool) {
    let Some(peak) = peak else {
        return (None, false);
    };
    let Some(used) = used else {
        return (mark, false);
    };
    match window(Some(peak.resets_at), resets) {
        Window::Earlier => (mark, false),
        Window::Later => (None, false),
        Window::Same | Window::Unknown if used + LOWER_BY <= peak.used => {
            let first = mark.unwrap_or(new);
            (Some(first), first.at < new.at)
        }
        Window::Same | Window::Unknown => (None, false),
    }
}

/// What a reading makes of a login's marks.
struct After {
    /// The marks after it.
    next: Low,
    /// Those of them whose peak it ends.
    ended: Low,
    /// From when the model figures count, if it is a direct reading that shows
    /// a reset of a week with no peak above it (module documentation).
    fell: Option<i64>,
}

/// Issue #4125: from when a login's model figures count after a direct reading
/// made at `at` showed that its all-models week fell to `week`: from the first
/// of the stored model `weeks` read after the fall, else from `at`. One was,
/// when it is not from before it ([`StoredWeek::before`]) and is later than
/// the last higher week, read at `top_at` or with another model week.
fn fallen_since(weeks: &[StoredWeek], top_at: Option<i64>, week: Option<Figure>, at: i64) -> i64 {
    let of = |before| move |w: &&StoredWeek| week.and_then(|week| w.before(week)) == Some(before);
    let high = weeks.iter().filter(of(true)).map(|w| w.read);
    let high = high.max().max(top_at);
    let after = weeks.iter().filter(of(false)).map(|w| w.read);
    let after = after.filter(|read| high.is_some_and(|high| high < *read));
    after.fold(at, i64::min)
}

/// What `p` makes of the marks `low` of `name`.
fn after(
    low: Low,
    (l, name): (&RotateLedger, &ProfileName),
    p: &Probed,
    read: Read<'_>,
    now: i64,
) -> After {
    let peaks = l.high_water.0.get(name.as_str());
    let peaks = peaks.cloned().unwrap_or_default();
    let (session_peak, week_peak) = (open(peaks.session, now), open(peaks.week, now));
    // Read in a session window that has since reset: an old reading.
    let old = resets(p.windows.session).is_some_and(|r| r <= now);
    let known = read.extra.model_evidence.as_ref().and_then(|k| k.get(name));
    // Issue #4125: a direct reading of another process, not counted before.
    let stored = known
        .and_then(|k| k.direct_at)
        .filter(|&at| p.passive && !p.carried && p.observed_at == Some(at) && low.seen < Some(at));
    let made = made_read(p, read.at).then_some(read.at);
    let at = made.or(stored).filter(|_| !old);
    let figure = figures(p).1.map(|used| (used, resets(p.windows.week)));
    let session_read = figures(p).0.map(|used| (used, resets(p.windows.session)));
    let held = peak(session_peak).or(low.last);
    let highest_week = peak(week_peak).or(low.top);
    if at.is_some() && p.text && text_shows_reset(held, highest_week, p, read.at) {
        let mark = Mark {
            at: read.at,
            since: read.at,
            as_read: true,
        };
        let ended = Low {
            week: Some(mark),
            ..Low::default()
        };
        let next = Low {
            week: Some(mark),
            top: figure,
            top_at: Some(read.at),
            last: session_read,
            ..low
        };
        return After {
            next,
            ended,
            fell: None,
        };
    }
    // Issue #3431: a `/usage` text answer is not a direct reading.
    let direct = at.filter(|_| !p.text);
    let (session, week) = direct.map_or((None, None), |_| figures(p));
    let at = direct.unwrap_or(read.at);
    let weeks = known.map(Known::weeks).unwrap_or_default();
    let since = fallen_since(&weeks, low.top_at, figure, at);
    let left_full = l.swapped_away.contains_key(name.as_str());
    let rechecked = |r: &Rechecked| !r.text && &r.name == name;
    let new = Mark {
        at,
        since: at,
        as_read: read.extra.rechecked.as_ref().is_some_and(rechecked) && !left_full,
    };
    let session = (session, resets(p.windows.session));
    let week = (week, resets(p.windows.week));
    let (s, s_ends) = judge(low.session, session_peak, session, new);
    let (w, w_ends) = judge(low.week, week_peak, week, Mark { since, ..new });
    // Once: a model's week that a reset left as high is read again, and stays.
    let higher = |w: &StoredWeek| w.read < at && figure.and_then(|f| w.before(f)) == Some(true);
    let higher = low.seen.is_none() && weeks.iter().any(higher);
    let fell =
        direct.is_some() && (above(low.top, figure) || higher) && !above(peak(week_peak), figure);
    // An older or lower figure leaves the highest one, unless it is a reset.
    let highest = |held: Option<Figure>, read: Option<Figure>, reset: bool| {
        let taken = reset || !older_of(held, read);
        read.filter(|_| taken).or(held)
    };
    let top = highest(low.top, figure, fell || w_ends);
    let read_high = figure.is_some() && top == figure;
    let top_at = read_high.then(|| p.observed_at.unwrap_or(read.at));
    After {
        next: Low {
            session: s,
            week: w,
            top,
            top_at: low.top_at.max(top_at),
            seen: direct.map_or(low.seen, |_| stored.or(Some(now))),
            last: highest(low.last, session_read, fell || s_ends),
        },
        ended: Low {
            session: s.filter(|_| s_ends),
            week: w.filter(|_| w_ends),
            ..Low::default()
        },
        fell: fell.then_some(since),
    }
}

fn peak(p: Option<Peak>) -> Option<Figure> {
    p.map(|p| (p.used, Some(p.resets_at)))
}

/// Whether the text answer `p`, of the cycle that started at `at`, is current
/// by its session, the login's last one being `session`, and shows a week below
/// its highest one, `week`, in the same window (module documentation).
fn text_shows_reset(session: Option<Figure>, week: Option<Figure>, p: &Probed, at: i64) -> bool {
    let read = |w: Option<Win>| w.map(|w| (w.used, w.resets_at));
    current(session, read(p.windows.session), at) && above(week, read(p.windows.week))
}

/// Takes the peaks of `name` that do not bound its reading `p` out of `l`, a
/// copy of the ledger a decision reads: those `p` ends, and those of a login
/// decided on its reading as read. Returns the time before which the login's
/// model figures do not count, when one was taken out or `p` shows a reset
/// without one. The ledger file and the marks change only in [`settle`].
pub fn lift(
    lows: &Lows,
    l: &mut RotateLedger,
    (name, p): (&ProfileName, &Probed),
    read: Read<'_>,
    now: i64,
) -> Option<i64> {
    let low = lows.get(name).copied().unwrap_or_default();
    let After { next, ended, fell } = after(low, (l, name), p, read, now);
    let lifted = Low {
        session: ended.session.or(next.session.filter(|m| m.as_read)),
        week: ended.week.or(next.week.filter(|m| m.as_read)),
        ..Low::default()
    };
    remove(l, name, lifted);
    lifted.since().max(fell)
}

/// Takes the peaks of `name` that `which` marks out of `l`.
fn remove(l: &mut RotateLedger, name: &ProfileName, which: Low) -> Peaks {
    let Some(peaks) = l.high_water.0.get_mut(name.as_str()) else {
        return Peaks::default();
    };
    Peaks {
        session: which.session.and_then(|_| peaks.session.take()),
        week: which.week.and_then(|_| peaks.week.take()),
    }
}

/// The record step's part: updates the marks from the cycle's readings and
/// ends the peaks they end, in `l`, with the model figures from before the
/// first low reading, in `usage.json` and in the watch's memory.
/// Called under the state lock, before the cycle's own figures are kept.
/// Returns a line for each login that was reset, which also names the records
/// of a limit on one model that the cycle's readings ended (`unrecorded`).
///
/// The model figures go first. When their file cannot be written, the peak,
/// its mark and the highest week stay, and the next low reading tries again.
///
/// The live login's series drops its figures from before the reset too
/// (`Series::after_reset`).
pub fn settle(
    ctx: &mut Ctx,
    l: &mut RotateLedger,
    (snap, live, probes): (&Snap, Option<&ProfileName>, Option<&Probes>),
    read: Read<'_>,
    unrecorded: &[(ProfileName, LimitModel)],
) -> Vec<String> {
    let now = (ctx.now)(); // After the cycle's confirming reads (`Low::seen`).
    let mut lines = Vec::new();
    let Some((live_probe, others)) = probes else {
        return lines;
    };
    let named = live.map(|n| (n, live_probe));
    for (name, p) in named.into_iter().chain(others.iter().map(|(n, p)| (n, p))) {
        let low = ctx.stored.lows.remove(name).unwrap_or_default();
        let After {
            mut next,
            ended,
            fell,
        } = after(low, (l, name), p, read, now);
        if let Some(since) = ended.since().max(fell) {
            match forget_models(ctx, snap, name, since) {
                Ok(models) => {
                    let peaks = remove(l, name, ended);
                    ctx.live_series.after_reset(name, since, p);
                    let by = match (p.text, ended.waits()) {
                        (true, _) => ResetBy::Text,
                        (false, true) => ResetBy::TwoDirect,
                        (false, false) => ResetBy::OneDirect,
                    };
                    let used = |p: Option<Peak>| p.map(|p| p.used);
                    let peaks = (used(peaks.session), used(peaks.week));
                    let of = unrecorded.iter().filter(|(n, _)| n == name);
                    let limits: Vec<LimitModel> = of.map(|(_, model)| *model).collect();
                    lines.push(fresh_msg::reset_seen(name, by, peaks, &limits, models));
                    next.session = next.session.filter(|_| ended.session.is_none());
                    next.week = next.week.filter(|_| ended.week.is_none());
                }
                Err(e) => {
                    (next.top, next.top_at, next.seen) = (low.top, low.top_at, low.seen);
                    lines.push(fresh_msg::reset_not_kept(name, &e));
                }
            }
        }
        if next != Low::default() {
            ctx.stored.lows.insert(name.clone(), next);
        }
    }
    lines
}

/// Removes the model figures of `name` observed before `since`. Whether any
/// went.
fn forget_models(
    ctx: &mut Ctx,
    snap: &Snap,
    name: &ProfileName,
    since: i64,
) -> Result<bool, crate::commands::profile::ProfileError> {
    let filed = auto_switch::forget_model_weeks(ctx.store.root(), name.as_str(), since)?;
    let key = snap.measured_account(name).map(|a| a.usage_key());
    let kept = key.is_some_and(|key| ctx.stored.forget_models(key, since));
    Ok(filed || kept)
}
