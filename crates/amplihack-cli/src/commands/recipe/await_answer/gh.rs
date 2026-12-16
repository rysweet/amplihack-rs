//! Issue #3931: the one `gh` call an event check makes.

use std::io::Read;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};
use serde_json::Value;

/// The most `gh` output read.
const MAX_GH_OUTPUT: u64 = 8 * 1024 * 1024;

/// Runs `gh` once and reads its stdout as one or more JSON values (a
/// paginated `gh api` prints one per page).
pub(crate) fn gh_json_pages(args: &[&str]) -> Result<Vec<Value>> {
    let mut child = Command::new("gh")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("cannot run gh")?;
    let mut out = Vec::new();
    child
        .stdout
        .take()
        .context("gh stdout")?
        .take(MAX_GH_OUTPUT)
        .read_to_end(&mut out)?;
    let status = child.wait()?;
    if !status.success() {
        bail!(
            "gh {} failed ({status})",
            args.first().copied().unwrap_or_default()
        );
    }
    serde_json::Deserializer::from_slice(&out)
        .into_iter::<Value>()
        .collect::<Result<Vec<_>, _>>()
        .context("gh printed something that is not JSON")
}
