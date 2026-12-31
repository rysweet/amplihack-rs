# Binary Resolution Reference

During `amplihack install`, the CLI must locate the `amplihack-hooks` binary before it can write hook command strings to `~/.claude/settings.json`. This page documents the resolution sequence used by `find_hooks_binary()`.

## Resolution Order

`find_hooks_binary()` tries each location in order and returns the first match:

```
Step 1: AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH env var
Step 2: Sibling of the running amplihack executable
Step 3: PATH lookup (which amplihack-hooks)
Step 4: ~/.local/bin/amplihack-hooks
Step 5: ~/.cargo/bin/amplihack-hooks
```

If no step succeeds, the installer fails with an error that says how to provide the binary.

## Step Details

### Step 1: Environment Variable Override

If `AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH` is set, its value is used when the path exists. When the path does not exist, resolution stops with an error and no later step is tried.

```sh
# Override for testing
AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH=/tmp/fake-hooks amplihack install
```

This step exists primarily for integration tests, which create a temporary stub binary and set the variable to point to it.

### Step 2: Sibling of Current Executable

Looks for `amplihack-hooks` in the same directory as the running `amplihack` binary. This covers the common case of running both binaries from a `cargo build --release` output directory:

```
target/release/
├── amplihack        ← running this
└── amplihack-hooks  ← found here at Step 2
```

### Step 3: PATH Lookup

`find_binary("amplihack-hooks")` walks `$PATH` entries in order and returns the first match. This step runs before `~/.local/bin` because `amplihack uninstall` removes only the `~/.local/bin` copies, so binaries placed in system-wide locations (e.g. `/usr/local/bin`) by a tarball install survive uninstall and must be found on reinstall.

This step also covers the tarball-to-`/usr/local/bin` install pattern where both `amplihack` and `amplihack-hooks` are placed into the same system directory. In that case Step 2 (sibling-of-exe) resolves the binary when running from that directory, but Step 3 provides a reliable fallback when the shell's `PATH` is used instead.

### Step 4: ~/.local/bin

The standard user-local binary directory on Linux systems. This is where `deploy_binaries()` places the binaries after a successful install, so Step 4 covers the "amplihack is already installed, re-running install" case.

### Step 5: ~/.cargo/bin

Where Cargo installs binaries via `cargo install`. Covers the case where a user ran `cargo install --path bins/amplihack-hooks` manually.

## Error Output

If resolution fails, the installer prints:

```
error: amplihack-hooks binary not found. Install it with:
  cargo install --git https://github.com/rysweet/amplihack-rs amplihack-hooks
  or set AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH to its location.
```

## Using in Tests

The install scenarios set `AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH` to a stub executable:

```yaml
# tests/parity/scenarios/tier2-install.yaml
env:
  AMPLIHACK_AMPLIHACK_HOOKS_BINARY_PATH: "${SANDBOX_ROOT}/bin/amplihack-hooks"
```

Unit tests in `crates/amplihack-cli/src/commands/install/tests/binary_tests.rs` follow the same pattern and use `home_env_lock()` for serialization when multiple tests manipulate the `HOME`-relative paths.

## See Also

- [amplihack install reference](./install-command.md) — full install command and environment variables
- [First-time install how-to](../howto/first-install.md) — step-by-step install guide
