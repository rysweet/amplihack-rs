//! Read-only bundle selection, independent of mutable runtime locations.
//!
//! A recipe launcher exports a canonical directory containing a real
//! `amplifier-bundle` directory. Readers use that directory exclusively.
//! This selection does not establish trust; callers that require trusted
//! assets still apply their ownership, permissions and release checks.

use anyhow::{Context, Result, ensure};
use std::path::PathBuf;

pub const BUNDLE_ROOT_ENV: &str = "AMPLIHACK_BUNDLE_ROOT";

/// Read an inherited selection without discovering a replacement bundle.
///
/// Missing assets and invalid selections must not cause a reader to search
/// another installation. An unset or empty variable leaves ordinary discovery
/// in effect. This function does not read or change `AMPLIHACK_HOME`.
pub fn selected_root() -> Result<Option<PathBuf>> {
    let Some(raw) = std::env::var_os(BUNDLE_ROOT_ENV).filter(|value| !value.is_empty()) else {
        return Ok(None);
    };
    let root = PathBuf::from(raw);
    ensure!(root.is_absolute(), "{BUNDLE_ROOT_ENV} must be absolute");
    let bundle = root.join("amplifier-bundle");
    ensure!(
        bundle.is_dir(),
        "selected bundle not found: {}",
        bundle.display()
    );
    ensure!(
        bundle.canonicalize().context("resolve selected bundle")? == bundle,
        "{BUNDLE_ROOT_ENV} must select a canonical bundle directory"
    );
    Ok(Some(root))
}
