//! Hand-change recovery inside the real `run_cycle` (issues #1693, #1886,
//! review of #1702), on the 27 Oct fixture from `tests_handfix.rs`.
//! `Ctx::measure` replaces finding `claude` and probing, and `Ctx::identity`
//! is the fixture's fake credential reader, so nothing outside the temp dir
//! runs; `Ctx::scan` sees no sessions. Each stub checks the snapshot it is
//! handed, so these tests show what the cycle itself read after recovery.

use super::cycle::{Ctx, CycleOutcome, Mode, run_cycle};
use super::decide::{Decision, Measured, Reading, decide};
use super::identify::{LiveId, live};
use super::log::msg;
use super::observe::{Measurement, Snap};
use super::pin::{self, PinState};
use super::settings;
use super::switch::{Switched, release, switch_live};
use super::tests_handfix::{C, CREDS, Fx, L, M, by_path, fx, moved_line};
use super::tests_swap::{ino_at, n, private};
use crate::commands::profile::ProfileError;
use crate::commands::profile::auto_switch::kit::{Liveness, now};
use crate::commands::profile::sign_in_end::Claude;
use std::collections::BTreeSet;

pub(super) fn ctx(f: &Fx, measure: super::cycle::MeasureFn) -> Ctx {
    let s = settings::resolve(&super::TuneFlags::default(), None, &|_| None).unwrap();
    let mut ctx = Ctx::new(f.store.clone(), f.home.clone(), s);
    ctx.scan = |_| Liveness::Known(BTreeSet::new());
    ctx.measure = Some(measure);
    ctx.identity = by_path;
    ctx
}

/// M is spent, C has capacity and L (which keeps its own login) is spent
/// too; decided by the real `decide`. The snapshot must already name M,
/// read from the ledger that recovery wrote earlier in this same cycle.
pub(super) fn m_spent(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    assert_eq!(snap.live, LiveId::Known(n(M)), "snapshot after recovery");
    assert_eq!(snap.candidates, vec![n(C), n(L)], "M is live");
    let measured: Vec<Measured> = snap
        .candidates
        .iter()
        .map(|c| Measured {
            name: c.clone(),
            reading: if *c == n(C) {
                Reading::Measured {
                    session: 12.0,
                    week: 40.0,
                }
            } else {
                Reading::EXHAUSTED
            },
            windows: Default::default(),
            spend_limit: false,
            unknown: false,
            live_elsewhere: false,
            model_unread: false,
            confirmed_first: false,
            short_session: false,
        })
        .collect();
    let decision = decide(&ctx.settings, &Reading::EXHAUSTED, &measured, None, now());
    Ok(Measurement {
        live: Reading::EXHAUSTED,
        others: measured.into_iter().map(|m| (m.name, m.reading)).collect(),
        decision,
        note: None,
        failed: 0,
        tag: None,
        key_spent: Vec::new(),
        next_plan_reset: None,
        unknown_plan: Vec::new(),
        key_held: Vec::new(),
        overflow_held: Vec::new(),
        measured_at: now(),
        probed: None,
        fresh_lines: Vec::new(),
        seen: Default::default(),
    })
}

pub(super) fn never(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    panic!("this cycle must end before measuring")
}

fn stay(_: &Ctx, _: &Snap) -> Result<Measurement, ProfileError> {
    Ok(Measurement {
        live: Reading::Measured {
            session: 10.0,
            week: 10.0,
        },
        others: Vec::new(),
        decision: Decision::Stay,
        note: None,
        failed: 0,
        tag: None,
        key_spent: Vec::new(),
        next_plan_reset: None,
        unknown_plan: Vec::new(),
        key_held: Vec::new(),
        overflow_held: Vec::new(),
        measured_at: now(),
        probed: None,
        fresh_lines: Vec::new(),
        seen: Default::default(),
    })
}

/// The one backup directory recovery created (its name has the cycle's
/// real time, so it is found rather than built).
fn only_backup(f: &Fx) -> std::path::PathBuf {
    let dirs: Vec<_> = std::fs::read_dir(f.rejected())
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(dirs.len(), 1, "{dirs:?}");
    dirs[0].join(CREDS)
}

fn no_recovery_or_guidance(lines: &[String]) {
    for l in lines {
        assert!(
            !l.starts_with("recovered:") && !l.starts_with("ALERT:") && !l.starts_with("fix "),
            "unexpected line: {l}\n{lines:?}"
        );
    }
}

/// The #1693 reproduction through `run_cycle`, on the second reading: the
/// confirmed suspicion moves M's duplicate aside after swap recovery, the
/// snapshot reads the new ledger, and the same cycle swaps to C, which has
/// capacity.
#[cfg(target_os = "linux")]
#[test]
fn one_rotate_cycle_recovers_the_hand_change_and_swaps_to_capacity() {
    let f = fx(true, true);
    f.suspected();
    let mut c = ctx(&f, m_spent);
    assert_eq!(
        run_cycle(&mut c, Mode::OneShot).unwrap(),
        CycleOutcome::Swapped
    );
    let backup = only_backup(&f);
    assert_eq!(ino_at(&backup), f.m, "M's own copy, renamed aside");
    assert_eq!(ino_at(&f.live()), f.c, "C is live");
    assert_eq!(ino_at(&f.slot(M)), Some(f.h), "the manual login went to M");
    assert_eq!(ino_at(&f.slot(L)), f.l, "L keeps its own login");
    f.assert_each_login_once();
    let l = f.ledger();
    assert_eq!(l.live.as_deref(), Some(C));
    assert_eq!(l.account.as_deref(), Some("u-charlie"));
    assert_eq!(l.last_cycle.unwrap().outcome, "swapped");
    assert_eq!(l.guidance, None);
    assert!(l.lost_login.is_empty());
    let log = f.logged();
    assert_eq!(log[0], moved_line(&backup), "{log:?}");
    assert!(
        log.iter().any(|x| x.starts_with(&format!("swap {M}->{C}"))),
        "{log:?}"
    );
}

/// #1702: an unreadable `~/.claude.json` ends the cycle with the retry
/// ALERT, moves nothing and advises no `/login`; once Claude has written the
/// file again, the next cycle recovers and swaps.
#[cfg(target_os = "linux")]
#[test]
fn an_unreadable_home_account_retries_and_the_next_cycle_recovers() {
    let f = fx(true, true);
    let good = std::fs::read(f.home.join(".claude.json")).unwrap();
    private(&f.home.join(".claude.json"), "{");
    let mut c = ctx(&f, never);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Alerted
    );
    f.assert_nothing_moved();
    assert_eq!(f.ledger().guidance, None);
    let alerts: Vec<String> = f
        .logged()
        .into_iter()
        // Issue #1962: this ledger has no login identity and `L` no record, so the
        // cycle also notes why it cannot seed. That line is not a fix line.
        .filter(|l| !l.starts_with("skip: ") && !l.starts_with("note: no record for live"))
        .collect();
    assert_eq!(alerts, vec![msg::home_unreadable(&n(L))], "no fix lines");

    private(
        &f.home.join(".claude.json"),
        std::str::from_utf8(&good).unwrap(),
    );
    // The first reading of M was taken before the file went bad.
    f.suspected();
    c.measure = Some(m_spent);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Swapped
    );
    assert_eq!(ino_at(&f.live()), f.c);
    f.assert_each_login_once();
}

/// #1701 then #1693: `profile switch` moves the live login through the
/// rotator's swap and writes the ledger, so the rotate cycles after it see
/// no hand change: no recovery, no guidance, nothing moved, held and then,
/// once released, a normal stay.
#[cfg(target_os = "linux")]
#[test]
fn a_profile_switch_is_never_taken_for_a_hand_change() {
    let _proc = crate::test_support::proc::fake_proc_scope();
    let f = fx(false, true);
    // A correct ledger: ~/.claude holds M's login.
    let mut l = f.ledger();
    l.live = Some(M.into());
    l.account = Some("u-mike".into());
    l.login_identity = Some(super::login_identity::Identity::new(
        &super::tests_handfix::a_m(),
    ));
    f.rs.save_ledger(&l).unwrap();

    assert_eq!(
        switch_live(&f.store, &f.home, &n(C), Claude::CacheOnly)
            .unwrap()
            .unwrap(),
        Switched::Moved {
            from: n(M),
            to: n(C)
        }
    );
    // The fake reader follows the logins: ~/.claude now answers as C.
    f.answer("~/.claude", Ok(super::tests_handfix::a_c()));
    assert_eq!(pin::read(&f.rs), PinState::Pinned(n(C)));
    assert_eq!(
        live(&f.store, &f.rs, &f.home).unwrap().0,
        LiveId::Known(n(C))
    );
    let mut c = ctx(&f, never);
    assert_eq!(run_cycle(&mut c, Mode::Watch).unwrap(), CycleOutcome::Held);
    release(&f.store).unwrap();
    c.measure = Some(stay);
    assert_eq!(
        run_cycle(&mut c, Mode::Watch).unwrap(),
        CycleOutcome::Stayed
    );

    no_recovery_or_guidance(&f.logged());
    let l = f.ledger();
    assert_eq!(l.live.as_deref(), Some(C));
    assert_eq!(l.guidance, None);
    assert!(l.lost_login.is_empty(), "{:?}", l.lost_login);
    assert_eq!(ino_at(&f.live()), f.c);
    assert_eq!(ino_at(&f.slot(M)), Some(f.h));
    assert!(!f.rejected().exists(), "no backup was made");
    f.assert_each_login_once();
}
