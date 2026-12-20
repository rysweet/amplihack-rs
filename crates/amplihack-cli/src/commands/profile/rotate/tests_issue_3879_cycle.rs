//! Issue #3879: a live usage read that answers HTTP 429 is not a reading.
//! It does not count towards the failed live probes and never causes the
//! failed-probe swap. A step's limit stop on the live login still moves the
//! host, and other failed live probes still count. Wired from `prelude.rs`.
//!
//! The fixture is `tests_issue_2910_fixture`: the real swap, ledger and log
//! under a temporary HOME and profile root, a stubbed probe, a synthetic
//! decision clock, and the live probe's label set with `set_live_label`.
//! The count is carried between cycles with `tune`, as
//! `tests_issue_3663_cycle` does. Every case runs at 85/90 and at the
//! deployed 95/98 (`BOTH`). The tests read outcomes, the live login and the
//! swap reason token only.

use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::damp::{FAILED_PROBE_LIMIT, counted, keep_on_429};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    BOTH, Fleet, clock, fleet, name, run_tuned, set_clock, set_live_label, unread,
};
use crate::commands::profile::rotate::decide::{Decision, Reading, Reason};
use crate::commands::profile::rotate::measure::ProbeLabel;
use crate::commands::profile::rotate::settings::Settings;
use crate::commands::profile::rotate::step_block::note_limit;
use crate::commands::profile::rotate::tests_issue_1870::rd;
use crate::commands::profile::usage_cmd::ENV_CREDENTIAL_VARS;
use crate::commands::recipe::run::limit_patterns::LimitKind;
use crate::test_support::{EnvGuard, env_lock};

/// The labels that say the live read answered HTTP 429, or was declined
/// under the retry deadline an earlier 429 set.
const READS_429: [ProbeLabel; 3] = [
    ProbeLabel::Http429,
    ProbeLabel::RetryNotSaved,
    ProbeLabel::RetryHeld,
];

/// One watch cycle with the live probe unread, `prev` failed live probes
/// before it, and one candidate read fresh with room.
fn cycle(f: &Fleet, s: Settings, prev: u32) -> CycleOutcome {
    run_tuned(
        f,
        s,
        unread(),
        &[("aa", rd(10.0, 20.0, None))],
        &[],
        Mode::Watch,
        &|ctx| ctx.failed_live = prev,
    )
}

/// The outcomes of `FAILED_PROBE_LIMIT` cycles in a row, the `k`th cycle
/// run with `k - 1` failed live probes before it, a minute apart.
fn cycles(f: &Fleet, s: fn() -> Settings) -> Vec<CycleOutcome> {
    let t0 = clock();
    let got = (1..=FAILED_PROBE_LIMIT)
        .map(|k| {
            set_clock(t0 + i64::from(k) * 60);
            cycle(f, s(), k - 1)
        })
        .collect();
    set_clock(t0);
    got
}

fn swap_lines(f: &Fleet) -> Vec<String> {
    let log = f.log();
    let lines = log.lines().filter(|l| l.contains(" swap work->"));
    lines.map(str::to_string).collect()
}

/// (a) Three cycles in a row whose live read answers HTTP 429 leave the
/// host on the live login, with no failed-probe swap.
#[test]
fn three_live_429_reads_leave_the_host_on_the_live_login() {
    for label in READS_429 {
        for (at, s) in BOTH {
            set_live_label(Some(label));
            let f = fleet(&["aa"], &[]);
            // Issue #3962: a 429 stay rests on a recent good reading.
            f.history("work", 30, 20, 20);
            let got = cycles(&f, s);
            set_live_label(None);
            let log = f.log();
            for (k, out) in got.iter().enumerate() {
                let k = k + 1;
                assert_ne!(*out, CycleOutcome::Swapped, "{label:?} {at} k={k}: {log}");
            }
            assert!(f.live_is("work"), "{label:?} {at}: {log}");
            assert!(
                !log.contains("reason=failed-probe"),
                "{label:?} {at}: {log}"
            );
            assert!(swap_lines(&f).is_empty(), "{label:?} {at}: {log}");
        }
    }
}

/// A 429 read with the count already at the limit, as a rotator that saw
/// earlier failures before the 429 burst would have it, still does not swap.
#[test]
fn a_live_429_read_at_the_limit_does_not_swap() {
    for (at, s) in BOTH {
        set_live_label(Some(ProbeLabel::Http429));
        let f = fleet(&["aa"], &[]);
        // Issue #3962: a 429 stay rests on a recent good reading.
        f.history("work", 30, 20, 20);
        let out = cycle(&f, s(), FAILED_PROBE_LIMIT + 2);
        set_live_label(None);
        let log = f.log();
        assert_ne!(out, CycleOutcome::Swapped, "{at}: {log}");
        assert!(f.live_is("work"), "{at}: {log}");
        assert!(!log.contains("reason=failed-probe"), "{at}: {log}");
    }
}

/// Hands a step's session limit on `who` to the next cycle, as a step on
/// the same host hands it on (issue #3997: a one-time event).
fn step_limit(fleet: &Fleet, who: &str) {
    let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
    let mut g = EnvGuard::set([
        ("HOME", fleet.e.home.to_str().unwrap()),
        (
            "AMPLIHACK_CLAUDE_PROFILE_ROOT",
            fleet.e.root.to_str().unwrap(),
        ),
    ]);
    g.clear("CLAUDE_CONFIG_DIR");
    g.clear("AMPLIHACK_HOME");
    g.clear("CODEX_HOME");
    for var in ENV_CREDENTIAL_VARS {
        g.clear(var);
    }
    let until = clock() + 3600;
    note_limit(
        &fleet.e.root,
        &name(who),
        clock(),
        Some(until),
        LimitKind::Session,
    );
}

/// (b) The same 429 cycles with a step's limit on the live login handed on
/// move the host off it in the cycle that reads it.
#[test]
fn a_limit_stop_on_the_live_login_still_moves_the_host_on_429_reads() {
    for (at, s) in BOTH {
        set_live_label(Some(ProbeLabel::Http429));
        let f = fleet(&["aa"], &[]);
        step_limit(&f, "work");
        let got = cycles(&f, s);
        set_live_label(None);
        let log = f.log();
        assert_eq!(got[0], CycleOutcome::Swapped, "{at}: {log}");
        assert!(!f.live_is("work"), "{at}: {log}");
        assert!(f.live_is("aa"), "{at}: {log}");
        assert!(!log.contains("reason=failed-probe"), "{at}: {log}");
    }
}

/// (c) Three failed live probes that are not 429 still move the host: the
/// first two stay, the third swaps on the failed probe.
#[test]
fn three_failed_live_probes_that_are_not_429_still_move_the_host() {
    for label in [None, Some(ProbeLabel::Timeout), Some(ProbeLabel::RetryBusy)] {
        for (at, s) in BOTH {
            set_live_label(label);
            let f = fleet(&["aa"], &[]);
            let got = cycles(&f, s);
            set_live_label(None);
            let log = f.log();
            let want = [
                CycleOutcome::StayedUnread,
                CycleOutcome::StayedUnread,
                CycleOutcome::Swapped,
            ];
            assert_eq!(got, want, "{label:?} {at}: {log}");
            assert!(f.live_is("aa"), "{label:?} {at}: {log}");
            let swaps = swap_lines(&f);
            assert_eq!(swaps.len(), 1, "{label:?} {at}: {log}");
            assert!(
                swaps[0].contains("reason=failed-probe"),
                "{label:?} {at}: {log}"
            );
        }
    }
}

// --- The helpers --------------------------------------------------------------

const NO_ROOM: Reading = Reading::Exhausted {
    session: None,
    week: None,
};

fn failed_probe_swap() -> Decision {
    Decision::Swap {
        to: name("aa"),
        reason: Reason::FailedProbe,
    }
}

/// A 429 read holds the count, even at the limit: no increase, no reset.
#[test]
fn a_live_429_read_holds_the_count() {
    for label in READS_429 {
        for prev in [0, 1, FAILED_PROBE_LIMIT, FAILED_PROBE_LIMIT + 4] {
            assert_eq!(counted(prev, &Reading::Failed, Some(label)), prev);
        }
    }
}

/// Every other failed live probe counts, and a reading resets the count.
#[test]
fn other_failed_live_probes_count_and_a_reading_resets() {
    let others = [
        None,
        Some(ProbeLabel::Transport),
        Some(ProbeLabel::Timeout),
        Some(ProbeLabel::StillRunning),
        Some(ProbeLabel::ProbeError),
        Some(ProbeLabel::IdentityUnavailable),
        Some(ProbeLabel::RetryBusy),
    ];
    for label in others {
        assert_eq!(counted(2, &Reading::Failed, label), 3, "{label:?}");
    }
    assert_eq!(counted(2, &NO_ROOM, Some(ProbeLabel::Http429)), 0);
}

/// On a 429 cycle the failed-probe swap is a stay. With a limit event this
/// cycle the live reading is no room, so the swap off it goes ahead.
#[test]
fn a_429_cycle_turns_the_failed_probe_swap_into_a_stay_only_on_a_failed_reading() {
    let label = Some(ProbeLabel::Http429);
    let threshold = Decision::Swap {
        to: name("aa"),
        reason: Reason::Threshold,
    };
    let (d, note) = keep_on_429(
        &threshold,
        failed_probe_swap(),
        None,
        &Reading::Failed,
        label,
    );
    assert_eq!(d, Decision::Stay);
    assert!(note.is_some());
    let (d, _) = keep_on_429(&threshold, failed_probe_swap(), None, &NO_ROOM, label);
    assert_eq!(d, failed_probe_swap());
    let timeout = Some(ProbeLabel::Timeout);
    let (d, _) = keep_on_429(
        &threshold,
        failed_probe_swap(),
        None,
        &Reading::Failed,
        timeout,
    );
    assert_eq!(d, failed_probe_swap());
    let projected = Decision::Swap {
        to: name("aa"),
        reason: Reason::Projected,
    };
    let (d, _) = keep_on_429(&projected, projected.clone(), None, &Reading::Failed, label);
    assert_eq!(d, projected);
}

/// Only a stay `damp` made from a threshold swap gets the 429 note. A stay
/// that came in with its own note keeps it.
#[test]
fn a_429_cycle_keeps_the_note_of_a_stay_damp_did_not_make() {
    let label = Some(ProbeLabel::Http429);
    let own = Some("stay: other reason".to_string());
    let (d, note) = keep_on_429(
        &Decision::Stay,
        Decision::Stay,
        own.clone(),
        &Reading::Failed,
        label,
    );
    assert_eq!(d, Decision::Stay);
    assert_eq!(note, own);
    let threshold = Decision::Swap {
        to: name("aa"),
        reason: Reason::Threshold,
    };
    let damped = Some("stay: live probe failed (1/3)".to_string());
    let (d, note) = keep_on_429(
        &threshold,
        Decision::Stay,
        damped.clone(),
        &Reading::Failed,
        label,
    );
    assert_eq!(d, Decision::Stay);
    assert_ne!(note, damped);
}
