#![allow(dead_code)]
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// The six profile-redirecting variables and the guards that keep a test's
/// settings writes inside its own temporary home (issue #2922). One
/// definition, shared with the other crates' `test_support`.
#[path = "../../../tests/support/claude_profile_isolation.rs"]
pub(crate) mod claude_profile_isolation;

/// Re-runs named tests of this binary with a decoy `AMPLIHACK_BUNDLE_ROOT`.
#[path = "../../../tests/support/bundle_root_decoy.rs"]
pub(crate) mod bundle_root_decoy;

#[path = "../../../tests/support/recipe_run_env.rs"]
pub(crate) mod recipe_run_env;

/// The shared stub writer: a short-lived `sh` writes each executable, so no
/// fork of this process can inherit a write descriptor to it and make a
/// concurrent exec fail with `ETXTBSY` (issues #1973 and #3699).
#[path = "../../amplihack-cli/tests/support/exec_stub.rs"]
#[allow(dead_code)]
pub(crate) mod exec_stub;

/// Single global lock for all environment-mutating tests.
///
/// Both HOME and CWD mutations must serialize through one lock to prevent
/// races. Tests that need both HOME and CWD should acquire `env_lock()` once.
///
/// Creating the lock also fires [`claude_profile_isolation::purge_inherited`]
/// (issue #2922), so a `CLAUDE_CONFIG_DIR` or login profile inherited from the
/// session that started `cargo test` is gone before the first test that holds
/// this lock mutates anything. It runs exactly once per process.
pub(crate) fn env_lock() -> &'static Mutex<()> {
    static ENV_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    ENV_LOCK.get_or_init(|| {
        claude_profile_isolation::purge_inherited();
        Mutex::new(())
    })
}

/// Alias for `env_lock()` — all env locks use the same underlying mutex.
pub(crate) fn home_env_lock() -> &'static Mutex<()> {
    env_lock()
}

/// Alias for `env_lock()` — all env locks use the same underlying mutex.
pub(crate) fn cwd_env_lock() -> &'static Mutex<()> {
    env_lock()
}

/// RAII guard for process environment variables mutated by tests.
///
/// A guard whose keys include `HOME` also carries a
/// [`claude_profile_isolation::ClaudeProfileIsolation`], so pointing `HOME` at
/// a temporary folder through this type cannot leave an inherited
/// `CLAUDE_CONFIG_DIR` pointing at a developer's live profile (issue #2922).
pub(crate) struct EnvGuard {
    previous: Vec<(OsString, Option<OsString>)>,
    // Field order is drop order, and `Drop::drop` below runs before either
    // field: the variables this guard set are restored first, then the six
    // profile variables.
    _profile: Option<claude_profile_isolation::ClaudeProfileIsolation>,
}

impl EnvGuard {
    pub(crate) fn set<const N: usize>(values: [(&str, &str); N]) -> Self {
        let profile = values
            .iter()
            .any(|(name, _)| *name == "HOME")
            .then(claude_profile_isolation::ClaudeProfileIsolation::new);
        let previous = values
            .iter()
            .map(|(name, _)| (OsString::from(name), std::env::var_os(name)))
            .collect();
        for (name, value) in values {
            unsafe { std::env::set_var(name, value) };
        }
        Self {
            previous,
            _profile: profile,
        }
    }

    /// Remove `names` until the guard drops, restoring each on drop.
    pub(crate) fn unset<const N: usize>(names: [&str; N]) -> Self {
        let previous = names
            .iter()
            .map(|name| (OsString::from(name), std::env::var_os(name)))
            .collect();
        for name in names {
            unsafe { std::env::remove_var(name) };
        }
        Self {
            previous,
            _profile: None,
        }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (name, value) in self.previous.drain(..) {
            unsafe {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }
}

/// Point `HOME` at `path`, returning the prior value for [`restore_home`].
///
/// This also fires [`claude_profile_isolation::purge_inherited`] (issue
/// #2922), so an inherited `CLAUDE_CONFIG_DIR` cannot send a settings write
/// out of `path`. The purge has no restore; a fixture that needs the six
/// profile variables put back afterwards takes a [`HomeGuard`] instead.
///
/// The caller must hold `env_lock()`.
pub(crate) fn set_home(path: &Path) -> Option<std::ffi::OsString> {
    claude_profile_isolation::purge_inherited();
    let previous = std::env::var_os("HOME");
    unsafe {
        std::env::set_var("HOME", path);
    }
    previous
}

pub(crate) fn restore_home(previous: Option<std::ffi::OsString>) {
    if let Some(value) = previous {
        unsafe { std::env::set_var("HOME", value) };
    } else {
        unsafe { std::env::remove_var("HOME") };
    }
}

pub(crate) fn set_cwd(path: &Path) -> std::io::Result<std::path::PathBuf> {
    let previous = std::env::current_dir()?;
    std::env::set_current_dir(path)?;
    Ok(previous)
}

pub(crate) fn restore_cwd(previous: &Path) -> std::io::Result<()> {
    std::env::set_current_dir(previous)
}

/// RAII guard that sets the current working directory and restores the
/// previous value on drop, even when the test panics.
///
/// Tests must acquire `env_lock()` (or an alias like `cwd_env_lock()`) before
/// constructing this guard so concurrent tests don't observe the mutated cwd.
/// Restore-on-drop is best-effort: if the prior cwd was deleted, the
/// restoration is silently dropped — but the guard will never leak the test's
/// chosen cwd into a subsequent test that runs in the same process.
pub(crate) struct CwdGuard {
    previous: PathBuf,
}

impl CwdGuard {
    /// Switch the process cwd to `path`, returning a guard that restores the
    /// prior cwd on drop.
    pub(crate) fn set(path: &Path) -> std::io::Result<Self> {
        let previous = std::env::current_dir()?;
        std::env::set_current_dir(path)?;
        Ok(Self { previous })
    }
}

impl Drop for CwdGuard {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.previous);
    }
}

/// RAII guard that sets `HOME` and restores the previous value on drop, even
/// when the test panics.
///
/// Tests must acquire `env_lock()` (or `home_env_lock()`) before constructing
/// this guard so concurrent tests don't observe the mutated HOME.
pub(crate) struct HomeGuard {
    previous: Option<std::ffi::OsString>,
    // Issue #2922. Field order is drop order, and `Drop::drop` below runs
    // before either field, so `HOME` is restored first and the six profile
    // variables after it.
    _profile: claude_profile_isolation::ClaudeProfileIsolation,
}

impl HomeGuard {
    /// Set `HOME` to `path`, returning a guard that restores (or unsets) the
    /// prior value on drop.
    ///
    /// The guard also clears the six variables that would redirect a settings
    /// write out of `path` ([`claude_profile_isolation`], issue #2922) and
    /// restores them with `HOME`.
    pub(crate) fn set(path: &Path) -> Self {
        let profile = claude_profile_isolation::ClaudeProfileIsolation::new();
        let previous = std::env::var_os("HOME");
        // SAFETY: edition 2024 requires unsafe; tests serialise via env_lock().
        unsafe {
            std::env::set_var("HOME", path);
        }
        Self {
            previous,
            _profile: profile,
        }
    }
}

impl Drop for HomeGuard {
    fn drop(&mut self) {
        // SAFETY: edition 2024 requires unsafe; tests serialise via env_lock().
        unsafe {
            match self.previous.take() {
                Some(value) => std::env::set_var("HOME", value),
                None => std::env::remove_var("HOME"),
            }
        }
    }
}

/// RAII guard that clears `AMPLIHACK_GRAPH_DB_PATH` and `AMPLIHACK_KUZU_DB_PATH`
/// for the duration of a test and restores the previous values on drop.
///
/// `EnvBuilder::with_project_graph_db` reads these env vars first and falls
/// back to a project-derived path only when neither is set. Tests that assert
/// against the project-derived path therefore must clear any ambient values
/// the developer's shell or CI runner may have set, otherwise the leaking
/// value wins and the assertion fails. Acquire the `env_lock()` before
/// constructing this guard so concurrent tests don't observe the cleared
/// state.
pub(crate) struct ClearedGraphDbEnv {
    previous_graph: Option<std::ffi::OsString>,
    previous_kuzu: Option<std::ffi::OsString>,
}

impl ClearedGraphDbEnv {
    pub(crate) fn new() -> Self {
        let previous_graph = std::env::var_os("AMPLIHACK_GRAPH_DB_PATH");
        let previous_kuzu = std::env::var_os("AMPLIHACK_KUZU_DB_PATH");
        unsafe {
            std::env::remove_var("AMPLIHACK_GRAPH_DB_PATH");
            std::env::remove_var("AMPLIHACK_KUZU_DB_PATH");
        }
        Self {
            previous_graph,
            previous_kuzu,
        }
    }
}

impl Drop for ClearedGraphDbEnv {
    fn drop(&mut self) {
        unsafe {
            match self.previous_graph.take() {
                Some(value) => std::env::set_var("AMPLIHACK_GRAPH_DB_PATH", value),
                None => std::env::remove_var("AMPLIHACK_GRAPH_DB_PATH"),
            }
            match self.previous_kuzu.take() {
                Some(value) => std::env::set_var("AMPLIHACK_KUZU_DB_PATH", value),
                None => std::env::remove_var("AMPLIHACK_KUZU_DB_PATH"),
            }
        }
    }
}
