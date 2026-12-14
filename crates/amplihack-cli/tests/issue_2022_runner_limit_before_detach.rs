//! Issue #2022: an invalid `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` is refused
//! before `--detach` opens a pane, as a removed context key is (#1976). A
//! detached launch must not report a start that the detached run refuses.
//!
//! Reuses the #1976 fixture: the real `amplihack` binary, a temp `HOME`, and
//! fake `git`, `gh`, `tmux` and runner that log every call.

#![cfg(unix)]

use crate::issue_1976_removed_should_publish::Fx;

const VAR: &str = "AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS";

#[test]
fn an_invalid_runner_limit_is_refused_before_the_pane_opens() {
    let fx = Fx::new();
    for value in ["6h", "abc", "-5", "1.5"] {
        let before = fx.dirs();
        let out = fx.run_with_env(
            &[
                "smart-orchestrator",
                "--detach",
                "-c",
                "task_description=issue 2022 probe",
            ],
            &[(VAR, value)],
        );
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            !out.status.success(),
            "{VAR}={value}: --detach must fail\nstderr:\n{stderr}"
        );
        assert!(
            stderr.contains(VAR) && stderr.contains("is not a whole number of seconds"),
            "{VAR}={value}: stderr must name the variable\n{stderr}"
        );
        for name in ["tmux", "runner"] {
            assert!(
                fx.log(name).is_empty(),
                "{VAR}={value}: {name} was called before the refusal:\n{}",
                fx.log(name)
            );
        }
        let created: Vec<_> = fx.dirs().difference(&before).cloned().collect();
        assert!(
            created.is_empty(),
            "{VAR}={value}: a refused run created directories: {created:?}"
        );
    }
}
