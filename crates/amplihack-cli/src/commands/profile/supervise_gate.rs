//! Which nested `-p` launches run under a supervisor: the auto-switch rerun
//! supervisor (#1569) and the usage-limit wait (#1618). See the Gate section
//! of docs/reference/profile-command.md#usage-limit-wait.

use anyhow::Result;

/// Runs a nested `-p` launch under the usage-limit supervisor when
/// auto-switch is on for an inherited profile, or when the launch is a recipe
/// step, with the usage-limit wait on or off. Returns the exit code to use,
/// or `None` to launch normally. With neither, this reads the environment and
/// at most the settings files.
pub fn maybe_supervise(
    flag: Option<&str>,
    docker: bool,
    auto: bool,
    claude_args: &[String],
) -> Result<Option<i32>> {
    #[cfg(unix)]
    return unix::maybe_supervise(flag, docker, auto, claude_args);
    #[cfg(not(unix))]
    {
        let _ = (flag, docker, auto, claude_args);
        Ok(None)
    }
}

#[cfg(unix)]
mod unix {
    use super::super::auto_switch::{self, SUPERVISED_ENV};
    use super::super::harness_overflow::Step as HarnessOverflow;
    use super::super::limit_wait::{self, Waiter, fingerprint::Watch};
    use super::super::name::ProfileName;
    use super::super::store::ProfileStore;
    use super::super::{PROFILE_ENV, docker_env_active, unsupported_mode};
    use super::default_profile;
    use anyhow::Result;
    use std::ffi::OsStr;
    use std::path::Path;

    pub(super) fn maybe_supervise(
        flag: Option<&str>,
        docker: bool,
        auto: bool,
        claude_args: &[String],
    ) -> Result<Option<i32>> {
        // 1. Only an inherited profile, or none, is supervised.
        if flag.is_some() {
            return Ok(None);
        }
        // 2. Only a print launch.
        let parsed = limit_wait::claude_args::parse(claude_args);
        if !parsed.print {
            return Ok(None);
        }
        // 3. Never a launch that is itself a supervised attempt.
        if std::env::var_os(SUPERVISED_ENV).is_some_and(|v| !v.is_empty()) {
            return Ok(None);
        }
        // 4. The wait's settings are read only for a recipe step. Exactly
        // "1": `util::is_noninteractive` also counts piped stdin.
        let wait = (std::env::var_os("AMPLIHACK_NONINTERACTIVE").as_deref()
            == Some(OsStr::new("1")))
        .then(|| {
            let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
            limit_wait::settings::resolve(&cwd)
        });
        let wait_on = wait.is_some_and(|s| s.enabled);
        // Issue #1621: read only for a step that is supervised; with the
        // overflow list unset it reads nothing more.
        let overflow = || {
            let cwd = std::env::current_dir().unwrap_or_else(|_| "/".into());
            HarnessOverflow::read(&cwd, claude_args)
        };
        let inherited = std::env::var_os(PROFILE_ENV).filter(|v| !v.is_empty());
        let Some(inherited) = inherited else {
            // A recipe step is supervised with the wait off too: only the
            // supervisor reads the limit that turns it away.
            let Some(settings) = wait else {
                return Ok(None);
            };
            // 6. Docker and auto modes cannot be supervised.
            if unsupported_mode(docker, docker_env_active(), auto).is_some() {
                limit_wait::not_supervised(wait);
                return Ok(None);
            }
            // The error can quote the profile root: only a fixed reason.
            let store = ProfileStore::from_env()
                .map_err(|_| {
                    if settings.enabled {
                        eprintln!("amplihack: usage-limit wait: profile store unavailable");
                    }
                })
                .ok();
            let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
            let default = store
                .as_ref()
                .and_then(|s| default_profile(s, home.as_deref().map(Path::new)));
            return limit_wait::supervise_unprofiled(
                settings,
                store.as_ref(),
                default.as_ref(),
                parsed,
                claude_args,
                settings.enabled.then(overflow).flatten(),
            );
        };
        let Some(inherited) = inherited.to_str().map(str::to_string) else {
            return Ok(None);
        };
        // Never where a profile cannot be applied (the check
        // `launch_profile_dir` makes); that launch is refused instead.
        if unsupported_mode(docker, docker_env_active(), auto).is_some() {
            return Ok(None);
        }
        let store = match ProfileStore::from_env() {
            Ok(store) => store,
            Err(e) => {
                // The launch reports a bad root itself; say why it is unsupervised.
                if auto_switch::env_forces_on() || wait_on {
                    eprintln!("warning: cannot supervise this step ({e}); running it once");
                }
                limit_wait::not_supervised(wait);
                return Ok(None);
            }
        };
        let Ok(name) = ProfileName::parse(&inherited) else {
            return Ok(None); // the normal launch reports the bad value
        };
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty());
        let watch = Watch::new(
            Some(&store),
            Some(&name),
            None,
            home.as_deref().map(Path::new),
        );
        // A profile step's takeover check needs auto-switch: `rerun::run`.
        // The rotator never changes an inherited profile's login, so no
        // login-change wait applies to it either (issue #2731).
        let waiter = Waiter::new(wait, watch, parsed, Box::new(|| false)).with_tail(claude_args);
        auto_switch::rerun::supervise(&store, name, waiter, overflow)
    }
}

/// The profile a launch with no `--profile` and no inherited profile applies
/// from the `.default` pointer, resolved as `launch_profile_dir` does it.
/// Recipe launches skip the pointer. Prints nothing; the launch itself
/// reports any problem.
///
/// Issue #3733: a pointer the rotator wrote for an in-use credit login is
/// skipped here in every launch, interactive or recipe. It lasts until the
/// rotator's next move, so a wait that watched it would stick to a default
/// that is only temporary (#3406); the wait watches `~/.claude` instead.
#[cfg(unix)]
fn default_profile(
    store: &super::store::ProfileStore,
    home: Option<&std::path::Path>,
) -> Option<super::name::ProfileName> {
    default_profile_with(store, home, super::uses_default_launch_profile())
}

/// [`default_profile`] with `uses_default` (false in a recipe run) passed in,
/// so tests do not depend on the caller's environment.
#[cfg(unix)]
pub(super) fn default_profile_with(
    store: &super::store::ProfileStore,
    home: Option<&std::path::Path>,
    uses_default: bool,
) -> Option<super::name::ProfileName> {
    if !uses_default || super::rotate::credit_pointer::rotator_pointed(store.root()).is_some() {
        return None;
    }
    let (name, _) = super::resolve_launch_profile(store, None, None).ok()??;
    let live = super::default_live::could_be_live(store, &name)
        && super::default_live::detect(store, home)
            .0
            .is_some_and(|l| l.name == name);
    (!live).then_some(name)
}
