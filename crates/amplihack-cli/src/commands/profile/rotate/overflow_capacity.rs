//! The plan-capacity gate of the overflow policy, split from
//! [`super`]: when a plan login regains capacity, and the shared [`Gate`]
//! built from the rotator's settings (which auto-switch also reads).
use super::super::decide::{Measured, Reading, Windows, target};
use super::super::settings::Settings;
use super::Hold;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::overflow::Gate;

/// When a plan login without capacity has it again: the reset of the window
/// at its threshold, or the later of the two when both are. `None` when
/// unknown, including every failed probe.
pub fn regains(s: &Settings, r: &Reading, w: &Windows) -> Option<i64> {
    let (session_used, week_used) = match r {
        Reading::Failed => return None,
        Reading::Measured { session, week } => (Some(*session), Some(*week)),
        Reading::Exhausted { .. } => (w.session.map(|x| x.used), w.week.map(|x| x.used)),
    };
    let g = gate(s);
    let session_hit = session_used.is_some_and(|u| g.at_threshold(u, 0.0).0);
    let week_hit = week_used.is_some_and(|u| g.at_threshold(0.0, u).1);
    let session_reset = w.session.and_then(|x| x.resets_at);
    let week_reset = w.week.and_then(|x| x.resets_at);
    match (session_hit, week_hit) {
        (true, false) => session_reset,
        (false, true) => week_reset,
        (true, true) => Some(session_reset?.max(week_reset?)),
        (false, false) => None,
    }
}

/// The earliest known time any of `pool` regains capacity. Unknown resets
/// are left out, so they never shorten the wait; `None` when no reset in
/// `pool` is known, which [`Gate::far`] treats as far only by opt-in.
pub fn earliest_plan_reset<'a>(
    s: &Settings,
    pool: impl IntoIterator<Item = (&'a Reading, &'a Windows)>,
) -> Option<i64> {
    pool.into_iter().filter_map(|(r, w)| regains(s, r, w)).min()
}

/// The rotator's [`Gate`]: `--overflow-wait`, `--overflow-unknown-reset`,
/// `--session-at` and `--week-at`. The running rotator records it for
/// auto-switch (`gate_record`).
pub fn gate(s: &Settings) -> Gate {
    Gate {
        wait: s.overflow_wait,
        unknown_reset: s.overflow_unknown_reset,
        session_at: s.session_at,
        week_at: s.week_at,
    }
}

/// The plan logins that keep a usable marked overflow profile unused: a
/// usable target now below `--session-at` (`target::room_below_at`, issue
/// #3538), one that regains capacity within `--overflow-wait`, or one whose
/// state is unknown. A login above the week ceiling or with a recorded block
/// is not room and holds nothing by itself. One at or above `--session-at`
/// holds only the API key: it is a usable target when `key_only`, the API key
/// being the one usable overflow profile.
pub fn holders(
    s: &Settings,
    plan: &[Measured],
    unknown: &[ProfileName],
    now: i64,
    key_only: bool,
) -> Vec<(ProfileName, Hold)> {
    let wait = i64::try_from(s.overflow_wait).unwrap_or(i64::MAX);
    let soon = |c: &Measured| {
        regains(s, &c.reading, &c.windows).is_some_and(|t| t.saturating_sub(now) <= wait)
    };
    let mut held: Vec<(ProfileName, Hold)> = plan
        .iter()
        .filter(|c| !c.unknown && c.reading != Reading::Failed)
        .filter_map(|c| {
            let near = key_only && target::fit(c, s.target_week_max).is_ok();
            if near || target::room_below_at(c, s) {
                Some((c.name.clone(), Hold::Target))
            } else {
                soon(c).then(|| (c.name.clone(), Hold::ResetsInWait))
            }
        })
        .collect();
    held.extend(unknown.iter().map(|n| (n.clone(), Hold::NotMeasured)));
    held
}
