//! Asset readers use a selected bundle exclusively through a published-link
//! transition. These fixtures do not install anything or change runtime state.

use amplihack_utils::{bundle_selection, resolve_bundle_asset, runtime_assets};
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

static ENV: Mutex<()> = Mutex::new(());
const ASSET: &str = "amplifier-bundle/bin/multitask-orchestrator.sh";

struct Fixture {
    _temp: tempfile::TempDir,
    previous: Vec<(&'static str, Option<OsString>)>,
    home: PathBuf,
    first: PathBuf,
    second: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let first = home.join(".amplihack/releases/first");
        let second = home.join(".amplihack/releases/second");
        for (root, value) in [(&first, "first"), (&second, "second")] {
            fs::create_dir_all(root.join("amplifier-bundle/bin")).unwrap();
            fs::write(root.join(ASSET), value).unwrap();
        }
        let variables = [
            "HOME",
            "AMPLIHACK_HOME",
            "CODEX_HOME",
            bundle_selection::BUNDLE_ROOT_ENV,
        ];
        let previous = variables
            .into_iter()
            .map(|name| (name, std::env::var_os(name)))
            .collect();
        // The integration-test executable has its own environment. All tests
        // in this file acquire ENV before constructing or dropping a fixture.
        unsafe {
            std::env::set_var("HOME", &home);
            std::env::remove_var("AMPLIHACK_HOME");
            std::env::remove_var("CODEX_HOME");
            std::env::set_var(bundle_selection::BUNDLE_ROOT_ENV, &first);
        }
        Self {
            _temp: temp,
            previous,
            home,
            first,
            second,
        }
    }

    fn select(&self, root: &Path) {
        // SAFETY: ENV is held for the entire test.
        unsafe { std::env::set_var(bundle_selection::BUNDLE_ROOT_ENV, root) };
    }

    fn assert_selected_asset(&self, root: &Path, value: &str) {
        assert_eq!(
            bundle_selection::selected_root().unwrap(),
            Some(root.to_path_buf())
        );
        assert_eq!(
            runtime_assets::iter_runtime_roots(),
            vec![root.to_path_buf()]
        );
        let paths = [
            resolve_bundle_asset::resolve_asset(ASSET).unwrap(),
            resolve_bundle_asset::resolve_named_asset("multitask-orchestrator").unwrap(),
            runtime_assets::resolve_asset_path(
                "multitask-orchestrator",
                std::slice::from_ref(&self.second),
            )
            .unwrap(),
        ];
        for path in paths {
            assert_eq!(path, root.join(ASSET));
            assert_eq!(fs::read_to_string(path).unwrap(), value);
        }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        for (name, value) in &self.previous {
            // SAFETY: ENV is still held while the fixture is dropped.
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn selection_survives_a_published_link_transition() {
    let _lock = ENV.lock().unwrap();
    let f = Fixture::new();
    let published = f.home.join(".amplihack/amplifier-bundle");
    std::os::unix::fs::symlink(f.first.join("amplifier-bundle"), &published).unwrap();
    f.assert_selected_asset(&f.first, "first");
    fs::remove_file(&published).unwrap();
    std::os::unix::fs::symlink(f.second.join("amplifier-bundle"), &published).unwrap();
    f.assert_selected_asset(&f.first, "first");
    assert!(std::env::var_os("AMPLIHACK_HOME").is_none());
    assert!(std::env::var_os("CODEX_HOME").is_none());

    f.select(&f.second);
    f.assert_selected_asset(&f.second, "second");
}

#[test]
fn missing_selected_asset_does_not_search_another_root() {
    let _lock = ENV.lock().unwrap();
    let f = Fixture::new();
    fs::remove_file(f.first.join(ASSET)).unwrap();
    // The alternative root has the asset, but it cannot supply a replacement.
    unsafe { std::env::set_var("AMPLIHACK_HOME", &f.second) };
    assert!(resolve_bundle_asset::resolve_asset(ASSET).is_err());
    assert!(resolve_bundle_asset::resolve_named_asset("multitask-orchestrator").is_err());
    assert!(
        runtime_assets::resolve_asset_path(
            "multitask-orchestrator",
            std::slice::from_ref(&f.second)
        )
        .is_err()
    );
    assert_eq!(
        std::env::var_os("AMPLIHACK_HOME"),
        Some(f.second.clone().into_os_string())
    );
}

#[test]
fn invalid_selection_does_not_enable_discovery() {
    let _lock = ENV.lock().unwrap();
    let f = Fixture::new();
    for root in [PathBuf::from("relative"), f.home.join("missing")] {
        f.select(&root);
        assert!(bundle_selection::selected_root().is_err());
        assert!(runtime_assets::iter_runtime_roots().is_empty());
        assert!(resolve_bundle_asset::resolve_asset(ASSET).is_err());
        assert!(resolve_bundle_asset::resolve_named_asset("multitask-orchestrator").is_err());
        assert!(
            runtime_assets::resolve_asset_path(
                "multitask-orchestrator",
                std::slice::from_ref(&f.second)
            )
            .is_err()
        );
    }
}

#[cfg(unix)]
#[test]
fn a_published_bundle_link_is_not_a_canonical_selection() {
    let _lock = ENV.lock().unwrap();
    let f = Fixture::new();
    std::os::unix::fs::symlink(
        f.first.join("amplifier-bundle"),
        f.home.join("amplifier-bundle"),
    )
    .unwrap();
    f.select(&f.home);
    assert!(bundle_selection::selected_root().is_err());
    assert!(resolve_bundle_asset::resolve_asset(ASSET).is_err());
}

#[cfg(unix)]
#[test]
fn selected_asset_cannot_escape_through_a_link() {
    let _lock = ENV.lock().unwrap();
    let f = Fixture::new();
    fs::remove_file(f.first.join(ASSET)).unwrap();
    std::os::unix::fs::symlink(f.second.join(ASSET), f.first.join(ASSET)).unwrap();
    assert!(resolve_bundle_asset::resolve_asset(ASSET).is_err());
    assert!(resolve_bundle_asset::resolve_named_asset("multitask-orchestrator").is_err());
    assert!(
        runtime_assets::resolve_asset_path(
            "multitask-orchestrator",
            std::slice::from_ref(&f.second)
        )
        .is_err()
    );
}
