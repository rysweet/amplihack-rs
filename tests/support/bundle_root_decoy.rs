//! Re-run named tests of the running test binary with `AMPLIHACK_BUNDLE_ROOT`
//! set to a decoy bundle or a missing bundle, and require each one to pass.
//! The missing selection also carries an exited parent and unusable recovery
//! attachment, reproducing the environment of an earlier recipe run (#3826).
//!
//! A recipe run exports `AMPLIHACK_BUNDLE_ROOT`, and that selection outranks
//! every root a resolution test builds. A test that asserts bundle, recipe or
//! asset resolution therefore clears the variable for the code or child
//! process under test. The decoy is a canonical `amplifier-bundle` whose
//! helpers, hooks, session folder and recipes differ from the checkout's, so a
//! test that inherits the selection resolves the decoy's files and fails.
//!
//! One definition, compiled into each test binary that holds such tests.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;

const BUNDLE_ROOT_ENV: &str = "AMPLIHACK_BUNDLE_ROOT";

/// The checkout's `amplifier-bundle`, found above the including crate.
fn checkout_bundle() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .map(|dir| dir.join("amplifier-bundle"))
        .find(|bundle| bundle.join("recipes").is_dir())
        .expect("find the checkout's amplifier-bundle above CARGO_MANIFEST_DIR")
}

fn write_stub(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("stub has a parent"))
        .expect("create decoy folder");
    std::fs::write(path, body).expect("write decoy file");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .expect("make decoy file executable");
    }
}

/// Write a decoy `amplifier-bundle` under `root`. Each helper script exits 97
/// and names itself on standard error. Each recipe keeps its file name and
/// takes a `decoy-` name and one failing step.
pub fn write_decoy_bundle(root: &Path) {
    let bundle = root.join("amplifier-bundle");
    let stub = |name: &str| format!("#!/usr/bin/env bash\necho DECOY-{name} >&2\nexit 97\n");
    write_stub(
        &bundle.join("bin/multitask-orchestrator.sh"),
        &stub("multitask-orchestrator.sh"),
    );
    for dir in ["hooks", "session"] {
        write_stub(
            &bundle.join("tools/amplihack").join(dir).join("DECOY"),
            "decoy\n",
        );
    }
    let checkout = checkout_bundle();
    for entry in std::fs::read_dir(checkout.join("tools")).expect("list checkout tools") {
        let name = entry.expect("read tools entry").file_name();
        let name = name.to_string_lossy();
        if name.ends_with(".sh") {
            write_stub(&bundle.join("tools").join(&*name), &stub(&name));
        }
    }
    for entry in std::fs::read_dir(checkout.join("recipes")).expect("list checkout recipes") {
        let name = entry.expect("read recipes entry").file_name();
        let name = name.to_string_lossy();
        if let Some(stem) = name.strip_suffix(".yaml") {
            write_stub(
                &bundle.join("recipes").join(&*name),
                &format!(
                    "name: decoy-{stem}\ndescription: decoy recipe\nsteps:\n  - id: decoy\n    type: bash\n    command: \"exit 97\"\n"
                ),
            );
        }
    }
}

/// Re-run each test in `tests` (full paths, as `--exact` takes them) alone
/// in a fresh process of this binary, with `AMPLIHACK_BUNDLE_ROOT` naming a
/// canonical decoy bundle, then a missing bundle with an exited parent and
/// unusable recovery attachment. Require exactly one pass from each run.
///
/// A child copies the parent's environment and working directory when it is
/// spawned and keeps them for its whole life. In a lib test binary, sibling
/// tests point `PATH`, `HOME` and the working directory at temporary folders
/// while they hold the crate's environment lock, so `env_lock` must be that
/// lock: it is held around `spawn()` only, which gives the child a settled
/// environment, and released while the child runs, so the suite stays
/// parallel. The helper is shared between crates, so the caller supplies it.
///
/// Pass `None` only from a binary in which no test changes the process
/// environment or working directory: `cli_integration`, where
/// `test_harness_binary_path_contract_test` confines such changes to quiet
/// children, and the root `integration` binary, which makes none.
pub fn assert_tests_pass_with_decoy_bundle(env_lock: Option<&Mutex<()>>, tests: &[&str]) {
    let temp = tempfile::tempdir().expect("create decoy bundle root");
    let root = temp
        .path()
        .canonicalize()
        .expect("canonicalize decoy bundle root");
    write_decoy_bundle(&root);
    let exe = std::env::current_exe().expect("resolve the running test binary");
    let mut parent = Command::new("/bin/sh")
        .args(["-c", "exit 0"])
        .env_clear()
        .spawn()
        .expect("start the parent fixture");
    let exited_pid = parent.id().to_string();
    assert!(parent.wait().expect("reap the parent fixture").success());
    let missing_root = root.join("removed-bundle");
    for selection in [&root, &missing_root] {
        for test in tests {
            let child = {
                let _settled = env_lock.map(|lock| lock.lock().unwrap_or_else(|p| p.into_inner()));
                let mut command = Command::new(&exe);
                if selection == &missing_root {
                    command
                        .env("AMPLIHACK_PARENT_RECIPE_PID", &exited_pid)
                        .env("AMPLIHACK_PARENT_RECIPE_STARTTIME", "1")
                        .env(
                            "AMPLIHACK_RECOVERY_ATTACHMENT",
                            root.join("missing-attachment"),
                        )
                        .env(
                            "AMPLIHACK_RECOVERY_DESCRIPTOR",
                            root.join("missing-descriptor"),
                        );
                }
                command
                    .args(["--exact", test, "--test-threads=1", "--nocapture"])
                    .env(BUNDLE_ROOT_ENV, selection)
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap_or_else(|e| panic!("cannot re-run {test} in {}: {e}", exe.display()))
            };
            let output = child
                .wait_with_output()
                .unwrap_or_else(|e| panic!("cannot collect the re-run of {test}: {e}"));
            let stdout = String::from_utf8_lossy(&output.stdout);
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                output.status.success(),
                "{test} failed with inherited run environment and bundle {} ({}):\n\
             --- stdout\n{stdout}\n--- stderr\n{stderr}",
                selection.display(),
                output.status
            );
            // `--exact` with a wrong name exits 0 having run nothing.
            assert!(
                stdout.contains("test result: ok. 1 passed"),
                "re-running {test} ran no test; is the name right?\n{stdout}"
            );
        }
    }
}
