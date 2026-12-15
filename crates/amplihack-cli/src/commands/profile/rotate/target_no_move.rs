//! Why a cycle that had to consider a move did not make one (issue #2910,
//! D10), part of the one target rule in `target.rs`, moved out of it for the
//! line budget. Issue #3860 adds [`NoMove::LiveAboveRoom`].

use super::super::super::settings::Settings;
use super::super::Measured;
use super::super::Reading;
use super::{
    LiveRoom, fit, held_move, live_room, needs_swap, past_session_at, ranked, relief_floor,
    session_of, upgrade_floor,
};
use crate::commands::profile::name::ProfileName;

/// Why a cycle that had to consider a move did not make one.
#[derive(Debug, Clone, PartialEq)]
pub enum NoMove {
    /// No login is eligible.
    NoTarget,
    /// Logins are eligible, but none has the room a move needs (D1). `most`
    /// is the most room of a login the rotator may move to, `None` when only
    /// a login in another organisation has room (S1). `room` is the live
    /// login's room, `None` when its probe read nothing usable. `needs` is
    /// what a move needs.
    LessRoom {
        most: Option<u8>,
        room: Option<u8>,
        needs: u16,
    },
    /// The best qualifying login is at or above `--session-at`, and the hold
    /// after the last swap `since` seconds ago applies (D3).
    Held {
        to: ProfileName,
        session: f64,
        since: u64,
    },
    /// Every qualifying login was rejected at confirmation, at least one of
    /// them because its reading was unknown or superseded (D10).
    Unconfirmed,
    /// Issue #1906: a swap was due off a live login that can still run, and
    /// every login with the room a move needs was held back for its session:
    /// none is below `--session-at` by `--margin`. `next_reset` is the
    /// earliest session reset after the cycle's clock across the live login
    /// and the plan logins, `None` when none is known.
    NoSessionRoom { next_reset: Option<i64> },
    /// Issue #3860, review round 7: the live plan login is itself weekly room
    /// above `--target-week-max` (`room` now, `None` when not measured), so
    /// it holds the move onto credits and stays rather than move onto a login
    /// at or above `--session-at` or with a model week at or above `--week-at`
    /// (`overflow_near::keep_live`).
    LiveAboveRoom { room: Option<u8> },
}

impl NoMove {
    /// S1: `self` from [`no_move`] when only a login in another organisation
    /// could take the session (`fits_elsewhere`: a login is eligible, but none
    /// the rotator may move to) and the live login has `room`, which never
    /// crosses. A stay, not the no-target line: nothing the rotator may move
    /// to has the room, and the note says that rather than giving it a figure.
    pub fn elsewhere(self, room: LiveRoom, s: &Settings, fits_elsewhere: bool) -> NoMove {
        match (&self, room) {
            (NoMove::NoTarget, LiveRoom::Room(r)) if fits_elsewhere => NoMove::LessRoom {
                most: None,
                room: Some(r),
                needs: relief_floor(room, s.margin),
            },
            _ => self,
        }
    }

    /// Issue #3860: [`NoMove::LiveAboveRoom`] for a live login with `room`.
    pub fn live_above(room: LiveRoom) -> NoMove {
        let room = match room {
            LiveRoom::Room(r) => Some(r),
            LiveRoom::NoRoom | LiveRoom::Failed => None,
        };
        NoMove::LiveAboveRoom { room }
    }

    /// The note after a rejection at confirmation left a stay (D10): no
    /// candidate was confirmed, unless a login that qualifies on a known
    /// reading is held, or held back for its session (issue #1906), which
    /// says why the cycle did not move and when it may.
    pub fn after_rejection(prior: Option<NoMove>) -> NoMove {
        match prior {
            Some(why @ (NoMove::Held { .. } | NoMove::NoSessionRoom { .. })) => why,
            _ => NoMove::Unconfirmed,
        }
    }
}

/// Why `decide` made no move on these readings. `candidates` are the logins
/// the rotator may move to (plan logins, with a blocked one carrying no
/// room), so a login another organisation holds is left out by the caller.
pub fn no_move(
    s: &Settings,
    live: &Reading,
    candidates: &[Measured],
    swapped_at: Option<i64>,
    now: i64,
) -> NoMove {
    let lr = live_room(live, false);
    let Some(most) = candidates
        .iter()
        .filter_map(|c| fit(c, s.target_week_max).ok())
        .max()
    else {
        return NoMove::NoTarget;
    };
    let room = match lr {
        LiveRoom::Room(r) => Some(r),
        LiveRoom::NoRoom => Some(0),
        LiveRoom::Failed => None,
    };
    let needs = match lr {
        LiveRoom::Room(r) if !needs_swap(s, live) => upgrade_floor(r, s.upgrade_margin),
        _ => relief_floor(lr, s.margin),
    };
    let less = NoMove::LessRoom {
        most: Some(most),
        room,
        needs,
    };
    let Some((to, _)) = ranked(s, candidates, needs).into_iter().next() else {
        return less;
    };
    // The hold of `decide`, with the target's own session figure, which a
    // login `ranked` names always has: `fit` accepts only a measured reading.
    if matches!(lr, LiveRoom::Room(_))
        && held_move(s.hold, swapped_at, now)
        && past_session_at(s, candidates, to)
        && let Some(session) = candidates
            .iter()
            .find(|c| &c.name == to)
            .and_then(session_of)
    {
        let since = swapped_at.map_or(0, |t| u64::try_from(now.saturating_sub(t)).unwrap_or(0));
        return NoMove::Held {
            to: to.clone(),
            session,
            since,
        };
    }
    less
}
