//! Issue #3728, the maintainer's test (b): the rotator's own test call of a
//! candidate does not make the candidate `session running`, and a candidate
//! that is `session running` is named with the process that holds it.
//!
//! The liveness scan is the real one (`scan_system`), reading a stand-in
//! process table under the test's temporary folder. The table holds one
//! `claude` process with the command line of the rotator's test call
//! (`usage_cmd::call_accepted`) on the invented login `alder`. The rotator
//! starts that call with the probe marker in its environment
//! (`usage_cmd::attempt`); a call made by hand has none.
//!
//! The first test runs the real watch cycle (`run_cycle`): its measure step
//! is the real `measure_and_decide_by` with a stand-in reader. The live
//! login `work` is a credit login whose week is spent, and every plan login
//! answers HTTP 429. `alder` has a reading the watch kept after its windows'
//! resets, so the walk makes one test call on it (point 6). The stand-in for
//! that call writes the process to the table and leaves it running into
//! step 6, where the cycle scans the table again under the lock. HOME and
//! the profile root are the test's folders; no login is read, no `claude`
//! starts and no request is made.

use super::*;
use crate::commands::profile::ProfileError;
use crate::commands::profile::name::ProfileName;
use crate::commands::profile::probe_sandbox::{NO_PERSIST, PROBE_CHILD_ENV};
use crate::commands::profile::rotate::cycle::event_read::measure_and_decide_by;
use crate::commands::profile::rotate::cycle::{CycleOutcome, Mode, run_cycle};
use crate::commands::profile::rotate::decide::target_seen::tests_issue_2910_fixture::{
    clock, reporter, set_clock, unread,
};
use crate::commands::profile::rotate::decide::{Probed, Reading, Win, Windows};
use crate::commands::profile::rotate::measure::{Gathered, Live, ProbeLabel};
use crate::commands::profile::rotate::observe::Measurement;
use crate::commands::profile::usage_cmd::{CallAnswer, ENV_CREDENTIAL_VARS};
use crate::test_support::{EnvGuard, env_lock};
use std::cell::RefCell;
use std::io::Write;
use std::time::{Duration, Instant};

/// The command line of the rotator's test call.
const CALL: [&str; 8] = [
    "claude",
    "-p",
    "Reply with OK.",
    "--max-turns",
    "1",
    "--tools",
    "",
    NO_PERSIST,
];

thread_local! {
    /// The stand-in `/proc`, the profile root, and whether the stand-in
    /// test call carries the probe marker.
    static CALLED: RefCell<Option<(PathBuf, PathBuf, bool)>> = const { RefCell::new(None) };
    /// The logins a test call was made on, in order.
    static CALLS: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Gives the process `pid` of the table at `root` the probe marker, as
/// `usage_cmd::attempt` gives it to the rotator's call.
fn mark(root: &Path, pid: u32) {
    let mut env = fs::OpenOptions::new()
        .append(true)
        .open(root.join(format!("{pid}/environ")))
        .unwrap();
    write!(env, "{PROBE_CHILD_ENV}=1\0").unwrap();
}

#[test]
fn the_rotators_test_call_does_not_make_its_candidate_session_running() {
    for marked in [true, false] {
        let f = fleet(&["alder"], &[]);
        let t = Table::new();
        t.process(&f, PID, "claude", &CALL, "alder");
        if marked {
            mark(&t.root, PID);
        }
        let _proc = override_proc_root(&t.root);
        let snap = snap_of(&scanning(&f));
        let what = if marked {
            "the rotator's call"
        } else {
            "a call by hand"
        };
        assert_eq!(running(&snap, "alder"), !marked, "{what}");
        assert_eq!(snap.candidates.contains(&name("alder")), marked, "{what}");
        // The process a `session running` login is named with.
        let holder = snap.counted.get("alder").map(|c| c.pid);
        assert_eq!(holder, (!marked).then_some(PID), "{what}");
    }
}

/// A reading taken at `t`: the session at `session` percent of a window
/// that resets in an hour, and the all-models week at `week` percent of one
/// that resets in three days.
fn rd(t: i64, session: f64, week: f64) -> Probed {
    let reading = if session >= 100.0 || week >= 100.0 {
        Reading::Exhausted {
            session: Some(session),
            week: Some(week),
        }
    } else {
        Reading::Measured { session, week }
    };
    let win = |used, resets_at| Some(Win { used, resets_at });
    Probed {
        reading,
        windows: Windows {
            session: win(session, Some(t + 3600)),
            week: win(week, Some(t + 3 * 86_400)),
            ..Windows::default()
        },
        unknown: false,
        ..unread()
    }
}

/// The stand-in reader: the live login's week is spent, and every
/// candidate's read answers HTTP 429.
fn read(
    _: &Ctx,
    _: &Snap,
    live: Live<'_>,
    (candidates, _): (&[ProfileName], &[ProfileName]),
    _: i64,
    _: Instant,
) -> Gathered {
    let live = match live {
        Live::Profile(_) => rd(clock(), 40.0, 100.0),
        _ => Probed::platform(),
    };
    let others = candidates.iter().map(|n| (n.clone(), unread())).collect();
    let refused = candidates.iter().map(|n| (n.clone(), ProbeLabel::Http429));
    (live, None, others, refused.collect())
}

fn measure(ctx: &Ctx, snap: &Snap) -> Result<Measurement, ProfileError> {
    measure_and_decide_by(ctx, snap, read)
}

/// The freshness gate's read of a target: HTTP 429 too.
fn reread(_: &Ctx, _: &ProfileName, _: Duration) -> (Probed, Option<ProbeLabel>) {
    (unread(), Some(ProbeLabel::Http429))
}

/// The stand-in test call: accepted, and leaves a `claude` process on the
/// login it was made on in the stand-in table, marked as [`CALLED`] says.
fn call(_: &Ctx, who: &ProfileName, live: bool, _: Duration) -> CallAnswer {
    assert!(!live, "the test call is never made on the live login");
    CALLS.with(|c| c.borrow_mut().push(who.to_string()));
    CALLED.with(|c| {
        let c = c.borrow();
        let (proc, profiles, marked) = c.as_ref().expect("the test's table");
        write_process(proc, PID, "claude", &CALL, &profiles.join(who.as_str()));
        if *marked {
            mark(proc, PID);
        }
    });
    CallAnswer::Accepted
}

/// The log lines that name the stand-in process.
fn naming_call(f: &Fleet) -> Vec<String> {
    let log = f.log();
    let pid = PID.to_string();
    let lines = log
        .lines()
        .filter(|l| l.split(|c: char| !c.is_ascii_digit()).any(|w| w == pid));
    lines.map(String::from).collect()
}

/// Through the watch cycle: the test call on `alder` leaves its process
/// running into step 6. With the probe marker the cycle takes `alder`, and
/// no line names the process. Without it, the process is a session on
/// `alder`: the cycle does not take it, and the next cycle names `alder`
/// `session running` with the process that holds it.
#[test]
fn the_cycle_takes_the_candidate_its_own_test_call_is_running_on() {
    for marked in [true, false] {
        let f = fleet(&["alder"], &[]);
        let t = Table::new();
        let _lock = env_lock().lock().unwrap_or_else(|p| p.into_inner());
        let mut g = EnvGuard::set([
            ("HOME", f.e.home.to_str().unwrap()),
            ("AMPLIHACK_CLAUDE_PROFILE_ROOT", f.e.root.to_str().unwrap()),
        ]);
        for var in ["CLAUDE_CONFIG_DIR", "AMPLIHACK_HOME", "CODEX_HOME"] {
            g.clear(var);
        }
        for var in ENV_CREDENTIAL_VARS {
            g.clear(var);
        }
        let _proc = override_proc_root(&t.root);
        CALLED.with(|c| *c.borrow_mut() = Some((t.root.clone(), f.e.root.clone(), marked)));
        CALLS.with(|c| c.borrow_mut().clear());
        let mut ctx = ctx_with(&f.e, measure);
        ctx.scan = scan_system;
        ctx.settings = reporter();
        ctx.now = clock;
        ctx.reread = Some(reread);
        ctx.call_check = Some(call);
        let t0 = clock();
        f.mark_overflow("work");
        f.history("alder", 240, 0, 13);
        let kept = (unread(), vec![(name("alder"), rd(t0 - 240, 0.0, 13.0))]);
        ctx.stored.keep_cycle(&snap_of(&ctx), Some(&kept), t0 - 240);
        let what = if marked {
            "the rotator's call"
        } else {
            "a call by hand"
        };
        set_clock(t0);
        let first = run_cycle(&mut ctx, Mode::Watch).unwrap();
        assert_eq!(CALLS.with(|c| c.take()), ["alder"], "{what}");
        if marked {
            assert_eq!(first, CycleOutcome::Swapped, "{what}: {}", f.log());
            assert!(f.live_is("alder"), "{what}");
            assert!(naming_call(&f).is_empty(), "{what}: {}", f.log());
            continue;
        }
        assert_ne!(first, CycleOutcome::Swapped, "{what}: {}", f.log());
        assert!(f.live_is("work"), "{what}");
        set_clock(t0 + 60);
        run_cycle(&mut ctx, Mode::Watch).unwrap();
        assert!(f.live_is("work"), "{what}");
        let named = naming_call(&f);
        let running = Skip::SessionRunning.as_str();
        assert!(
            named
                .iter()
                .any(|l| l.contains("alder") && l.contains(running)),
            "{what}: {}",
            f.log()
        );
        let stay = named
            .iter()
            .filter(|l| l.contains("overflow: staying on work"));
        assert!(stay.count() >= 1, "{what}: {}", f.log());
    }
}
