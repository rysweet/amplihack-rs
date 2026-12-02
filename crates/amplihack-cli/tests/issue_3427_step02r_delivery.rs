//! #3427: autodrive-build step-02r runs default-workflow as its own process,
//! under `step-recovery run`. A build that delivered nothing makes that
//! process exit non-zero. The step's body reports it (exit 0 and a
//! `build_delivery=undelivered` line) so that step-recovery does not count it
//! as a failed attempt and start another build. The build's stderr passes
//! through whole; the body keeps only its log pointer lines to read. Any other failure keeps its
//! exit status, and a stopped build is still passed on as a signal.
//!
//! The body is taken from the recipe and run by bash with a stand-in
//! `amplihack` first on `PATH`: `recipe run` prints the given output and exit
//! status, and every other command goes to the real binary.

#![cfg(unix)]

use std::fs;
use std::os::unix::process::ExitStatusExt;
use std::process::Output;

use crate::support::amplihack_bin::amplihack_bin;
use crate::support::auto_drive_light::step_command;
use crate::support::exec_stub::write_executable;

const OPEN: &str = "IFS= read -r -d '' STEP_BODY <<'STEP_RECOVERY_BODY' || :\n";
const CLOSE: &str = "\nSTEP_RECOVERY_BODY";

fn step_body() -> String {
    let cmd = step_command("autodrive-build", "step-02r-default-workflow-recovery");
    let start = cmd.find(OPEN).expect("step-02r has a step body") + OPEN.len();
    let len = cmd[start..].find(CLOSE).expect("the step body ends");
    cmd[start..start + len].to_string()
}

fn pointer(fields: &str) -> String {
    format!("amplihack.recipe.log_pointer {{\"schema_version\":1,{fields}}}")
}

/// Runs the body; the stand-in `recipe run` prints `stderr`, then exits with
/// `exit` (a number) or kills itself with `signal`.
fn run_body(stderr: &[String], end: &str) -> (Output, usize) {
    let root = tempfile::tempdir().unwrap();
    let bin = root.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let lines = root.path().join("stderr.txt");
    fs::write(&lines, stderr.join("\n") + "\n").unwrap();
    let calls = root.path().join("calls");
    write_executable(
        &bin.join("amplihack"),
        format!(
            "#!/bin/bash\n\
             if [ \"$1 $2\" = 'recipe run' ]; then\n\
               echo run >> '{calls}'\n\
               echo 'default-workflow summary'\n\
               cat '{lines}' >&2\n\
               {end}\n\
             fi\n\
             exec '{real}' \"$@\"\n",
            calls = calls.display(),
            lines = lines.display(),
            real = amplihack_bin().display(),
        ),
        0o755,
    );
    let path = format!("{}:/usr/local/bin:/usr/bin:/bin", bin.display());
    let out = crate::isolated_amplihack::isolated("/bin/bash")
        .args(["-c", &step_body(), "step-02-default-workflow"])
        .current_dir(root.path())
        .env("PATH", path)
        .env("HOME", root.path())
        .env("TMPDIR", root.path())
        .env("RECIPE_VAR_repo_path", root.path())
        .env("RECIPE_VAR_existing_branch", "feat/widget")
        .output()
        .unwrap();
    let ran = fs::read_to_string(&calls)
        .unwrap_or_default()
        .lines()
        .count();
    (out, ran)
}

fn final_pointer(status: &str, extra: &str) -> String {
    pointer(&format!(
        "\"event\":\"final\",\"run_id\":\"r-1\",\"recipe_name\":\"default-workflow\",\"status\":\"{status}\",\"exit_code\":0{extra}"
    ))
}

fn early_pointer() -> String {
    pointer("\"event\":\"early\",\"run_id\":\"r-1\",\"recipe_name\":\"default-workflow\"")
}

#[test]
fn an_undelivered_build_is_reported_and_not_counted_as_a_failed_attempt() {
    let (out, ran) = run_body(
        &[
            early_pointer(),
            "a line of the build's own log".to_string(),
            final_pointer(
                "failure",
                ",\"delivery\":\"undelivered\",\"reason\":\"no pull request\"",
            ),
        ],
        "exit 1",
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(ran, 1);
    assert!(stdout.contains("default-workflow summary"), "{stdout}");
    assert!(
        stdout
            .lines()
            .any(|l| l.starts_with("build_delivery=undelivered run_id=r-1 ")),
        "{stdout}"
    );
    assert!(
        !stdout.contains("step_recovery"),
        "step-03 must still run: {stdout}"
    );
    // stderr still reaches the caller whole: only the copy the body reads
    // is filtered down to the log pointer lines.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("\"delivery\":\"undelivered\""), "{out:?}");
    assert!(stderr.contains("a line of the build's own log"), "{out:?}");
}

#[test]
fn a_failure_with_no_undelivered_pointer_keeps_its_exit_status() {
    for (stderr, why) in [
        (
            vec![early_pointer(), final_pointer("failure", "")],
            "failed step",
        ),
        (
            vec![
                early_pointer(),
                final_pointer("failure", ",\"delivery\":\"unconfirmed\""),
            ],
            "unconfirmed delivery",
        ),
        (vec![], "no pointer"),
        (
            vec![pointer(
                "\"event\":\"final\",\"recipe_name\":\"other\",\"status\":\"failure\",\"delivery\":\"undelivered\"",
            )],
            "another recipe's pointer",
        ),
    ] {
        let (out, ran) = run_body(&stderr, "exit 3");
        assert_eq!(out.status.code(), Some(3), "{why}: {out:?}");
        assert_eq!(ran, 1, "{why}");
        assert!(
            !String::from_utf8_lossy(&out.stdout).contains("build_delivery="),
            "{why}: {out:?}"
        );
    }
}

#[test]
fn a_successful_build_exits_zero_without_a_delivery_line() {
    let (out, ran) = run_body(&[early_pointer(), final_pointer("success", "")], "exit 0");
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(ran, 1);
    assert!(!String::from_utf8_lossy(&out.stdout).contains("build_delivery="));
}

#[test]
fn a_build_stopped_by_a_signal_is_passed_on_as_that_signal() {
    let (out, _) = run_body(&[early_pointer()], "kill -s TERM $$");
    assert_eq!(out.status.signal(), Some(15), "{out:?}");
}
