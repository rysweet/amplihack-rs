# Reference: Copilot CLI Installation Implementation

Technical reference for maintainers of the Copilot CLI installation system,
which lives in `crates/amplihack-cli/src/bootstrap.rs`.

## Binary contract

amplihack launches the `copilot` CLI from the `@github/copilot` npm package.

## Node.js Runtime Prerequisite

Before launching Copilot, the Rust CLI ensures a compatible Node.js runtime is
available. `check_node_minimum_version()` probes the system and returns one of:

- `Ok(())`: system node is >= 24, proceed normally
- `Err(NotFound)`: `node` binary is absent from PATH
- `Err(InsufficientVersion)`: node exists but version < 24
- `Err(VersionUndetectable)`: node exists but version output is unparseable

Any `Err` variant in the Copilot launch path triggers
`ensure_node_for_copilot()`, which downloads an official Node.js binary
distribution to `~/.amplihack/runtimes/` and prepends its `bin/` directory to
`PATH`. Extraction uses atomic staging (`.extracting` temp directory, then
rename) to prevent broken partial installs. Before retrying, the bootstrap
clears any leftover `.extracting` directory. In non-interactive mode the launch
bootstrap is skipped, so nothing is downloaded. `amplihack install` reports the
same errors as warnings and does not download Node.js during install.

See [Node.js Runtime Auto-Install](../concepts/node-runtime-auto-install.md)
for full details and [`NodeVersionError` Reference](../reference/node-version-error.md)
for the error enum API.

## Two-Phase Installation

The installation has two phases to work around an npm 9.x bug where
platform-mismatched optional dependencies cause npm to hang indefinitely
during the reify phase.

### Architecture

```
┌──────────────────────────────────────────────────────────────┐
│ ensure_tool_available("copilot")                             │
│                                                              │
│ 1. launch_target::resolve("copilot")                         │
│    └─ launch_target::decide_install() → use or install       │
│                                                              │
│ 2. install_tool("copilot")                                   │
│    └─ npm_package_for_install("copilot") → "@github/copilot"│
│    └─ install_npm_package("copilot", "@github/copilot")     │
│                                                              │
│ 3. install_npm_package()                                     │
│    ├─ Phase 1: npm install --omit=optional                   │
│    │   (base package without platform-specific deps)         │
│    │   (retried once, after cleanup, on failure)             │
│    └─ Phase 2: npm install @github/copilot-{os}-{arch}       │
│        (platform-specific native binary only)                │
│        └─ Failure is non-fatal (JS fallback exists)          │
└──────────────────────────────────────────────────────────────┘
```

### Phase 1: Base Package (`--omit=optional`)

```bash
npm install -g --prefix ~/.npm-global --omit=optional @github/copilot --ignore-scripts
```

The `--omit=optional` flag tells npm to skip all optional dependencies.
This avoids the npm 9.x reify hang caused by attempting to download
platform-mismatched native binaries (e.g., `@github/copilot-darwin-arm64`
on Linux).

### Phase 2: Platform-Specific Binary

```bash
# copilot_platform_package() picks the package from
# std::env::consts::OS and std::env::consts::ARCH
npm install -g --prefix ~/.npm-global --omit=optional @github/copilot-linux-x64 --ignore-scripts
```

After the base package is installed, `install_npm_package()` installs only
the native binary package for the current platform. If this fails, a warning
is logged but installation continues: the `@github/copilot` package includes
a JavaScript fallback that may work without the native binary on sufficiently
recent Node.js versions (verify against the actual package requirements).

### Platform Detection (`copilot_platform_package()`)

| `std::env::consts::OS` | `std::env::consts::ARCH` | Package                        |
|------------------------|-------------------------|--------------------------------|
| `linux`                | `x86_64`                | `@github/copilot-linux-x64`   |
| `linux`                | `aarch64`               | `@github/copilot-linux-arm64` |
| `macos`                | `aarch64`               | `@github/copilot-darwin-arm64` |
| `macos`                | `x86_64`                | `@github/copilot-darwin-x64`  |
| `windows`              | `x86_64`                | `@github/copilot-win32-x64`   |
| `windows`              | `aarch64`               | `@github/copilot-win32-arm64` |
| Other                  | Other                   | `None` (skip phase 2)          |

### Error Messages

Installation errors include structured output with:
- Package name and failure reason
- Copy-pasteable manual fix commands
- Cleanup steps for stale npm state

See [Actionable npm Installation Error Messages](../features/npm-install-error-messages.md)
for the complete error message catalog.

### Why `--omit=optional` Instead of `--os`/`--cpu`?

The npm `--os` and `--cpu` flags are documented as platform override hints, but
npm 9.x ignores them during optional dependency resolution, so do not use them.
`--omit=optional` is used because:

1. It completely skips optional dependency resolution (no reify hang)
2. It is supported in npm 8.x+
3. The platform binary is installed separately as a targeted, single-package
   install that never triggers the multi-platform reify bug
4. Failure of the platform binary install is non-fatal (JS fallback exists)

## See Also

- [Node.js Runtime Auto-Install](../concepts/node-runtime-auto-install.md): automatic Node.js provisioning
- [`NodeVersionError` Reference](../reference/node-version-error.md): error enum API
