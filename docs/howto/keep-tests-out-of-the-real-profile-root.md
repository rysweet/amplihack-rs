---
title: Keep Tests out of the Real Profile Root
type: howto
---

# Keep Tests out of the Real Profile Root

`amplihack install` refreshes the hooks in every profile's `settings.json`
under the profile root. A test install with a temp `HOME` that inherits a real
`AMPLIHACK_CLAUDE_PROFILE_ROOT` would rewrite every real profile so that its
hooks point at `/tmp/.tmpXXXX/home/.local/bin/amplihack-hooks`, a binary
deleted when the test ends.

This guide is for contributors who write tests. It describes the three
controls that keep a test run away from the real profile root, how to write
a test that exercises the refresh, and what to do when the guard fails.

## Contents

- [The three controls](#the-three-controls)
- [Write a test that starts the binary](#write-a-test-that-starts-the-binary)
- [Test the profile refresh in process](#test-the-profile-refresh-in-process)
- [Pass the profile variables to multitask launchers](#pass-the-profile-variables-to-multitask-launchers)
- [When the real-root guard fails](#when-the-real-root-guard-fails)
- [Limits](#limits)

## The three controls

| Control | Where | What it does |
|---------|-------|--------------|
| Refusal | `refresh_profile_settings` in `crates/amplihack-cli/src/commands/profile/settings_refresh.rs` | Refuses the refresh when the hooks binary is missing; when `HOME` is not the account's passwd home and the profile root is outside `HOME`, wherever the binary lies; and when the binary is under a temp directory, unless the profile root is under `HOME` and itself under a temp directory. See [the profile reference](../reference/profile-command.md#seeding). |
| Isolation | `tests/support/isolated_amplihack.rs` | `isolated(..)` clears the environment and also calls `.env_remove(PROFILE_ROOT_ENV)`, so no child inherits `AMPLIHACK_CLAUDE_PROFILE_ROOT`. |
| Guard | `crates/amplihack-cli/tests/issue_1699_real_root_guard.rs` | Hashes the real profiles' `settings.json` files and `.auto-switch.d/rotate/root` before `main` on Linux (when the guard test runs on other Unix systems) and again when the test process exits. It fails the run on a change that carries a mark of this run, and prints any other change as a warning. |

The refusal is the only one that protects users. It is enforced in
`refresh_profile_settings`, the single production entry point; `refresh_in`
is unchecked and is called directly only by unit tests.

`env_clear()` in `isolated(..)` remains the main isolation control. The
explicit `env_remove` is a second layer that still holds if a later change
adds the profile root to the list of variables `isolated(..)` keeps.
`crates/amplihack-cli/tests/issue_1699_isolated_profile_root.rs` checks it
in two ways. One test sets the variable and asserts that the built
`Command` gives the child no value for it; after `env_clear()` this only catches a kept list
that copies the variable. A source assertion checks that
`tests/support/isolated_amplihack.rs` calls `env_remove(PROFILE_ROOT_ENV)`
after the loop that copies the kept variables, so deleting that line fails
the test.

A test that calls `run_install` in process is outside both `isolated(..)`
and the library's `cfg!(test)` gate, so it must call
`child_remove_var("AMPLIHACK_CLAUDE_PROFILE_ROOT")` itself.
`in_process_installs_remove_the_profile_root` in the same file fails for any
file under `crates/amplihack-cli/tests` that calls `run_install` without
that line.

## Write a test that starts the binary

Start the binary through `isolated(..)` and give it a profile root inside
the temp `HOME`. A root outside a `HOME` that is not the account's home is
exactly the case the refusal blocks, wherever the hooks binary lies, so such
a test sees `Skipped` for every profile:

```rust
use crate::isolated_amplihack::{isolated, PROFILE_ROOT_ENV};

let tmp = tempfile::tempdir().unwrap();
let home = tmp.path().join("home");
let mut cmd = isolated(env!("CARGO_BIN_EXE_amplihack"));
cmd.env("HOME", &home)
    .env(PROFILE_ROOT_ENV, home.join("profiles"))
    .args(["install"]);
let out = cmd.output().unwrap();
assert!(out.status.success());
```

Set the profile root only to a path under the test's own temp directory.
Never copy the parent's value.

## Test the profile refresh in process

Choose the call by what the test checks:

| Test checks | Call |
|-------------|------|
| The refusal rule itself | `hook_path_refusal(hooks_bin, root, home, account_home, temp_bases)` with injected `account_home` and `temp_bases` |
| The JSON edit on a fixture | `refresh_in(&store, update)` (unchecked) |
| The whole install path | `refresh_profile_hooks` under `env_lock()`, with `HOME` and the root both in one temp directory |

`hook_path_refusal` and `refresh_in` take all their inputs as arguments and
are called directly; they need no environment variables. In production the
two injected values come from `amplihack_utils::secure_files::passwd_home()`
and `amplihack_utils::secure_files::temp_bases()`. The real-root guard calls
the same two functions to decide which roots are real, so the guard and the
refusal cannot use different rules. In-crate calls to
`refresh_profile_hooks` reach the refresh only when
`AMPLIHACK_TEST_PROFILE_REFRESH` is set, and the test must hold `env_lock()`
while it changes process variables.

For the whole install path, create a real executable hooks file at
`<home>/.local/bin/amplihack-hooks` and put the root at `<home>/profiles`.
`install_registers_this_builds_hooks_in_each_profile` in
`crates/amplihack-cli/src/commands/install/tests/profile_refresh_install.rs`
uses this layout.

## Pass the profile variables to multitask launchers

The multitask launchers write `export` lines for
`AMPLIHACK_CLAUDE_PROFILE` and `AMPLIHACK_CLAUDE_PROFILE_ROOT` into
`run.sh`. A test that calls `write_recipe_launcher` or
`write_classic_launcher` reads both variables from the process, and fails
whenever another test has set the root to a value that is not valid UTF-8. Call the `_with` variants and pass the environment
instead:

```rust
use super::command_builder_tests::{keep, no_env};
use super::launcher::write_recipe_launcher_with;

write_recipe_launcher_with(&ws, "amplihack claude", no_env, keep).unwrap();
```

`no_env` pins no profile, so the auto-switch substitution and the real
profile store are never reached. To test the exports themselves, pass
`getter(&[(PROFILE_VAR, "work"), (ROOT_VAR, "/p")])` to
`recipe_run_script` or `classic_run_script`. `getter` is private to
`command_builder_tests.rs`, so write such tests in that file; only `no_env`
and `keep` are `pub(super)`. Do not widen `getter` to import it elsewhere.
Do not set the variables in the process for these tests. The two-argument
launchers are tested only by `issue_2014_launcher_env.rs`, under `with_env`.

See
[the multitask launcher environment race](../bugfixes/bugfix-2014-multitask-launcher-env-race.md)
for the seam and the regression tests.

## When the real-root guard fails

Live sessions, the rotator and `amplihack install` rewrite real profiles'
settings while tests run, so the guard judges each changed file by its content.

### Changes that fail the run

- a `settings.json` naming a path under this process's temp directory, the
  test binary's cargo target directory or `/var/tmp`, or naming the fixtures'
  `/opt/amplihack-test/` path;
- any change to `.auto-switch.d/rotate/root`;
- a removed or unreadable file;
- any `settings.json` change when the temp directory is `/`.

The guard prints those paths and a hint, and exits the test process with
status 1. This happens after libtest prints `test result: ok`, and no test is
named as the failure:

```text
issue_1699 real-root guard: real profile root changed during this test run:
  /home/user/.claude-profiles/work/settings.json
issue_1699 real-root guard: this fails for a settings file naming this run's temp or target directory or a test fixture path, a rotator pointer change, a removed or unreadable file, or any settings change when the temp directory is `/`; a rotator restart or `profile remove` during the run can cause the last three; re-run the tests before investigating
```

### Changes that only warn

Any other `settings.json` change names nothing of this run. So does a real
`amplihack install` from another session: every `amplihack-hooks` path in the
file is the installed binary of `$HOME` or the passwd home, replaced during the
run, and the file names nothing under a temp base. The guard prints the path
under a warning and does not fail the run:

```text
issue_1699 real-root guard: warning: changed by another process (it names nothing under /home/user/tmp or /home/user/amplihack-rs/target or /var/tmp and no test fixture path: hooks under another temp directory, a real install, or a live session or the rotator), not failing:
  /home/user/.claude-profiles/work/settings.json
```

### Find the cause of a failure

1. Check whether another process made the change, for example a rotator
   restart (it rewrites `<root>/.auto-switch.d/rotate/root`), `profile remove`,
   or another checkout's test run sharing a temp or target directory. If so,
   run the tests again, ideally with a `TMPDIR` of their own.
2. Otherwise a test wrote the file. List the tests that set `HOME` without
   `isolated(..)`:

   ```bash
   grep -rnE 'set_var\("HOME"|\.env\("HOME"' crates bins tests
   ```

   Each match must either go through `isolated(..)` or remove
   `AMPLIHACK_CLAUDE_PROFILE_ROOT` in the same scope.
3. Restore the profile's hooks by running your installed `amplihack install`
   from a normal shell. It rewrites amplihack's hook entries and keeps
   everything else.

The guard reads only `<root>/<profile>/settings.json` and
`<root>/.auto-switch.d/rotate/root`, for the resolved root,
`~/.claude-profiles` and `~/.amplihack/claude-profiles`. It never writes
under those roots, never reads `.credentials.json`, does not follow
symlinks, hashes at most 1 MiB per file and prints only paths. Roots under a
temp directory are skipped, so on CI, where no real root exists, it checks
nothing and passes.

## Limits

- When `TMPDIR` is unset or `/tmp`, a path under any process's `/tmp`
  directory fails the run. The `/var/tmp` mark and a shared cargo target
  directory are shared between runs in the same way.
- A test that writes settings naming none of the marks only warns. When
  another process later rewrites the same file, only the later content is
  judged.
- The guard takes its baseline in `.init_array` before `main` on Linux, and
  when the guard test runs on other Unix systems, so it does not see changes
  made before that point. It does not see changes made by other test
  binaries; libtest has no hook that runs before or after the whole suite.
- A `settings.json` that cannot be read both before and after the run is not
  compared. A change in readability is reported.
- On failure the guard calls `_exit(1)`, which skips later exit handlers. A
  leftover temp directory is possible.
- The throwaway-`HOME` refusal needs the account's passwd entry. Without
  one (some containers, and Windows), a scratch `HOME` that is not under a
  temp directory, with its hooks binary inside it, is not refused when the
  root is outside it. A scratch `HOME` under a temp directory still is.

## Related

- [`amplihack profile` reference](../reference/profile-command.md#seeding) - The profile refresh and its refusal
- [Keep Tests from Leaking Rotator Daemons](./keep-tests-from-leaking-rotator-daemons.md) - The other stops `isolated(..)` sets
- [Give Test Logins a Fake Account Identity](./give-test-logins-a-fake-account-identity.md) - Fake logins and a loopback identity endpoint for profile tests
- [AMPLIHACK_* environment variables](../reference/amplihack-env-vars.md) - `AMPLIHACK_CLAUDE_PROFILE_ROOT`
- [Developing amplihack](./develop-amplihack.md) - Build and test setup
- [Multitask launcher environment race](../bugfixes/bugfix-2014-multitask-launcher-env-race.md) - Why the multitask launcher tests pass the profile variables as arguments
