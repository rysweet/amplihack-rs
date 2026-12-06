//! Records CLI launches without running the installed `amplihack`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub struct AmplihackRecorder {
    path: OsString,
    log: PathBuf,
}

impl AmplihackRecorder {
    pub fn new(root: &Path) -> Self {
        let shim_dir = root.join("amplihack-shim");
        fs::create_dir(&shim_dir).expect("create amplihack shim directory");
        let shim = shim_dir.join("amplihack");
        let log = shim.with_extension("invocations");
        fs::write(&log, []).expect("initialize amplihack invocation log");
        fs::write(
            &shim,
            r#"#!/bin/sh
printf 'amplihack %s\n' "$*" >> "$0.invocations" || exit 1
if [ "${1:-}" = "--version" ]; then
    printf 'amplihack 0.0.0-test\n'
fi
"#,
        )
        .expect("write amplihack shim");
        fs::set_permissions(&shim, fs::Permissions::from_mode(0o755))
            .expect("make amplihack shim executable");

        let inherited_path = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(shim_dir).chain(std::env::split_paths(&inherited_path)),
        )
        .expect("prepend amplihack shim to PATH");
        Self { path, log }
    }

    pub fn path(&self) -> &OsStr {
        &self.path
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
