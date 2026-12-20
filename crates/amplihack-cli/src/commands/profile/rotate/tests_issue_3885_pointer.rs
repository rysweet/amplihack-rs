//! Issue #3885, review rounds 5 and 6: the #3733 pointer and a named model's
//! week. The pointer is written, crosses and ends on the live login read with
//! no named week counted (`Judged::uncounted`), as the credit fallback hook
//! reads it.
//!
//! Built on the stand-in `/proc` of `tests_issue_3495_cycle` (the parent
//! module) and the fleet of `tests_issue_2910_fixture`, as the #3733 tests
//! are. They assert on the pointer, its record and the live login.

use super::*;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, run_tuned, set_clock,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::settings::{HostModels, ModelSet};
use crate::commands::profile::usage_parse::UsageWindow;
use crate::commands::profile::{ProfileName, pointer};
use amplihack_utils::limit_model::LimitModel;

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
    cycle_with(f, live, false)
}

/// [`cycle_named`], with `--models fable` when `listed`.
fn cycle_with(f: &Fleet, live: Probed, listed: bool) -> CycleOutcome {
    let table = [("spare", plain(true)), ("credit-a", plain(false))];
    run_tuned(f, reporter(), live, &table, &[], Mode::Watch, &|ctx| {
        ctx.scan = scan_system;
        ctx.call_check = Some(accepted);
        // Issue #3988: a host where no link can be made keeps the pointer.
        ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
        ctx.settings.overflow_ignores_model_week = ModelSet::of(&["fable"]);
        if listed {
            ctx.settings.models = HostModels::of(&[LimitModel::Fable]);
        }
    })
}

/// `work` live with no limit event, `spare`, and `credit-a` marked, with a session
/// running from its own folder.
fn host() -> (Fleet, Table) {
    host_in(&[])
}

/// [`host`], with the organisations `orgs`.
fn host_in(orgs: &[(&str, &str)]) -> (Fleet, Table) {
    let f = fleet(&["credit-a"], orgs);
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

/// Round 6's ruling 1, the crossing: the live session at 90% and all-models
/// week at 30%, on a reading carried from an earlier cycle, so it is not
/// fresh room. `--models` counts its spent Fable week, so a plan move may
/// cross, but session pressure alone may not. The in-use credit login gets
/// the pointer in the live login's organisation and none in another.
#[test]
fn a_counted_week_points_at_no_credit_login_in_another_organisation() {
    for (org, points) in [("org-a", true), ("org-b", false)] {
        let (f, t) = host_in(&[("work", "org-a"), ("credit-a", org)]);
        let _proc = override_proc_root(&t.root);
        let mut live = fable_spent(90.0);
        live.carried = true;
        cycle_with(&f, live, true);
        let log = f.log();
        let want = points.then(|| ProfileName::parse("credit-a").unwrap());
        assert_eq!(pointed(&f), want, "{org}: {log}");
        assert_eq!(marker(&f), want, "{org}: {log}");
        assert!(f.live_is("work"), "{org}: {log}");
    }
}

/// Round 6's ruling 4: the pointer is written with the live session at 100%.
/// Then the session resets, with the all-models week in room and the named
/// Fable week still at 100%. The live login has room on its session and
/// all-models week, so the pointer and its record end.
#[test]
fn a_named_week_alone_keeps_no_pointer() {
    let (f, t) = host();
    let _proc = override_proc_root(&t.root);
    cycle_named(&f, fable_spent(100.0));
    let log = f.log();
    assert!(pointed(&f).is_some(), "{log}");
    set_clock(clock() + 86_400 + 60);
    let outcome = cycle_named(&f, fable_spent(10.0));
    let log = f.log();
    assert_eq!(outcome, CycleOutcome::StayedUnread, "{log}");
    assert_eq!(pointed(&f), None, "{log}");
    assert_eq!(marker(&f), None, "{log}");
    assert!(f.live_is("work"), "{log}");
}

/// The crossing check of round 4's ruling 1 holds on a host without the
/// flag too: the live session at 90% and all-models week at 30%, no model
/// week, on a carried reading, and neither `--overflow-ignores-model-week`
/// nor `--models` set. Session pressure alone may not cross, so the in-use
/// credit login gets the pointer in the live login's organisation and none
/// in another.
#[test]
fn a_host_without_the_flag_points_at_no_credit_login_in_another_organisation() {
    for (org, points) in [("org-a", true), ("org-b", false)] {
        let (f, t) = host_in(&[("work", "org-a"), ("credit-a", org)]);
        let _proc = override_proc_root(&t.root);
        let mut live = fable_spent(90.0);
        live.windows.week_models.clear();
        live.reading = Reading::Measured {
            session: 90.0,
            week: 30.0,
        };
        live.carried = true;
        let table = [("spare", plain(true)), ("credit-a", plain(false))];
        run_tuned(&f, reporter(), live, &table, &[], Mode::Watch, &|ctx| {
            ctx.scan = scan_system;
            ctx.call_check = Some(accepted);
            // Issue #3988: a host where no link can be made keeps the pointer.
            ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
        });
        let log = f.log();
        let want = points.then(|| ProfileName::parse("credit-a").unwrap());
        assert_eq!(pointed(&f), want, "{org}: {log}");
        assert_eq!(marker(&f), want, "{org}: {log}");
        assert!(f.live_is("work"), "{org}: {log}");
    }
}

/// Round 7's ruling 1, the credit-login twin of the #3733 limited-login
/// test: `work` is a live credit login with a spend limit event each cycle,
/// `spare` full with one too, so no plan login has room and no plan reset is
/// known (`--overflow-unknown-reset` lets the overflow rule go on), and the
/// other credit login, `credit-a`, in use. A live login with a limit event
/// has no room in that cycle whatever its windows read, so the pointer is
/// written at a session of 97%, and one written at 100% stays once the
/// session resets to 97%.
#[test]
fn a_limited_live_credit_login_below_100_keeps_the_pointer() {
    for first in [None, Some(100.0)] {
        let (f, t) = host();
        let _proc = override_proc_root(&t.root);
        f.mark_overflow("work");
        // A step meets each limit again before each cycle; an event counts
        // for the cycle that reads it only (issue #3997).
        let cycle = |session: f64| {
            f.limit("work", "spend_limit", clock() + 3 * 86_400);
            f.limit("spare", "spend_limit", clock() + 3 * 86_400);
            let mut live = plain(session >= 100.0);
            if session < 100.0 {
                live.reading = Reading::Measured {
                    session,
                    week: 30.0,
                };
                live.windows.session.as_mut().unwrap().used = session;
            }
            let table = [("spare", plain(true)), ("credit-a", plain(false))];
            run_tuned(&f, reporter(), live, &table, &[], Mode::Watch, &|ctx| {
                ctx.scan = scan_system;
                ctx.call_check = Some(accepted);
                // Issue #3988: a host where no link can be made keeps the pointer.
                ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
                ctx.settings.overflow_unknown_reset = true;
            })
        };
        if let Some(s) = first {
            cycle(s);
            assert!(pointed(&f).is_some(), "{first:?}: {}", f.log());
            set_clock(clock() + 86_400 + 60);
        }
        cycle(97.0);
        let log = f.log();
        let want = Some(ProfileName::parse("credit-a").unwrap());
        assert_eq!(pointed(&f), want, "{first:?}: {log}");
        assert_eq!(marker(&f), want, "{first:?}: {log}");
        assert!(f.live_is("work"), "{first:?}: {log}");
    }
}
