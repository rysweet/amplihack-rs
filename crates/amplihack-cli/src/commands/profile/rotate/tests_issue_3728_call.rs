//! Issue #3728, the maintainer's test (b): the rotator's own test call of a
//! candidate does not make the candidate `session running`, and a candidate
//! that is `session running` is named with the process that holds it.
//!
//! The liveness scan reads a stand-in process table under the test's
//! temporary folder. The table holds one `claude` process with the command
//! line of the rotator's test call (`usage_cmd::call_accepted`) on the
//! invented login `alder`. The rotator starts that call with the probe
//! marker in its environment (`usage_cmd::attempt`); a call made by hand
//! has none.

use super::*;
use crate::commands::profile::probe_sandbox::{NO_PERSIST, PROBE_CHILD_ENV};
use std::io::Write;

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

#[test]
fn the_rotators_test_call_does_not_make_its_candidate_session_running() {
    for marked in [true, false] {
        let f = fleet(&["alder"], &[]);
        let t = Table::new();
        t.process(&f, PID, "claude", &CALL, "alder");
        if marked {
            let mut env = fs::OpenOptions::new()
                .append(true)
                .open(t.root.join(format!("{PID}/environ")))
                .unwrap();
            write!(env, "{PROBE_CHILD_ENV}=1\0").unwrap();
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
