//! Compile the reflection stand-in once per test process.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

pub(super) fn get(scratch_base: impl FnOnce() -> PathBuf) -> &'static Path {
    static FIXTURE: OnceLock<(PathBuf, PathBuf)> = OnceLock::new();
    let (_, binary) = FIXTURE.get_or_init(|| {
        let dir = tempfile::tempdir_in(scratch_base()).expect("reflection fixture directory");
        let source = dir.path().join("fixture.rs");
        fs::write(&source, include_str!("issue_2053_reflection_fixture.rs"))
            .expect("write reflection fixture source");
        let binary = dir.path().join("reflection-fixture");
        let mut compiler =
            Command::new(std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into()));
        compiler
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", dir.path())
            .current_dir(dir.path());
        if let Some(rustup) = std::env::var_os("RUSTUP_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".rustup")))
        {
            compiler.env("RUSTUP_HOME", rustup);
        }
        // The fixture's working directory is outside the pinned checkout.
        if let Some(toolchain) = std::env::var_os("RUSTUP_TOOLCHAIN") {
            compiler.env("RUSTUP_TOOLCHAIN", toolchain);
        }
        let output = compiler
            .args(["--edition=2024", "--crate-name", "stop_reflection_fixture"])
            .arg(&source)
            .arg("-o")
            .arg(&binary)
            .output()
            .expect("run Rust compiler for reflection fixture");
        assert!(
            output.status.success(),
            "compile Rust fixture: {}",
            String::from_utf8_lossy(&output.stderr)
        );

        extern "C" fn remove_at_exit() {
            if let Some((dir, _)) = FIXTURE.get()
                && let Err(error) = fs::remove_dir_all(dir)
            {
                // A failed diagnostic write must not unwind through a C callback.
                let _ = writeln!(
                    io::stderr().lock(),
                    "failed to remove reflection fixture directory {}: {error}",
                    dir.display()
                );
                // SAFETY: Exit with failure without re-entering the exit
                // handlers. Nextest checks the process status after libtest.
                unsafe { libc::_exit(libc::EXIT_FAILURE) };
            }
        }
        // SAFETY: The C callback captures no state and reads the published
        // fixture paths at normal process exit.
        let registration = unsafe { libc::atexit(remove_at_exit) };
        assert_eq!(registration, 0, "register reflection fixture cleanup");
        (dir.keep(), binary)
    });
    binary
}
