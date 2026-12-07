//! Records CLI launches without running the installed `amplihack`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

// The shared stub writer. Neither target that includes this file has it.
#[path = "../../crates/amplihack-cli/tests/support/exec_stub.rs"]
#[allow(dead_code)]
mod exec_stub;

const SHIM_TEXT: &str = r#"#!/bin/sh
printf 'amplihack %s\n' "$*" >> "$0.invocations" || exit 1
if [ "${1:-}" = "--version" ]; then
    printf 'amplihack 0.0.0-test\n'
fi
"#;

pub struct AmplihackRecorder {
    path: OsString,
    shim: PathBuf,
    log: PathBuf,
}

impl AmplihackRecorder {
    pub fn new(root: &Path) -> Self {
        let shim_dir = root.join("amplihack-shim");
        fs::create_dir(&shim_dir).expect("create amplihack shim directory");
        let shim = shim_dir.join("amplihack");
        let log = shim.with_extension("invocations");
        // A `sh` child writes the shim, so this process holds no write
        // descriptor that a sibling test's fork could keep open (ETXTBSY).
        exec_stub::write_executable(&shim, SHIM_TEXT, 0o755);

        let inherited_path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(shim_dir).chain(std::env::split_paths(&inherited_path)),
        )
        .expect("prepend amplihack shim to PATH");
        Self { path, shim, log }
    }

    pub fn path(&self) -> &OsStr {
        &self.path
    }

    /// Verify that the target environment can execute the shim and record a call.
    pub fn verify(&self, command: impl FnOnce(&Path) -> Command) {
        let shim = self.shim.display();
        let output = command(&self.shim)
            .env("PATH", self.path())
            .arg("--version")
            .output()
            .unwrap_or_else(|error| panic!("Failed to execute amplihack shim at {shim}: {error}"));
        assert!(
            output.status.success(),
            "Amplihack shim at {shim} failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        );
        let log = fs::read_to_string(&self.log).expect("read amplihack shim probe log");
        assert_eq!(log, "amplihack --version\n", "shim probe at {shim}");
        fs::write(&self.log, []).expect("clear amplihack shim probe log");
    }

    pub fn assert_unused(&self, case: &str) {
        // The hook waits for the --version probe before spawning an indexer,
        // so a regression records that invocation before the hook returns.
        let log = fs::read(&self.log).expect("read amplihack invocation log");
        assert!(
            log.is_empty(),
            "{case} unexpectedly invoked amplihack:\n{}",
            String::from_utf8_lossy(&log)
        );
    }
}
