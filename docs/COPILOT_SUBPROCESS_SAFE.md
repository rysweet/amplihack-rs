# `amplihack copilot` — Subprocess-Safe Defaults

**Scope:** `crates/amplihack-cli` — `Copilot` subcommand only (Codex / Amplifier subcommands unchanged)

## Overview

`amplihack copilot` detects headless invocations and sets permission and
reflection defaults so unattended callers can work without answering prompts.

## What "Subprocess-Safe Context" Means

A `Copilot` invocation is treated as **subprocess-safe** if **any** of the
following are true:

| Signal | Detection |
| --- | --- |
| Explicit user opt-in | `--subprocess-safe` flag passed |
| Non-interactive marker | `AMPLIHACK_NONINTERACTIVE=1` is set |
| Headless I/O | Any of `stdin` / `stdout` / `stderr` is **not** a TTY |

`AMPLIHACK_AGENT_BINARY` selects a CLI. It says nothing about whether someone
is at the terminal and does **not** enable subprocess-safe mode.
`AMPLIHACK_NONINTERACTIVE=1` for the runner, and every step runs with piped stdio.

Detection happens once at dispatch time. The resolved value is propagated to
all downstream code (including the docker launcher) so behavior is consistent
end-to-end.

> **Distinct from `is_noninteractive()`:** Subprocess-safe detection examines
> all three standard streams (plus the explicit flag), while the older
> `is_noninteractive()` helper only examined `stdin`. Callers of
> `is_noninteractive()` keep their existing semantics; subprocess-safe is a
> separate, stricter signal scoped to the Copilot subcommand.

## Behavior

When subprocess-safe context is active, `amplihack copilot` automatically:

1. **Injects `--allow-all-tools`** into the underlying `copilot` CLI argv.
2. **Injects `--allow-all-paths`** into the underlying `copilot` CLI argv.
3. **Defaults `--no-reflection` to ON** (suppresses reflection on a delegated
   session — a subprocess delegate has no value in running reflection on its
   own work).

When subprocess-safe context is **not** active (interactive TTY, no flag,
no `AMPLIHACK_NONINTERACTIVE=1`), none of these granular flags are injected. The
default `--allow-all` injection still applies. See
[Layering with `--allow-all`](#layering-with---allow-all) below.

### Argv injection order

Injected flags are **prepended** before any user-supplied trailing args, so
duplicates passed by the caller take precedence (typical CLI semantics).

### Duplicate suppression

The injection is idempotent. If the user already passed any of the following,
no duplicate is added:

- `--allow-all-tools` → suppresses injection of `--allow-all-tools`
- `--allow-all-paths` → suppresses injection of `--allow-all-paths`
- `--allow-all` (broader) → suppresses injection of **both** granular flags

### Reflection precedence

`--reflection` (new opt-in) and `--no-reflection` are mutually exclusive
(enforced by clap `conflicts_with`). The effective decision uses this
precedence:

1. **`--reflection` passed** → reflection ON (overrides everything, including
   subprocess-safe).
2. **`--no-reflection` passed** → reflection OFF.
3. **Subprocess-safe context active (and no explicit reflection flag)** →
   reflection OFF (default flip).
4. **Otherwise** → reflection ON (preexisting default).

## Usage

### Headless / CI invocation (auto-detected)

```bash
# stdout/stderr piped — auto-detected as subprocess-safe
amplihack copilot -p "Fix the failing test in src/auth.rs" 2>&1 | tee log.txt
```

No flags required. The `copilot` CLI receives `--allow-all-tools` and
`--allow-all-paths` automatically; reflection is suppressed.

### Delegated agent invocation (env-detected)

```bash
# Caller marks this as a delegated, non-interactive subprocess
AMPLIHACK_NONINTERACTIVE=1 amplihack copilot -p "Implement the design spec at docs/SPEC.md"
```

Subprocess-safe defaults activate even on a TTY (for example inside a detached
tmux session), because `AMPLIHACK_NONINTERACTIVE=1` says no one is there to
answer a prompt. Setting `AMPLIHACK_AGENT_BINARY` alone does not do this.

### Explicit opt-in (interactive shell)

```bash
# Force subprocess-safe defaults even at an interactive TTY
amplihack copilot --subprocess-safe -p "Refactor this module"
```

Useful when scripting against `amplihack copilot` from an interactive shell
and you want the headless defaults applied unconditionally.

### Opt back into reflection while subprocess-safe

```bash
# Subprocess-safe is auto-active (CI), but you want reflection ON anyway
amplihack copilot --reflection -p "Long-running investigation task"
```

The `--reflection` flag is the only way to re-enable reflection in a
subprocess-safe context. It overrides both the auto-detected default flip and
any propagated `--no-reflection`.

### Interactive shell, no overrides

```bash
# At a real terminal, no env vars set — subprocess-safe NOT active
amplihack copilot -p "Help me explore this codebase"
```

By default, the launcher injects `--allow-all` without the granular flags.
Reflection is on.

## Configuration Reference

### Flags on `amplihack copilot`

| Flag | Type | Default | Description |
| --- | --- | --- | --- |
| `--subprocess-safe` | bool | `false` | Force subprocess-safe defaults (even on TTY). Implies `--allow-all-tools`, `--allow-all-paths`, and `--no-reflection`. |
| `--reflection` | bool | `false` | Force reflection ON. Conflicts with `--no-reflection`. Overrides subprocess-safe default. |
| `--no-reflection` | bool | `false` | Force reflection OFF. Conflicts with `--reflection`. |


### Environment Variables

| Variable | Effect |
| --- | --- |
| `AMPLIHACK_NONINTERACTIVE` | If `=1` → triggers subprocess-safe context. `amplihack recipe run` sets it for every step. |
| `AMPLIHACK_AGENT_BINARY` | **No effect** on subprocess-safe. It selects the agent CLI only; see [Active Agent Binary](./reference/active-agent-binary.md). |
| `AMPLIHACK_COPILOT_NO_ALLOW_ALL` | Set to `1` to suppress both blanket and granular permission grants. See [layering](#layering-with---allow-all). |
| `RUST_LOG=debug` | Emits a `tracing::debug!` line documenting the resolved subprocess-safe + reflection decision and which signals fired. |

### Inspecting the decision

Run with `RUST_LOG=debug` to see the audit log:

```bash
RUST_LOG=amplihack_cli::commands::copilot=debug amplihack copilot --subprocess-safe -p "test"
# DEBUG copilot dispatch decision explicit_subprocess_safe=true
#   env_amplihack_noninteractive=false any_stream_non_tty=false
#   subprocess_safe_resolved=true explicit_reflection=false
#   explicit_no_reflection=false no_reflection_effective=true
```

> **Note:** The field names above are the ones the dispatcher logs. The
> contract is that the resolved decision and all three input signals are
> observable at `debug` level — string layout may evolve.

## Layering with `--allow-all`

The launcher injects `--allow-all` by default. Command deny rules apply even
when you opt out of automatic permission grants.

When subprocess-safe is also active, the resulting `copilot` argv contains
**both** the blanket `--allow-all` and the granular `--allow-all-tools` /
`--allow-all-paths`. This is intentional, defense-in-depth, and accepted by
the `copilot` CLI without conflict. The granular flags satisfy the literal
contract of subprocess-safe (so callers can audit argv for the specific
tokens) without disturbing the broader `--allow-all` default.

| Context | `--allow-all` | `--allow-all-tools` | `--allow-all-paths` |
| --- | :---: | :---: | :---: |
| Interactive TTY (no flag, no env) | ✅ | ❌ | ❌ |
| Subprocess-safe active | ✅ | ✅ | ✅ |
| Subprocess-safe + `AMPLIHACK_COPILOT_NO_ALLOW_ALL=1` | ❌ (opt-out) | ❌ (opt-out) | ❌ (opt-out) |
| User passed `--allow-all` themselves | ✅ (user) | ❌ (suppressed by superset) | ❌ (suppressed by superset) |

## Docker Mode

`--subprocess-safe` is propagated through `build_docker_launcher_args`.
Resolution happens at the outer amplihack-cli layer **before** docker dispatch,
so the resolved decision (including any auto-detection result) is carried
into the container. No additional configuration is needed inside the docker
image.

```bash
# Auto-detection fires on the host; flag is propagated into the container
AMPLIHACK_NONINTERACTIVE=1 amplihack copilot --docker -p "Run the tests"
```

## Examples

### CI script that delegates to `amplihack copilot`

```yaml
# .github/workflows/agent.yml
- name: Run amplihack copilot agent
  env:
    AMPLIHACK_NONINTERACTIVE: "1"   # Mark as delegated (a runner's stdio is not a TTY either)
    GITHUB_TOKEN: ${{ secrets.GITHUB_TOKEN }}
  run: |
    amplihack copilot -p "Fix the issue described in $ISSUE_BODY"
    # No --allow-all-tools / --allow-all-paths needed — auto-injected.
    # No --no-reflection needed — auto-defaulted.
```

### Delegating from Rust

```rust
let status = std::process::Command::new("amplihack")
    .args(["copilot", "-p", &task])
    .env("AMPLIHACK_NONINTERACTIVE", "1") // mark as delegated
    .status()?;
```

> Callers that pass granular flags explicitly can rely on duplicate suppression.

### Recipe-runner subprocess agent

```bash
AMPLIHACK_AGENT_BINARY=copilot amplihack recipe run my-workflow
# Every agent step launches `amplihack copilot ...`. recipe run sets
# AMPLIHACK_NONINTERACTIVE=1 for the runner and the steps' stdio is piped,
# so subprocess-safe defaults activate automatically.
```

## Migration Guide

### For recipes and CI scripts

If your code currently appends `--allow-all-tools`, `--allow-all-paths`, or
`--no-reflection` to `amplihack copilot` invocations as a workaround:

1. **Set `AMPLIHACK_NONINTERACTIVE=1`** before invoking, OR pass
   `--subprocess-safe` explicitly. (`AMPLIHACK_AGENT_BINARY` does not count;
   see below.)
2. **Remove the workaround flags** from your argv (they are now redundant —
   though keeping them is harmless thanks to duplicate suppression).
3. **Verify** with `RUST_LOG=debug` that `subprocess_safe_resolved=true` and
   the granular flags appear in the launched `copilot` argv.

### For callers that set `AMPLIHACK_AGENT_BINARY`

A delegate that is started at a terminal (for example in a detached tmux
session) with only `AMPLIHACK_AGENT_BINARY` set runs with interactive defaults:
reflection on, launcher staging, and the power-steering prompt. Add
`AMPLIHACK_NONINTERACTIVE=1` or pass `--subprocess-safe`. Callers with piped
stdio, and every `amplihack recipe run` step, are unaffected.

### For users who want the flags in interactive shells

Pass `--subprocess-safe` (or set `AMPLIHACK_NONINTERACTIVE=1` / use a non-TTY
shell wrapper).

## Out of Scope

This feature does **not**:

- Modify the Codex or Amplifier subcommands.
- Change the separate `--allow-all` injection in auto mode.
  which already injects `--allow-all` separately. Documented as a follow-up.
- Introduce any new sandbox / permission models — it composes existing
  `copilot` CLI flags.
- Add telemetry beyond a single `tracing::debug!` decision audit at the
  dispatch boundary.

## Security Considerations

- **Permission scope.** The blanket `--allow-all` default covers tools, paths
  and URLs. Subprocess-safe mode makes the tool and path grants explicit.
- **`AMPLIHACK_COPILOT_NO_ALLOW_ALL=1` opt-out is honored across the board.**
  The hardened-operator opt-out suppresses the broader `--allow-all`
  **and** the granular `--allow-all-tools` / `--allow-all-paths`. An
  operator who has explicitly disabled amplihack auto-permissioning of
  copilot keeps that posture even when subprocess-safe auto-detects.
  (See [layering](#layering-with---allow-all) above.)
- **Trust model unchanged.** Anyone who can set `AMPLIHACK_NONINTERACTIVE` or
  redirect stdio already controls process startup; subprocess-safe inherits
  that trust posture, never escalates it.
- **Reflection defaults off** to prevent recursion when amplihack invokes itself.
- **No `unsafe` blocks; no `unwrap()` on env reads; no runtime-derived argv
  tokens.** The injected flag tokens are compile-time `&'static str` literals.

### Migration note: reflection in piped / CI contexts

If you previously relied on amplihack `copilot` running its post-session
reflection pass in a non-TTY context (CI logs, piped stdout, `tee`, `nohup`,
…), be aware that reflection now defaults **off** when subprocess-safe
auto-detects. To restore the prior behavior, pass `--reflection` explicitly:

```bash
amplihack copilot --reflection -p "build the thing" 2>&1 | tee out.log
```

## See Also

- [`COPILOT_CLI.md`](COPILOT_CLI.md) — Full Copilot integration overview
- [`AUTOMODE_SAFETY.md`](AUTOMODE_SAFETY.md) — Automode safety guide
