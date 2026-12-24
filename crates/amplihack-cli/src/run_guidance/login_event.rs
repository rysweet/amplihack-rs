//! The events that end a goal loop's usage-limit wait (issue #3599).
//!
//! A goal-loop run whose turns fail twice before the agent starts on a usage
//! limit waits for one of these, not for its owner:
//!
//! - a change to the harness's login file ([`login_file`]), which is what
//!   a login change or a rotator swap writes;
//! - the limit's reset, where the stop itself stated an instant (Gemini,
//!   issue #3819, passed as `--reset-at`) or the account's own reading
//!   states one. For Codex that is the earliest `resets_at` of a window at
//!   or above its limit (`amplihack_utils::codex_capacity`, issue #2001, no
//!   model call), read once when the wait starts. A step under the Codex
//!   profiles root can go on under any account there (issue #2005), so all
//!   of them are read and the first to have room ends the wait. Claude and
//!   Copilot have neither here, so their wait has no reset.
//!
//! The wait blocks in one `poll(2)` on inotify and on the process that
//! started it (`amplihack_utils::file_event`). It reads the login file only
//! after a write to its folder, never on an interval. It does not retry,
//! probe or launch anything. `recipe guidance wait -- <this command>` stops
//! it when guidance arrives first, and a stop signal ends it.

use super::GuideError;
use amplihack_utils::codex_capacity::{self, AccountResult, Outcome, Reading, Window};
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
    /// The reset the stop or the account's reading stated came.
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
/// `$COPILOT_HOME/config.json` (default `$HOME/.copilot`), Gemini
/// `oauth_creds.json` in the `.gemini` of the user's own home. `None` for
/// another harness, or when neither variable gives a folder.
///
/// agy has none here (issue #3827): its sign-in is the owner's and is never
/// read, listed or watched, so an agy limit wait ends at the stated reset,
/// on guidance or on the owner's stop (see `recipe guidance limit-wait`).
///
/// Gemini's is never the private home of one launch (issue #3819): a login
/// made there reaches the user's home when that launch ends, and the private
/// home is then gone.
pub(crate) fn login_file(
    harness: &str,
    var: impl Fn(&str) -> Option<String>,
) -> Option<(PathBuf, &'static str)> {
    if harness == "gemini" {
        use crate::commands::launch::gemini_hooks::user_gemini_dir;
        return user_gemini_dir(|k| var(k).map(Into::into)).map(|dir| (dir, "oauth_creds.json"));
    }
    let (own, home_dir, name) = match harness {
        "codex" => ("CODEX_HOME", ".codex", "auth.json"),
        "claude" => ("CLAUDE_CONFIG_DIR", ".claude", ".credentials.json"),
        "copilot" => ("COPILOT_HOME", ".copilot", "config.json"),
        // "agy" falls here on purpose: see above.
        _ => return None,
    };
    let set = |k: &str| var(k).filter(|v| !v.is_empty());
    let dir = set(own)
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|h| PathBuf::from(h).join(home_dir)))?;
    Some((dir, name))
}

/// The windows of `reading` at or above their limit.
fn full(reading: &Reading) -> impl Iterator<Item = &Window> {
    let at_limit = |w: &&Window| w.used_percent.is_some_and(|p| p >= 100.0);
    reading.windows.iter().filter(at_limit)
}

/// The earliest reset of a window at or above its limit; `None` when no
/// window is at its limit or none states a reset.
pub(crate) fn stated_reset(reading: &Reading) -> Option<i64> {
    full(reading).filter_map(|w| w.resets_at).min()
}

/// The first instant after `now` at which one of the accounts read in `rows`
/// has room: the latest reset of its windows at their limit. An account with
/// room already, or with a full window that states no reset, gives none.
fn first_room(rows: &[AccountResult], now: i64) -> Option<i64> {
    let room = |row: &AccountResult| match &row.outcome {
        Outcome::Ok(reading) => {
            let resets: Option<Vec<i64>> = full(reading).map(|w| w.resets_at).collect();
            resets?.into_iter().max()
        }
        _ => None,
    };
    rows.iter().filter_map(room).filter(|at| *at > now).min()
}

/// One reading for the reset that ends the wait of a step on the Codex
/// account in `home`: of every account under the profiles root when `home`
/// is one of them, else of `home` alone. `None` when no reset after `now` is
/// stated, and the wait ends on a login change.
pub(crate) fn codex_reset(home: &Path, now: i64) -> Option<i64> {
    let bin = codex_capacity::codex_bin();
    let timeout = Duration::from_secs(codex_capacity::timeout_from_env().0);
    if let Some((accounts, _)) = codex_capacity::own_account() {
        return first_room(&codex_capacity::read_all(&bin, &accounts, timeout), now);
    }
    match codex_capacity::read_account(&bin, home, timeout) {
        Outcome::Ok(reading) => stated_reset(&reading).filter(|at| *at > now),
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
    /// The folder the waiter watches: the login folder, or the nearest
    /// existing folder above it.
    watched: PathBuf,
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
    arm_with(dir, name, reset, parent, &mut || {})
}

/// [`arm_limit_wait`], with `between` run after each look for the folder to
/// watch and before its watch is registered. Production passes a no-op; a
/// test uses it to make a folder appear inside that window.
fn arm_with(
    dir: &Path,
    name: &'static str,
    reset: Option<i64>,
    parent: u32,
    between: &mut dyn FnMut(),
) -> Result<LimitWait, GuideError> {
    let (waiter, watched) = watch_with(dir, name, parent, between)?;
    // The baseline is read only once the final watch is in place, so a
    // login written after this read always wakes the waiter.
    Ok(LimitWait {
        dir: dir.to_path_buf(),
        name,
        baseline: read(dir, name),
        reset,
        parent,
        waiter,
        watched,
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
            if let Some(end) = self.step()? {
                return Ok(end);
            }
        }
    }

    /// Handles one wake: `Some` when the wait has ended, `None` when it
    /// goes on.
    ///
    /// # Errors
    ///
    /// As [`LimitWait::wait`].
    pub(crate) fn step(&mut self) -> Result<Option<LimitEnd>, GuideError> {
        if self.reset.is_some_and(|r| now() >= r) {
            return Ok(Some(LimitEnd::Reset));
        }
        let woke = self
            .waiter
            .wait(deadline(self.reset))
            .map_err(|e| GuideError::Io(format!("the usage-limit wait failed: {e}")))?;
        match woke {
            // A change in the login folder: compare below.
            Woke::File(_) | Woke::Overflow if self.on_login_folder() => {}
            // A change in a folder above a missing login folder, which may
            // be the login folder or one nearer to it appearing; or the
            // watched folder went away. Watch again, then compare, since
            // the file may have come with it.
            Woke::File(_) | Woke::Overflow | Woke::Lost(_) => self.rewatch()?,
            Woke::ProcessGone => {
                return Err(GuideError::Io(
                    "the process that started the usage-limit wait exited".to_string(),
                ));
            }
            Woke::Deadline => return Ok(None),
        }
        if read(&self.dir, self.name) != self.baseline {
            return Ok(Some(LimitEnd::LoginChanged));
        }
        Ok(None)
    }

    /// The folder the waiter watches now.
    #[cfg(test)]
    pub(crate) fn watched(&self) -> &Path {
        &self.watched
    }

    fn on_login_folder(&self) -> bool {
        real_dir(&self.dir).is_some_and(|d| d == self.watched)
    }

    fn rewatch(&mut self) -> Result<(), GuideError> {
        let (waiter, watched) = watch_with(&self.dir, self.name, self.parent, &mut || {})?;
        self.waiter = waiter;
        self.watched = watched;
        Ok(())
    }
}

/// `p` resolved, when it is a real folder.
fn real_dir(p: &Path) -> Option<PathBuf> {
    std::fs::canonicalize(p).ok().filter(|r| r.is_dir())
}

/// The nearest existing folder at or above `dir`, with how many steps above
/// `dir` it is (0 for `dir` itself).
fn nearest(dir: &Path) -> Option<(usize, PathBuf)> {
    dir.ancestors()
        .take(MAX_ANCESTORS + 1)
        .enumerate()
        .find_map(|(up, p)| real_dir(p).map(|d| (up, d)))
}

/// The waiter for `name` in `dir`, or for any name in the nearest folder
/// above it when `dir` does not exist yet, with the folder it watches.
///
/// A folder above `dir` is looked at again once its watch is in place: a
/// folder made nearer to `dir` between the look and the watch raised no
/// event there, so the watch moves to it. Each move is strictly nearer to
/// `dir`, so there are at most `MAX_ANCESTORS + 1` passes.
fn watch_with(
    dir: &Path,
    name: &'static str,
    parent: u32,
    between: &mut dyn FnMut(),
) -> Result<(Waiter, PathBuf), GuideError> {
    let missing = || GuideError::NotFound(format!("no folder to watch for {}", dir.display()));
    let (mut up, mut target) = nearest(dir).ok_or_else(missing)?;
    loop {
        between();
        let watches = [file_event::Watch {
            dir: target.clone(),
            name: (up == 0).then_some(name),
            mask: MASK,
        }];
        let waiter = Waiter::new(&watches, parent)
            .map_err(|e| GuideError::Io(format!("cannot watch {}: {e}", dir.display())))?;
        if up == 0 {
            return Ok((waiter, target));
        }
        match nearest(dir) {
            Some((nearer, d)) if nearer < up => (up, target) = (nearer, d),
            _ => return Ok((waiter, target)),
        }
    }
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
