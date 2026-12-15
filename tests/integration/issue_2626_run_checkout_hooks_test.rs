//! Issue #2626: a run's checkout runs the repository's pre-commit and pre-push
//! hooks from its first commit and its first push.
//!
//! Runs `amplifier-bundle/recipes/tests/test-issue-2626-run-checkout-hooks.sh`,
//! which drives the shipped setup steps and helpers against a local bare
//! remote with a stand-in `pre-commit`, and pins that CI runs it.

use std::fs;
use std::path::{Path, PathBuf};

use crate::isolated_amplihack::isolated;

const SCRIPT: &str = "amplifier-bundle/recipes/tests/test-issue-2626-run-checkout-hooks.sh";

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .find(|path| path.join("amplifier-bundle/recipes").is_dir())
        .map(Path::to_path_buf)
        .expect("workspace must contain amplifier-bundle/recipes")
}

#[test]
fn shell_test_is_wired_into_ci() {
    let ci =
        fs::read_to_string(workspace_root().join(".github/workflows/ci.yml")).expect("read ci.yml");
    assert!(
        ci.contains(SCRIPT),
        "ci.yml must run the #2626 shell test like the other recipe shell tests"
    );
}

#[test]
fn run_checkout_hooks_shell_contract_passes() {
    let script = workspace_root().join(SCRIPT);
    assert!(script.is_file(), "missing {}", script.display());

    let fixture = tempfile::Builder::new()
        .prefix("issue-2626-hooks-")
        .tempdir()
        .expect("create owned fixture parent");
    let tmp = fixture.path().join("tmp");
    fs::create_dir(&tmp).expect("create owned TMPDIR");

    let out = isolated("bash")
        .arg(&script)
        .current_dir(fixture.path())
        .env("PATH", std::env::var_os("PATH").expect("host tool PATH"))
        .env("HOME", fixture.path())
        .env("TMPDIR", &tmp)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("run the #2626 shell test");

    assert!(
        out.status.success(),
        "test-issue-2626-run-checkout-hooks.sh failed ({:?})\n--- stdout ---\n{}\n--- stderr ---\n{}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    let left: Vec<_> = fs::read_dir(&tmp)
        .expect("list owned TMPDIR")
        .map(|entry| entry.expect("TMPDIR entry").file_name())
        .collect();
    assert!(left.is_empty(), "the shell test left {left:?} in TMPDIR");
}
