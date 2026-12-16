use std::path::{Path, PathBuf};

#[cfg(test)]
pub(super) fn find_recipe_runner_binary() -> anyhow::Result<PathBuf> {
    find_recipe_runner_binary_until(crate::runner_probe::Until::Deadline, &|_| None)
}

/// The recipe runner's path, once the selected provider's compatibility
/// check passes. The check waits for the runner's answer until `until` ends
/// the wait; if it fails, `stopped` may give the error that ends a stopped
/// run in its place (issue #3914).
pub(super) fn find_recipe_runner_binary_until(
    until: crate::runner_probe::Until<'_>,
    stopped: &dyn Fn(&Path) -> Option<anyhow::Error>,
) -> anyhow::Result<PathBuf> {
    let path = crate::rust_toolchain::find_recipe_runner().ok_or_else(|| {
        anyhow::anyhow!(
            "recipe-runner-rs binary not found. Install it: cargo install --git https://github.com/rysweet/amplihack-recipe-runner or set RECIPE_RUNNER_RS_PATH."
        )
    })?;
    if let Err(error) = crate::freshness::probe_recipe_runner_until(until) {
        return Err(stopped(&path).unwrap_or(error));
    }
    Ok(path)
}
