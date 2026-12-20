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
//! The second test runs the real watch cycle (`run_cycle`): its measure
//! step is the real `measure_and_decide_by` with a stand-in reader. The live
//! login `work` is a credit login whose week is spent, and every plan login
//! answers HTTP 429. `alder` has a reading the watch kept after its windows'
//! resets. Issue #3728 (point 6) had the walk make one test call on it; issue
//! #3848 removed that call, since the freshness gate rejects a target whose
//! read failed in the cycle whatever a call answers. The test checks that no
//! call is made, so no process of the rotator's is left on `alder`. HOME and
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

/// Through the watch cycle, issue #3848: `alder`'s read answered HTTP 429,
/// so the gate rejects it as a target without a read, and the walk makes no
/// test call on it: a call whose answer cannot change the swap is not made.
/// The cycle stays on `work`, no line names a process of a call, and the
/// stay line names `alder` with its read's label and no call. A second cycle
/// makes no call either.
#[test]
fn the_cycle_makes_no_test_call_on_a_candidate_whose_read_failed() {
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
    CALLED.with(|c| *c.borrow_mut() = Some((t.root.clone(), f.e.root.clone(), true)));
    CALLS.with(|c| c.borrow_mut().clear());
    let mut ctx = ctx_with(&f.e, measure);
    ctx.scan = scan_system;
    // Issue #3988: only where no link can be made does a session skip.
    ctx.exchange = crate::commands::profile::auto_switch::kit::FakeExchange::absent();
    ctx.settings = reporter();
    ctx.now = clock;
    ctx.reread = Some(reread);
    ctx.call_check = Some(call);
    let t0 = clock();
    f.mark_overflow("work");
    f.history("alder", 240, 0, 13);
    let kept = (unread(), vec![(name("alder"), rd(t0 - 240, 0.0, 13.0))]);
    ctx.stored.keep_cycle(&snap_of(&ctx), Some(&kept), t0 - 240);
    for at in [t0, t0 + 60] {
        set_clock(at);
        let outcome = run_cycle(&mut ctx, Mode::Watch).unwrap();
        assert_ne!(outcome, CycleOutcome::Swapped, "{}", f.log());
        assert!(f.live_is("work"));
    }
    assert!(CALLS.with(|c| c.take()).is_empty(), "{}", f.log());
    assert!(naming_call(&f).is_empty(), "{}", f.log());
    let log = f.log();
    let stay: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("overflow: staying on work"))
        .collect();
    assert!(!stay.is_empty(), "{log}");
    for line in stay {
        assert!(line.contains("alder"), "{line}");
        assert!(line.contains(ProbeLabel::Http429.as_str()), "{line}");
        assert!(!line.contains("test call"), "{line}");
    }
}
