//! Issue #3885, review round 5: the #3733 pointer and a named model's week.
//! The pointer's room test reads the live login with no named week counted
//! (`Judged::uncounted`), as the credit fallback hook does.
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` (the parent
//! module) and the fleet of `tests_issue_2910_fixture`, as the #3733 tests
//! are. They assert on the pointer, its record and the live login.

use super::*;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::settings::ModelSet;
use crate::commands::profile::usage_parse::UsageWindow;
use crate::commands::profile::{ProfileName, pointer};

/// A reading of the session at `session`% and the all-models week at 30%,
/// with a Fable week at 100%. The reading counts the Fable week, as a probe
/// does, so it reads exhausted.
fn fable_spent(session: f64) -> Probed {
    let reset = Some(clock() + 86_400);
    let mut p = Probed {
        reading: Reading::Measured {
            session,
            week: 30.0,
        },
        windows: Windows {
            session: Some(Win {
                used: session,
                resets_at: reset,
            }),
            week: Some(Win {
                used: 30.0,
                resets_at: reset,
            }),
            week_models: vec![UsageWindow {
                label: "Fable".into(),
                used_percentage: 100.0,
                resets_at: Some(clock() + 2 * 86_400),
                resets_text: None,
                observed_at: None,
            }],
            ..Windows::default()
        },
        ..Probed::platform()
    };
    p.reading = p.with_model_weeks(p.aggregate_reading());
    p
}

/// A reading at 100% on both windows, or with room on both.
fn plain(full: bool) -> Probed {
    let used = if full { 100.0 } else { 10.0 };
    let reset = Some(clock() + 86_400);
    Probed {
        reading: if full {
            Reading::Exhausted {
                session: Some(used),
                week: Some(used),
            }
        } else {
            Reading::Measured {
                session: used,
                week: used,
            }
        },
        windows: Windows {
            session: Some(Win {
                used,
                resets_at: reset,
            }),
            week: Some(Win {
                used,
                resets_at: reset,
            }),
            ..Windows::default()
        },
        ..Probed::platform()
    }
}

/// One cycle with `work` live as `live`, `spare` full and `credit-a` with
/// room, and `--overflow-ignores-model-week fable`.
fn cycle_named(f: &Fleet, live: Probed) -> CycleOutcome {
    let table = [("spare", plain(true)), ("credit-a", plain(false))];
    run_tuned(f, reporter(), live, &table, &[], Mode::Watch, &|ctx| {
        ctx.scan = scan_system;
        ctx.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
    })
}

/// `work` live with no block, `spare`, and `credit-a` marked, with a session
/// running from its own folder.
fn host() -> (Fleet, Table) {
    let f = fleet(&["credit-a"], &[]);
    f.mark_overflow("credit-a");
    let t = Table::new();
    t.process(&f, PID, "claude", &["claude", "--resume"], "credit-a");
    (f, t)
}

fn pointed(f: &Fleet) -> Option<ProfileName> {
    pointer::read(&f.e.root).unwrap()
}

fn marker(f: &Fleet) -> Option<ProfileName> {
    pointer::rotator::read(&f.e.root).unwrap()
}

/// Round 5's ruling 5, beside the #3733 test of a live login near its limit
/// with no model week: the live session at 90%, past `--session-at` and
/// below 100%, its all-models week at 30% and its named Fable week at 100%,
/// `spare` full and the one credit login in use. On its session and
/// all-models week the live login has room, so the named week alone writes
/// no pointer: no pointer and no record.
#[test]
fn a_named_week_alone_writes_no_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    cycle_named(&f, fable_spent(90.0));
    let log = f.log();
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert!(f.live_is("work"), "{log}");
}
