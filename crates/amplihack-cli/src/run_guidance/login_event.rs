//! The events that end a goal loop's usage-limit wait (issue #3599).
//!
//! A goal-loop run whose turns fail twice before the agent starts on a usage
//! limit waits for one of these, not for its owner:
//!
//! - a change to the harness's login file ([`login_file`]), which is what
//!   a login change or a rotator swap writes;
//! - the limit's reset, only where the account's own reading states one.
//!   For Codex that is the earliest `resets_at` of a window at or above its
//!   limit (`amplihack_utils::codex_capacity`, issue #2001, no model call),
//!   read once when the wait starts. Claude and Copilot have no such reader
//!   here, so their wait has no reset.
//!
//! The wait blocks in one `poll(2)` on inotify and on the process that
//! started it (`amplihack_utils::file_event`). It reads the login file only
//! after a write to its folder, never on an interval. It does not retry,
//! probe or launch anything. `recipe guidance wait -- <this command>` stops
//! it when guidance arrives first, and a stop signal ends it.

use super::GuideError;
use amplihack_utils::codex_capacity::{self, Outcome, Reading};
use amplihack_utils::file_event::{self, Waiter, Woke};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// inotify events that count as a write to the watched name: a rename in
/// (`SWAP_MASK`), an in-place write closed (`SWAP_MASK`), a rename out
/// (0x40), a create (0x100) and a removal (0x200). The values are Linux's,
/// written out so the module builds where `libc` has no inotify; there the
/// waiter cannot be made, and the loop waits for guidance alone.
const MASK: u32 = file_event::SWAP_MASK | 0x0000_0040 | 0x0000_0100 | 0x0000_0200;

/// How far above a missing login folder a folder to watch is looked for.
const MAX_ANCESTORS: usize = 4;

/// How a usage-limit wait ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitEnd {
    /// The login file changed.
    LoginChanged,
    /// The reset the account's reading stated came.
    Reset,
}

impl LimitEnd {
    /// The `event` word printed for this end.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::LoginChanged => "login-changed",
            Self::Reset => "limit-reset",
        }
    }
}

/// The folder and file name of `harness`'s login, from `var`: Codex
/// `$CODEX_HOME/auth.json` (default `$HOME/.codex`), Claude
/// `$CLAUDE_CONFIG_DIR/.credentials.json` (default `$HOME/.claude`), Copilot
/// `$COPILOT_HOME/config.json` (default `$HOME/.copilot`). `None` for
/// another harness, or when neither variable gives a folder.
pub(crate) fn login_file(
    harness: &str,
    var: impl Fn(&str) -> Option<String>,
) -> Option<(PathBuf, &'static str)> {
    let (own, home_dir, name) = match harness {
        "codex" => ("CODEX_HOME", ".codex", "auth.json"),
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude", ".credentials.json"),
        "copilot" => ("COPILOT_HOME", ".copilot", "config.json"),
        _ => return None,
    };
    let set = |k: &str| var(k).filter(|v| !v.is_empty());
    let dir = set(own)
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|h| PathBuf::from(h).join(home_dir)))?;
    Some((dir, name))
}

/// The earliest reset of a window at or above its limit; `None` when no
/// window is at its limit or none states a reset.
pub(crate) fn stated_reset(reading: &Reading) -> Option<i64> {
    reading
        .windows
        .iter()
        .filter(|w| w.used_percent.is_some_and(|p| p >= 100.0))
        .filter_map(|w| w.resets_at)
        .min()
}

/// One reading of the Codex account in `home`, for its stated reset. A
/// reading that fails states no reset, and the wait ends on a login change.
pub(crate) fn codex_reset(home: &Path) -> Option<i64> {
    let (secs, _) = codex_capacity::timeout_from_env();
    match codex_capacity::read_account(
        &codex_capacity::codex_bin(),
        home,
        Duration::from_secs(secs),
    ) {
        Outcome::Ok(reading) => stated_reset(&reading),
        _ => None,
    }
}

/// An armed usage-limit wait.
#[derive(Debug)]
pub(crate) struct LimitWait {
    dir: PathBuf,
    name: &'static str,
    baseline: Option<Vec<u8>>,
    reset: Option<i64>,
    parent: u32,
    waiter: Waiter,
}

/// Arms a wait on the login file `name` in `dir`, which ends at `reset`
/// (unix seconds) when one is given. `parent` is the process whose exit
/// also ends it.
///
/// # Errors
///
/// [`GuideError::NotFound`] when no folder at or above `dir` exists, and
/// [`GuideError::Io`] when file events cannot be had (off Linux, or no
/// inotify instance left).
pub(crate) fn arm_limit_wait(
    dir: &Path,
    name: &'static str,
    reset: Option<i64>,
    parent: u32,
) -> Result<LimitWait, GuideError> {
    let waiter = watch(dir, name, parent)?;
    Ok(LimitWait {
        dir: dir.to_path_buf(),
        name,
        baseline: read(dir, name),
        reset,
        parent,
        waiter,
    })
}

impl LimitWait {
    /// Blocks until the login file differs from its contents when the wait
    /// was armed, or the stated reset comes.
    ///
    /// # Errors
    ///
    /// [`GuideError::Io`] when the wait fails or its parent process exits.
    pub(crate) fn wait(mut self) -> Result<LimitEnd, GuideError> {
        loop {
            if self.reset.is_some_and(|r| now() >= r) {
                return Ok(LimitEnd::Reset);
            }
            let woke = self
                .waiter
                .wait(deadline(self.reset))
                .map_err(|e| GuideError::Io(format!("the usage-limit wait failed: {e}")))?;
            match woke {
                Woke::File(_) | Woke::Overflow => {}
                // The watched folder went away or appeared: watch again,
                // then compare, since the file may have come with it.
                Woke::Lost(_) => self.waiter = watch(&self.dir, self.name, self.parent)?,
                Woke::ProcessGone => {
                    return Err(GuideError::Io(
                        "the process that started the usage-limit wait exited".to_string(),
                    ));
                }
                Woke::Deadline => continue,
            }
            if read(&self.dir, self.name) != self.baseline {
                return Ok(LimitEnd::LoginChanged);
            }
        }
    }
}

/// The waiter for `name` in `dir`, or for any name in the nearest folder
/// above it when `dir` does not exist yet.
fn watch(dir: &Path, name: &'static str, parent: u32) -> Result<Waiter, GuideError> {
    let real = |p: &Path| std::fs::canonicalize(p).ok().filter(|r| r.is_dir());
    let target = match real(dir) {
        Some(d) => (d, Some(name)),
        None => dir
            .ancestors()
            .skip(1)
            .take(MAX_ANCESTORS)
            .find_map(real)
            .map(|d| (d, None))
            .ok_or_else(|| {
                GuideError::NotFound(format!("no folder to watch for {}", dir.display()))
            })?,
    };
    let watches = [file_event::Watch {
        dir: target.0,
        name: target.1,
        mask: MASK,
    }];
    Waiter::new(&watches, parent)
        .map_err(|e| GuideError::Io(format!("cannot watch {}: {e}", dir.display())))
}

/// The login file's bytes, compared and never shown; `None` when absent.
fn read(dir: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(dir.join(name)).ok()
}

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The instant of `reset`, or a day ahead when there is none. Reaching a
/// day's deadline reads nothing: the wait blocks again.
fn deadline(reset: Option<i64>) -> Instant {
    let day = Duration::from_secs(86_400);
    let left = reset.map_or(day, |r| {
        Duration::from_secs(u64::try_from(r.saturating_sub(now())).unwrap_or(0)).min(day)
    });
    Instant::now()
        .checked_add(left)
        .unwrap_or_else(Instant::now)
}

#[cfg(test)]
#[path = "login_event_tests.rs"]
mod tests;
