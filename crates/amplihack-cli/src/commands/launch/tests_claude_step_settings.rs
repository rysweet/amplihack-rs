//! Issues #3641 and #3643: the launcher passes a step's prompt-cache
//! lifetime and compact skill listing to Claude Code only, and only when the
//! operator switch is on.
//!
//! Each test runs the real launch path against a stub `claude` that records
//! its argv, its environment and the contents of every `--settings` file
//! while it runs (the launch's scoped file is removed when the launch ends).
//! The launcher's stderr notices are read from the relay file a foreground
//! recipe run prints to stderr.

use super::claude_step_settings::{
    CLAUDE_PROMPT_CACHE_TTL_ENV, PROMPT_CACHE_TTL_ENV, SKILL_LISTING_ENV, SWITCH_ENV,
};
use super::hook_settings::{SKILL_LISTING_BUDGET_FRACTION_KEY, SKILL_LISTING_MAX_DESC_CHARS_KEY};
use super::*;
use crate::commands::profile::limit_wait::{RECIPE_LOG_ENV, RECIPE_LOG_RELAY_ENV};
use amplihack_utils::root_sandbox::SkipPermissionsEnv;
use serde_json::Value;
use std::collections::BTreeMap;
use std::os::unix::fs::PermissionsExt;

/// Keys that differ between two launches whatever the step settings are.
const PER_LAUNCH_KEYS: &[&str] = &[
    // A fresh session id for every launch that does not inherit one.
    "AMPLIHACK_SESSION_ID",
    // A fresh nonce for every launch.
    "AMPLIHACK_SESSION_NONCE",
    // A fresh step id for every agent launch inside a recipe run.
    "AMPLIHACK_GUIDANCE_STEP_ID",
];

/// The stub records into `$HOME/record`, which the test reads and clears
/// after each launch.
const STUB: &str = r#"#!/bin/sh
if [ "$1" = --version ]; then printf '2.1.319\n'; exit 0; fi
out="$HOME/record"
mkdir -p "$out"
: > "$out/argv"
for arg in "$@"; do printf '%s\n' "$arg" >> "$out/argv"; done
env > "$out/env"
n=0
prev=
for arg in "$@"; do
  if [ "$prev" = --settings ]; then
    n=$((n + 1))
    cat "$arg" > "$out/settings-$n"
  fi
  prev=$arg
done
"#;

/// What one launch of the stub saw.
struct Record {
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    settings: Vec<Value>,
    /// The launcher's stderr notices for this launch.
    notices: String,
}

impl Record {
    fn settings_flags(&self) -> usize {
        self.argv.iter().filter(|arg| *arg == "--settings").count()
    }

    fn has_skill_listing_key(&self) -> bool {
        self.settings.iter().any(|file| {
            file.get(SKILL_LISTING_BUDGET_FRACTION_KEY).is_some()
                || file.get(SKILL_LISTING_MAX_DESC_CHARS_KEY).is_some()
        })
    }

    /// The environment without `left_out` and the per-launch keys.
    fn env_without(&self, left_out: &[&str]) -> BTreeMap<String, String> {
        self.env
            .iter()
            .filter(|(key, _)| !left_out.contains(&key.as_str()))
            .filter(|(key, _)| !PER_LAUNCH_KEYS.contains(&key.as_str()))
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect()
    }
}

/// A sealed launch: `HOME`, the amplihack home and the cwd are a temp dir,
/// `claude` is the stub, a stub `amplihack-hooks` gives the launch a hooks
/// target, launch notices go to a relay file in the temp dir, and every
/// variable that would change the outcome is unset.
struct StubLaunch {
    home: tempfile::TempDir,
    _env: crate::test_support::EnvGuard,
    _home: crate::test_support::HomeGuard,
    _cwd: crate::test_support::CwdGuard,
}

impl StubLaunch {
    /// `claude_name` is the file name of the executable `claude` resolves to.
    fn new(claude_name: &str) -> Self {
        let home = tempfile::tempdir().unwrap();
        let bin = home.path().join("bin");
        std::fs::create_dir(&bin).unwrap();
        let claude = bin.join(claude_name);
        let hooks = bin.join("amplihack-hooks");
        for (path, text) in [(&claude, STUB), (&hooks, "#!/bin/sh\nexit 0\n")] {
            crate::test_support::write_executable(path, text);
        }
        let amplihack_home = home.path().join(".amplihack");
        std::fs::create_dir(&amplihack_home).unwrap();
        std::fs::set_permissions(&amplihack_home, std::fs::Permissions::from_mode(0o700)).unwrap();

        let path = format!("{}:/usr/bin:/bin", bin.display());
        let claude_text = claude.to_string_lossy().into_owned();
        let hooks_text = hooks.to_string_lossy().into_owned();
        let home_text = amplihack_home.to_string_lossy().into_owned();
        let notices_text = home.path().join("notices").to_string_lossy().into_owned();
        let mut env = crate::test_support::EnvGuard::set([
            ("PATH", path.as_str()),
            ("AMPLIHACK_CLAUDE_BINARY_PATH", claude_text.as_str()),
            ("AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH", hooks_text.as_str()),
            ("AMPLIHACK_HOME", home_text.as_str()),
            ("AMPLIHACK_SKIP_AUTO_INSTALL", "1"),
            ("AMPLIHACK_NONINTERACTIVE", "1"),
            (RECIPE_LOG_RELAY_ENV, notices_text.as_str()),
        ]);
        for name in [
            SWITCH_ENV,
            PROMPT_CACHE_TTL_ENV,
            SKILL_LISTING_ENV,
            CLAUDE_PROMPT_CACHE_TTL_ENV,
            // The goal-turn mark of #3642 shares the switch: with it on, the
            // launcher removes an inherited mark from the child, so a test
            // run inside a goal turn would see one launch differ.
            super::claude_run_prompt::MARK_ENV,
            super::claude_run_prompt::DIR_ENV,
            super::hook_settings::EXTRA_HOOKS_FILE_ENV,
            "CLAUDE_CODE_SAFE_MODE",
            "CLAUDE_CODE_BUBBLEWRAP",
            "IS_SANDBOX",
            "AMPLIHACK_USE_DOCKER",
            "AMPLIHACK_PROMPT_DELIVERY",
            RECIPE_LOG_ENV,
            amplihack_utils::litellm_proxy::ENDPOINT_ENV,
            amplihack_utils::litellm_proxy::API_KEY_ENV,
            amplihack_utils::litellm_proxy::MODEL_ENV,
        ] {
            env.clear(name);
        }
        let home_guard = crate::test_support::HomeGuard::set(home.path());
        let cwd = crate::test_support::CwdGuard::set(home.path()).unwrap();
        Self {
            home,
            _env: env,
            _home: home_guard,
            _cwd: cwd,
        }
    }

    /// Launches `amplihack claude` with `vars` set for this launch only, and
    /// returns what the stub saw.
    fn launch(&self, vars: &[(&str, &str)]) -> Record {
        let mut env = crate::test_support::EnvGuard::capture(&[]);
        for (name, value) in vars {
            env.assign(name, value);
        }
        run_launch_with(
            "claude",
            "claude",
            false,
            false,
            false,
            false,
            true,
            false,
            true,
            None,
            Vec::new(),
            amplihack_utils::launch_target::OverrideOrigin::User,
            None,
            || SkipPermissionsEnv::NotRoot,
        )
        .expect("the stub claude launches and exits 0");
        drop(env);
        self.take_record()
    }

    fn take_record(&self) -> Record {
        let dir = self.home.path().join("record");
        let read = |name: &str| std::fs::read_to_string(dir.join(name)).expect("the stub ran");
        let argv = read("argv").lines().map(str::to_string).collect();
        let env = read("env")
            .lines()
            .filter_map(|line| line.split_once('='))
            .map(|(key, value)| (key.to_string(), value.to_string()))
            .collect();
        let settings = (1..)
            .map_while(|n| std::fs::read(dir.join(format!("settings-{n}"))).ok())
            .map(|bytes| serde_json::from_slice(&bytes).expect("a settings file is JSON"))
            .collect();
        std::fs::remove_dir_all(&dir).unwrap();
        let notices_file = self.home.path().join("notices");
        let notices = std::fs::read_to_string(&notices_file).unwrap_or_default();
        let _ = std::fs::remove_file(&notices_file);
        Record {
            argv,
            env,
            settings,
            notices,
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::test_support::home_env_lock()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Test 1: with the switch on, a Claude Code launch gets each accepted value.
/// A value the launcher does not accept is reported by name and counts as
/// unset, the child still starts, and the other variable still applies.
#[test]
fn switch_on_passes_both_settings_to_claude_code() {
    let _guard = lock();
    let launch = StubLaunch::new("claude");
    for ttl in ["1h", "5m"] {
        let record = launch.launch(&[
            (SWITCH_ENV, "1"),
            (PROMPT_CACHE_TTL_ENV, ttl),
            (SKILL_LISTING_ENV, "compact"),
        ]);
        assert_eq!(
            record
                .env
                .get(CLAUDE_PROMPT_CACHE_TTL_ENV)
                .map(String::as_str),
            Some(ttl)
        );
        assert!(!record.env.contains_key(PROMPT_CACHE_TTL_ENV), "{ttl}");
        assert!(!record.env.contains_key(SKILL_LISTING_ENV), "{ttl}");
        assert_eq!(record.settings_flags(), 1, "{:?}", record.argv);
        let file = &record.settings[0];
        assert_eq!(
            file[SKILL_LISTING_BUDGET_FRACTION_KEY],
            serde_json::json!(0.0005)
        );
        assert_eq!(
            file[SKILL_LISTING_MAX_DESC_CHARS_KEY],
            serde_json::json!(120)
        );
        assert!(
            file["hooks"]
                .as_object()
                .is_some_and(|hooks| !hooks.is_empty()),
            "{file}"
        );
        assert!(!record.notices.contains(PROMPT_CACHE_TTL_ENV), "{ttl}");
        assert!(!record.notices.contains(SKILL_LISTING_ENV), "{ttl}");
    }

    let bad_ttl = launch.launch(&[
        (SWITCH_ENV, "1"),
        (PROMPT_CACHE_TTL_ENV, "10m"),
        (SKILL_LISTING_ENV, "compact"),
    ]);
    assert!(!bad_ttl.env.contains_key(CLAUDE_PROMPT_CACHE_TTL_ENV));
    assert!(!bad_ttl.env.contains_key(PROMPT_CACHE_TTL_ENV));
    assert!(!bad_ttl.env.contains_key(SKILL_LISTING_ENV));
    assert!(bad_ttl.has_skill_listing_key(), "{:?}", bad_ttl.settings);
    assert!(
        bad_ttl.notices.contains(PROMPT_CACHE_TTL_ENV),
        "{}",
        bad_ttl.notices
    );

    let bad_listing = launch.launch(&[
        (SWITCH_ENV, "1"),
        (PROMPT_CACHE_TTL_ENV, "1h"),
        (SKILL_LISTING_ENV, "full"),
    ]);
    assert_eq!(
        bad_listing
            .env
            .get(CLAUDE_PROMPT_CACHE_TTL_ENV)
            .map(String::as_str),
        Some("1h")
    );
    assert!(!bad_listing.env.contains_key(SKILL_LISTING_ENV));
    assert!(!bad_listing.has_skill_listing_key());
    assert!(
        bad_listing.notices.contains(SKILL_LISTING_ENV),
        "{}",
        bad_listing.notices
    );
}

/// Test 2: with the switch unset, the inputs change nothing. A switch value
/// the launcher does not accept is reported by name and counts as off.
#[test]
fn switch_off_leaves_the_launch_as_it_is() {
    let _guard = lock();
    let launch = StubLaunch::new("claude");
    let with_inputs =
        launch.launch(&[(PROMPT_CACHE_TTL_ENV, "1h"), (SKILL_LISTING_ENV, "compact")]);
    let without = launch.launch(&[]);
    let bad_switch = launch.launch(&[
        (SWITCH_ENV, "yes"),
        (PROMPT_CACHE_TTL_ENV, "1h"),
        (SKILL_LISTING_ENV, "compact"),
    ]);

    assert_eq!(with_inputs.argv, without.argv);
    let inputs = [PROMPT_CACHE_TTL_ENV, SKILL_LISTING_ENV];
    assert_eq!(
        with_inputs.env_without(&inputs),
        without.env_without(&inputs)
    );
    assert_eq!(
        with_inputs
            .env
            .get(PROMPT_CACHE_TTL_ENV)
            .map(String::as_str),
        Some("1h")
    );
    assert_eq!(
        with_inputs.env.get(SKILL_LISTING_ENV).map(String::as_str),
        Some("compact")
    );
    for record in [&with_inputs, &without, &bad_switch] {
        assert!(!record.env.contains_key(CLAUDE_PROMPT_CACHE_TTL_ENV));
        assert!(!record.has_skill_listing_key());
    }

    assert_eq!(bad_switch.argv, with_inputs.argv);
    assert_eq!(
        bad_switch.env_without(&[SWITCH_ENV]),
        with_inputs.env_without(&[])
    );
    assert!(!with_inputs.notices.contains(SWITCH_ENV));
    assert!(
        bad_switch.notices.contains(SWITCH_ENV),
        "{}",
        bad_switch.notices
    );
}

/// Test 3: `claude` resolving to a RustyClawd binary is another program. It
/// has both inputs removed and receives nothing.
#[test]
fn another_program_receives_nothing() {
    let _guard = lock();
    let launch = StubLaunch::new("rustyclawd");
    let record = launch.launch(&[
        (SWITCH_ENV, "1"),
        (PROMPT_CACHE_TTL_ENV, "1h"),
        (SKILL_LISTING_ENV, "compact"),
    ]);
    assert!(!record.env.contains_key(CLAUDE_PROMPT_CACHE_TTL_ENV));
    assert!(!record.env.contains_key(PROMPT_CACHE_TTL_ENV));
    assert!(!record.env.contains_key(SKILL_LISTING_ENV));
    assert!(!record.has_skill_listing_key());
}

/// Test 4: with neither input set, turning the switch on changes nothing.
#[test]
fn neither_input_set_leaves_the_launch_unchanged() {
    let _guard = lock();
    let launch = StubLaunch::new("claude");
    let on = launch.launch(&[(SWITCH_ENV, "1")]);
    let off = launch.launch(&[]);
    assert_eq!(on.argv, off.argv);
    assert_eq!(
        on.env_without(&[SWITCH_ENV]),
        off.env_without(&[SWITCH_ENV])
    );
}
