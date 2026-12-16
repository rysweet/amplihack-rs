//! Issue #3783: whether the host login moved while a `$HOME/.claude` step's
//! attempt ran. Wired from `step_attribution.rs`, beside
//! [`super::refused_login`], which it leaves unchanged.

use crate::commands::profile::limit_wait::fingerprint::Source;
use crate::commands::profile::name::ProfileName;
use amplihack_utils::rotator_status::swap_record::SwapRecord;

/// Issue #3783: whether the login in `~/.claude` may have moved between the
/// start of an attempt and the limit it met, so the limit cannot be booked
/// to `start`, the login key read before the attempt was launched.
///
/// A running session takes the account of the credentials in `~/.claude`
/// when they move, so a limit met after a move is the limit of the login
/// moved in, not of `start`. It is a move when any of these holds:
///
/// - `live_at_limit`, the key read under the same root at the limit, is
///   missing or names a login that fails [`ProfileName::parse`]: the login
///   cannot be told.
/// - `live_at_limit` is not `start`. The source is compared with the name,
///   because names read from the ledger and from the swap record must not be
///   compared with each other (`fingerprint::Source`).
/// - `swap`, the swap record, was written from `started_at` to `at`, both
///   included, and is not the swap that made `start` live before the
///   attempt began. `swapped_at` is in whole seconds, so a record in the
///   start second is a move unless it moved from another login to `start`.
///   A record strictly after the start is a move whatever it names, which
///   also catches a swap away and back again.
///
/// Otherwise it is not a move. Pure: it reads no file and no clock.
pub(crate) fn login_moved(
    start: &(Source, String),
    started_at: i64,
    live_at_limit: Option<&(Source, String)>,
    swap: Option<&SwapRecord>,
    at: i64,
) -> bool {
    let Some(live) = live_at_limit else {
        return true;
    };
    if ProfileName::parse(&live.1).is_err() || live != start {
        return true;
    }
    swap.is_some_and(|r| {
        (started_at..=at).contains(&r.swapped_at)
            && (r.swapped_at > started_at || r.from_login == start.1 || r.live_login != start.1)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use amplihack_utils::rotator_status::swap_record::SwapReading;

    const A: &str = "plan-a";
    const C: &str = "credit-c";
    const T: i64 = 1_000_000;

    fn key(source: Source, name: &str) -> (Source, String) {
        (source, name.into())
    }

    fn swap(from: &str, to: &str, at: i64) -> SwapRecord {
        SwapRecord {
            from_org: None,
            to_org: None,
            affinity: None,
            seq: 1,
            live_login: to.into(),
            from_login: from.into(),
            swapped_at: at,
            reading: SwapReading {
                session: 10,
                week: 10,
                measured_at: at,
            },
            overflow: None,
            no_room_models: Vec::new(),
            rotator_plan_move: false,
            rotator_credit_move: false,
        }
    }

    #[test]
    fn the_same_login_with_no_swap_in_the_attempt_is_not_a_move() {
        let a = key(Source::Cycle, A);
        assert!(!login_moved(&a, T, Some(&a), None, T + 60));
        let before = swap(C, A, T - 600);
        assert!(!login_moved(&a, T, Some(&a), Some(&before), T + 60));
        // The swap that made `start` live, in the start second.
        let made_live = swap(C, A, T);
        assert!(!login_moved(&a, T, Some(&a), Some(&made_live), T + 60));
    }

    #[test]
    fn an_unreadable_or_different_live_login_is_a_move() {
        let a = key(Source::Cycle, A);
        assert!(login_moved(&a, T, None, None, T + 60));
        let bad = key(Source::Cycle, "../x");
        assert!(login_moved(&bad, T, Some(&bad), None, T + 60));
        assert!(login_moved(
            &a,
            T,
            Some(&key(Source::Cycle, C)),
            None,
            T + 60
        ));
        assert!(login_moved(
            &a,
            T,
            Some(&key(Source::Swap, A)),
            None,
            T + 60
        ));
    }

    #[test]
    fn a_swap_during_the_attempt_is_a_move() {
        let a = key(Source::Cycle, A);
        for r in [swap(A, C, T + 30), swap(C, A, T + 30), swap(A, C, T)] {
            assert!(login_moved(&a, T, Some(&a), Some(&r), T + 60));
        }
        // A record after the limit was read is not this attempt's.
        let later = swap(A, C, T + 61);
        assert!(!login_moved(&a, T, Some(&a), Some(&later), T + 60));
    }
}
