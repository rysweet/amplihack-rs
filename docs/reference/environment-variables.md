# Environment Variables — Reference

All environment variables read or written by `amplihack` during a launch (`amplihack claude`, `amplihack copilot`, `amplihack codex`, `amplihack amplifier`).

Several of these variables have a persistent equivalent in the [user config files](./user-config.md) (`amplihack config set ...`). A variable that is set always outranks the config files. For every `AMPLIHACK_*` name in the code, classified as user preference, internal or test-only, see the [AMPLIHACK_* Environment Variable Audit](./amplihack-env-vars.md).

## Contents

- [Variables set by amplihack](#variables-set-by-amplihack)
  - [AMPLIHACK_AGENT_BINARY](#amplihack_agent_binary)
  - [AMPLIHACK_ASSET_RESOLVER](#amplihack_asset_resolver)
  - [AMPLIHACK_HOME](#amplihack_home)
  - [AMPLIHACK_GRAPH_DB_PATH](#amplihack_graph_db_path)
  - [AMPLIHACK_KUZU_DB_PATH](#amplihack_kuzu_db_path-backward-compatible-alias)
  - [AMPLIHACK_NONINTERACTIVE](#amplihack_noninteractive)
  - [AMPLIHACK_SESSION_ID](#amplihack_session_id)
  - [AMPLIHACK_DEPTH](#amplihack_depth)
  - [AMPLIHACK_RUST_RUNTIME](#amplihack_rust_runtime)
  - [AMPLIHACK_VERSION](#amplihack_version)
  - [AMPLIHACK_RELEASE_VERSION](#amplihack_release_version)
  - [NODE_OPTIONS](#node_options)
- [Variables injected by recipe executor](#variables-injected-by-recipe-executor)
  - [AMPLIHACK_STEP_TIMEOUT](#amplihack_step_timeout)
  - [AMPLIHACK_NONINTERACTIVE (recipe runner subprocess)](#amplihack_noninteractive-recipe-runner-subprocess)
  - [AMPLIHACK_RECIPE_RUN_ID](#amplihack_recipe_run_id)
  - [AMPLIHACK_RUNTIME_ROOT](#amplihack_runtime_root)
  - [AMPLIHACK_RESULT_SINK](#amplihack_result_sink)
  - [CLAUDECODE (recipe runner subprocess)](#claudecode-recipe-runner-subprocess)
  - [AMPLIHACK_RECIPE_HEARTBEAT_INTERVAL_SECONDS](#amplihack_recipe_heartbeat_interval_seconds)
  - [AMPLIHACK_RECIPE_SNIPPET_LINES](#amplihack_recipe_snippet_lines)
  - [AMPLIHACK_RECIPE_SNIPPET_BYTES](#amplihack_recipe_snippet_bytes)
  - [AMPLIHACK_RECIPE_LOG](#amplihack_recipe_log)
  - [AMPLIHACK_RECIPE_LOG_JSONL](#amplihack_recipe_log_jsonl)
  - [AMPLIHACK_RUN_GUIDANCE_DIRS](#amplihack_run_guidance_dirs)
  - [AMPLIHACK_GUIDANCE_STEP_ID](#amplihack_guidance_step_id)
  - [AMPLIHACK_RECIPE_TRANSIENT_MAX_ATTEMPTS](#amplihack_recipe_transient_max_attempts)
  - [AMPLIHACK_RECIPE_TRANSIENT_BUDGET_SECS](#amplihack_recipe_transient_budget_secs)
  - [NONINTERACTIVE](#noninteractive)
  - [DEBIAN_FRONTEND](#debian_frontend)
  - [CI (recipe context)](#ci-recipe-context)
  - [Context-derived recipe variables](#context-derived-recipe-variables)
  - [AMPLIHACK_CONTEXT_ENV_BUDGET_BYTES](#amplihack_context_env_budget_bytes)
- [Variables read by amplihack](#variables-read-by-amplihack)
  - [AMPLIHACK_HOOK_TEXT](#amplihack_hook_text)
  - [AMPLIHACK_ROUTING_TEXT](#amplihack_routing_text)
  - [AMPLIHACK_PROMPT_PREFERENCES](#amplihack_prompt_preferences)
  - [AMPLIHACK_CLAUDE_STEP_SETTINGS](#amplihack_claude_step_settings)
  - [AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL](#amplihack_claude_prompt_cache_ttl)
  - [AMPLIHACK_CLAUDE_SKILL_LISTING](#amplihack_claude_skill_listing)
  - [AMPLIHACK_CLAUDE_RUN_PROMPT](#amplihack_claude_run_prompt)
  - [AMPLIHACK_RUN_PROMPT_DIR](#amplihack_run_prompt_dir)
  - [AMPLIHACK_MEMORY_BACKEND](#amplihack_memory_backend)
  - [AMPLIHACK_CODEX_LOCAL_MODEL](#amplihack_codex_local_model)
  - [AMPLIHACK_USAGE_LIMIT_WAIT](#amplihack_usage_limit_wait)
  - [AMPLIHACK_OVERFLOW_HARNESSES](#amplihack_overflow_harnesses)
  - [AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS](#amplihack_usage_limit_max_wait_secs)
  - [AMPLIHACK_GOVERNOR](#amplihack_governor)
  - [AMPLIHACK_GOVERNOR_WAIT](#amplihack_governor_wait)
  - [AMPLIHACK_GOVERNOR_CLASS](#amplihack_governor_class)
  - [AMPLIHACK_GOVERNOR_MANIFEST](#amplihack_governor_manifest)
  - [AMPLIHACK_WORKSTREAM](#amplihack_workstream)
  - [HOME](#home)
  - [AMPLIHACK_DEFAULT_MODEL](#amplihack_default_model)
  - [AMPLIHACK_ENABLE_BLARIFY](#amplihack_enable_blarify)
  - [AMPLIHACK_BLARIFY_MODE](#amplihack_blarify_mode)
  - [AMPLIHACK_NO_UPDATE_CHECK](#amplihack_no_update_check)
  - [AMPLIHACK_PARITY_TEST](#amplihack_parity_test)
  - [AMPLIHACK_FORCE_RECIPE_RUNNER_DOWNGRADE](#amplihack_force_recipe_runner_downgrade)
  - [AMPLIHACK_SKIP_AUTO_INSTALL](#amplihack_skip_auto_install)
  - [AMPLIHACK_SKIP_MMDC](#amplihack_skip_mmdc)
  - [AMPLIHACK_TEST_FAKE_LATEST_VERSION](#amplihack_test_fake_latest_version)
  - [RECIPE_RUNNER_ANCESTRY_REPO](#recipe_runner_ancestry_repo)
  - [External LiteLLM gateway variables](#external-litellm-gateway-variables)
  - [AMPLIHACK_TOPIC_NAME](#amplihack_topic_name)
  - [AMPLIHACK_PROJECT_ID](#amplihack_project_id)
  - [CI](#ci)
  - [UV_TOOL_BIN_DIR](#uv_tool_bin_dir)
  - [IS_SANDBOX](#is_sandbox)
- [Signal channel variables](#signal-channel-variables)
  - [AMPLIHACK_SIGNAL_REUSE_ROLLING_GROUP](#amplihack_signal_reuse_rolling_group)
  - [AMPLIHACK_SIGNAL_ROLLING_GROUP_ID](#amplihack_signal_rolling_group_id)

---

## Variables set by amplihack

These variables are injected into every child process launched by `amplihack`. They are not inherited from the parent shell; they are built fresh on each invocation.

---

### AMPLIHACK_AGENT_BINARY

**Type:** string
**Allowed values:** `claude` | `copilot` | `codex` | `amplifier` (case-insensitive, exact match after trim)
**Default:** `copilot`
**Set by:** `EnvBuilder::with_launched_agent_binary()` (a launcher, tagged `session:<cli>`) and `EnvBuilder::with_resolved_agent_binary()` (`recipe run`, tagged by where its answer came from); `EnvBuilder` has no method that exports a bare name
**Read by:** `amplihack_utils::agent_binary::resolve()` (precedence step 1)
**Config key:** [`agent.binary`](./user-config.md#agentbinary) (precedence step 3)

Identifies which CLI binary the current session should use when spawning new AI sessions. As of the workflow runtime-isolation contract, this variable is an explicit override and read-through cache, not the only routing source. The shared resolver consults:

1. `AMPLIHACK_AGENT_BINARY` env var (explicit override; CI/testing/back-compat), unless tagged `AMPLIHACK_AGENT_BINARY_SOURCE=default:<same binary>`, `session:<same binary>`, `tmux_server:<marker>` or `user_config:<same binary>`. It wins over a session marker naming a different CLI, and `amplihack recipe run` / `amplihack agent-binary` print one stderr line naming the marker it overrode.
2. A session marker exported by the hosting CLI (`CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_ENTRYPOINT`, `COPILOT_CLI`, ...). A value tagged `session:<binary>` is one more marker, of the CLI it names, ranked after that CLI's own markers. Inside tmux, a marker the tmux server's global environment also holds may be the server's copy of whatever started the server; it ranks at step 4 instead, and `recipe run` says so.
3. `agent.binary` from the [user config file](./user-config.md#agentbinary) (`~/.amplihack/config.toml` only), labelled `user_config`; without one, an inherited value tagged `user_config:<same binary>`. It ranks above everything a tmux server supplied, so a server started from another CLI cannot override your configured choice.
4. What a tmux server supplied: a value tagged `tmux_server:<marker>`, then a session marker the server holds.
5. `<repo>/.claude/runtime/launcher_context.json` `launcher` field (persisted, possibly by another session)
6. Built-in default: **`copilot`**

`amplihack recipe run` resolves once at entry and exports the result to the
recipe runner. Only a result from layer 1 is exported untagged, as an
instruction. A result from layer 3 (`agent.binary`) is exported with
`AMPLIHACK_AGENT_BINARY_SOURCE=user_config:<binary>`. A result from the built-in default is exported with
`AMPLIHACK_AGENT_BINARY_SOURCE=default:<binary>`, and one from a session
marker or a launcher context with `AMPLIHACK_AGENT_BINARY_SOURCE=session:<binary>`;
see
[Active Agent Binary](./active-agent-binary.md#resolving-once-for-a-whole-recipe-run).
A command started with `tmux new-session` does not see the caller's session
markers: tmux gives it the server's global environment, which holds the
markers of whatever started the server. `setsid` and `nohup` keep the
caller's environment, so they need no hand-off.
`$(amplihack agent-binary --shell)` prints an inline `env` prefix that removes
every session marker and sets both variables (#1525). It also removes
`AMPLIHACK_PARENT_RECIPE_PID`, `AMPLIHACK_PARENT_RECIPE_STARTTIME` and
`AMPLIHACK_AUTODRIVE_STATE_DIR` (#1976), and `AMPLIHACK_RUN_GUIDANCE_DIRS`
(#2535): a tmux server first started from a
recipe step keeps the step's values, and a run in a later session would watch
a parent that has gone and stop at once with exit `75`. It belongs inside the
double-quoted tmux command; in single quotes it expands in the new session and
reads the server's markers. An answer read from a marker the tmux server holds
is tagged `AMPLIHACK_AGENT_BINARY_SOURCE=tmux_server:<marker variable>`. That
tag is not a guess: the value is honoured, and the run receiving it names the
marker on stderr. An answer read from a launcher context crosses with an empty
tag, as an explicit value: only `agent-binary`'s own stderr, on the caller's
terminal, names the file, and the receiving run's log does not. See
[Handing the binary to a detached launch](./active-agent-binary.md#handing-the-binary-to-a-detached-launch).

The launcher continues to write this variable to subprocess environments so that external consumers (notably `rysweet/amplihack-recipe-runner`) that have not yet migrated to the file-based resolver continue to work. New code inside `amplihack-rs` should call `amplihack_utils::agent_binary::resolve(&cwd)` instead of reading the env var directly.

#### Validation

Values are normalized (trim, lowercase) and matched against the allowlist `{claude, copilot, codex, amplifier}`. Values that contain `/`, `\`, `.`, `;`, null bytes, internal whitespace, control characters, or exceed 32 bytes are **rejected**. A rejected value is ignored, never coerced, and the next precedence source answers. The resolver logs no line of its own for it:

- If the launcher context or the default then answers, the resolver's generic fallback WARN covers it (`no usable AMPLIHACK_AGENT_BINARY (unset, rejected, or a parent's default guess) …`), hidden at the default tracing filter (`RUST_LOG=warn` shows it).
- If a session marker answers, the resolver logs only its DEBUG `agent binary resolved` line, which does not mention the variable.

Whichever layer answers, `amplihack agent-binary` and `amplihack recipe run` print a notice on stderr. It names the variable and what answered in its place, and lists the allowed names. You set a CLI and got a different one, and the notice says why, as in the examples below. Neither a log line nor the notice ever contains the rejected value.

Commands that launch one CLI by name, such as `amplihack copilot`, do not ask the resolver. They set the variable to the CLI they launch, for their children, tagged `AMPLIHACK_AGENT_BINARY_SOURCE=session:<cli>`, and remove every other CLI's session markers from the child. The tag matters because a tmux server copies the environment of whatever starts it: untagged, the launcher's value outranked every session marker, so a Claude Code session in a pane of a server started from a Copilot session ran its recipe steps under copilot. See [Active Agent Binary](./active-agent-binary.md#what-amplihack-exports-is-tagged).

```sh
# Start a Copilot session (the new default)
amplihack copilot

# Inside hooks, recipe steps, sub-agents:
echo $AMPLIHACK_AGENT_BINARY $AMPLIHACK_AGENT_BINARY_SOURCE
# copilot session:copilot

# Explicit override (CI, testing, manual selection)
AMPLIHACK_AGENT_BINARY=claude amplihack recipe run smart-orchestrator -c task_description="..."

# An invalid value is ignored and the next layer answers. Here, with no
# session marker and no launcher context, that is the default, and the
# notice on stderr says why:
AMPLIHACK_AGENT_BINARY="../bin/evil" amplihack agent-binary
# amplihack: resolved the agent binary to 'copilot' (AMPLIHACK_AGENT_BINARY is set but is not one of agy, amplifier, claude, codex, copilot or gemini, and no agent session marker was found). Set AMPLIHACK_AGENT_BINARY to one of agy, amplifier, claude, codex, copilot or gemini to choose an agent CLI.
# copilot (default)

# The same value inside a Copilot CLI session: its session marker answers,
# and the notice names the marker:
COPILOT_CLI=1 AMPLIHACK_AGENT_BINARY="../bin/evil" amplihack agent-binary
# amplihack: resolved the agent binary to 'copilot' (AMPLIHACK_AGENT_BINARY is set but is not one of agy, amplifier, claude, codex, copilot or gemini; COPILOT_CLI, the copilot session marker in this environment, answered). Set AMPLIHACK_AGENT_BINARY to one of agy, amplifier, claude, codex, copilot or gemini to choose an agent CLI.
# copilot (session_marker)
```

#### Why the precedence order

- **Env var first** preserves the established escape hatch for CI/testing and lets external recipe-runner builds keep working unchanged. A value amplihack exported itself is not an instruction, and is skipped while its tag still describes it: a default-layer guess (`AMPLIHACK_AGENT_BINARY_SOURCE=default:<binary>`), or a description of a session (`session:<binary>`), which ranks with the session markers instead.
- **Session marker second** names the CLI actually hosting the process, so it outranks any file on disk (#1342), including your config: inside `amplihack claude` steps run under claude.
- **Configured `agent.binary` third** is a choice you made, so it outranks anything a tmux server handed down. A tmux server's environment holds the markers of whatever started it, which may be a different CLI. Your own `AMPLIHACK_AGENT_BINARY` still wins over the config, so one command can try a different CLI.
- **`.claude/runtime/launcher_context.json` fourth** is persisted, per-directory, last-writer-wins state that may describe a different session. It is consulted only while fresh and never in or above a world-writable or foreign-owned directory (#1335). A file in such a directory is not read, but `recipe run` and `agent-binary` name it when the answer was inferred.
- **`copilot` default last** matches the project's current preferred runtime and removes the prior implicit `claude` assumption.

**Why it exists:** Recipe runner, hooks, and sub-agents are agent-agnostic and must call back into whatever tool the user actually launched. See [Active Agent Binary](./active-agent-binary.md) for the full algorithm and [Agent Binary Routing](../concepts/agent-binary-routing.md) for the architectural rationale.

**Other implementations:** there is no Python implementation in this repository. The shell helper at `amplifier-bundle/skills/migrate/scripts/migrate.sh` (`detect_cli`) checks the env var (with its default-guess tag) and the session markers itself, then a parent-process-chain check, and asks `amplihack agent-binary` for the launcher context and the default (#1525). The Rust resolver is authoritative where they differ.

**Existing `claude` users:** a fresh `.claude/runtime/launcher_context.json` with `"launcher": "claude"` resolves to `claude` when no env override or session marker answers first.

**No effect on interactivity ([#1525](https://github.com/rysweet/amplihack-rs/issues/1525)):** the variable names an agent CLI and nothing else. It does not turn on `amplihack copilot`'s subprocess-safe defaults (reflection off, no launcher staging, no power-steering prompt, `--allow-all-tools --allow-all-paths`), and it does not skip the startup self-update prompt. Both used to treat any non-empty value as "a delegated subprocess", so anyone who exported it to choose a CLI had every interactive launch degraded. A delegated caller marks itself with `AMPLIHACK_NONINTERACTIVE=1` or `--subprocess-safe`; `amplihack recipe run` sets the former for every step, and the steps' stdio is piped as well. See [`COPILOT_SUBPROCESS_SAFE.md`](../COPILOT_SUBPROCESS_SAFE.md) and [Startup Self-Update Prompt — Subprocess-Safe Skip](../features/startup-update-prompt-subprocess-safe.md).

---

### AMPLIHACK_ASSET_RESOLVER

**Type:** path
**Example:** `/home/alice/.local/bin/amplihack-asset-resolver`
**Set by:** `EnvBuilder::with_asset_resolver()`

Absolute path to the native bundle-asset resolver. Child processes can execute
this binary with a single supported named asset or relative asset path argument,
for example:

```sh
"$AMPLIHACK_ASSET_RESOLVER" amplifier-bundle/recipes/smart-orchestrator.yaml
"$AMPLIHACK_ASSET_RESOLVER" hooks-dir
```

That returns the resolved absolute path on stdout and exits non-zero on invalid input or missing assets.
The standalone binary resolves assets through the same CLI resolver as
[`amplihack resolve-bundle-asset`](./resolve-bundle-asset-command.md).

The CLI library's Rust named-asset table is the shared source for the
standalone binary's usage/listing output and the runtime helper mappings, so
those consumers stay in sync with the command.

**Resolution order (first match wins):**

| Priority | Source |
|----------|--------|
| 1 | `AMPLIHACK_ASSET_RESOLVER` already set in environment |
| 2 | Sibling `amplihack-asset-resolver` next to the running `amplihack` executable |
| 3 | `PATH` lookup |
| 4 | `~/.local/bin/amplihack-asset-resolver` |
| 5 | `~/.cargo/bin/amplihack-asset-resolver` |

If no binary is found, the variable is omitted. Callers that require native resolution should treat absence as a hard setup problem rather than silently degrading.

**Why it exists:** Python's `resolve_bundle_asset.py` was a hidden runtime dependency for recipes and helper scripts. Exposing a dedicated Rust binary makes asset lookup explicit, testable, and reusable by child tools without embedding Python-specific paths.

---

### AMPLIHACK_HOME

**Type:** path
**Example:** `/home/alice/.amplihack`
**Set by:** `EnvBuilder::with_amplihack_home()`
**Config key:** [`paths.home`](./user-config.md#pathshome) (user file only)

The root directory where amplihack stores framework assets, hooks, runtime state, and helper scripts. Recipe runner uses this to locate `.claude/tools/amplihack/` and related subdirectories without requiring hardcoded paths.

**Resolution order (first match wins):**

| Priority | Source | Example result |
|----------|--------|----------------|
| 1 | `AMPLIHACK_HOME` already set in environment | value is passed through unchanged |
| 2 | `paths.home` in `~/.amplihack/config.toml` | `/opt/amplihack` |
| 3 | Bundle root (a directory with `amplifier-bundle/`) found by walking up from the working directory | `/home/alice/src/amplihack-rs` |
| 4 | `$HOME/.amplihack` | `/home/alice/.amplihack` |
| 5 | Directory containing the `amplihack` binary | `/usr/local/bin/../amplihack` |
| — | All above fail | variable is not set (silent degradation) |

```sh
# Override for a non-standard install location
export AMPLIHACK_HOME=/opt/amplihack
amplihack claude

# Verify the value a subprocess receives
AMPLIHACK_HOME=/opt/amplihack amplihack claude --print-env 2>&1 | grep AMPLIHACK_HOME
# AMPLIHACK_HOME=/opt/amplihack
```

**Security note:** The resolved path is validated to be absolute and must not contain `..` path components. Paths that fail validation are silently dropped; a warning is emitted to the trace log. A `paths.home` from the config must also still name an existing directory you own; otherwise it is skipped with a warning in the trace log and the next source answers.

**Hook state:** `amplihack-hooks` writes its session and project state under `$AMPLIHACK_HOME/runtime/` when the variable is an absolute path with no `..` component and is not a Git checkout (no `.git` directory, file or symlink at its root), and under `$HOME/.amplihack/runtime/` otherwise. The launch contract file (`private/system-prompt-append.md`) follows the same checkout rule. The hooks read the variable directly and do not apply the resolution order above. See [Hook State Root Reference](./hook-state-root.md).

**Install source:** `amplihack install` also tries `AMPLIHACK_HOME` as its first framework source. Plain `install` refuses it when its version differs from the binary's. The post-update install of `amplihack update` uses a same-version tree without network access, and fetches the release tag only when the version differs. Install always stages into `$HOME/.amplihack`, so this variable never moves the install. See [Framework source selection](./framework-source-selection.md).

**Python parity:** Corresponds to `AMPLIHACK_HOME` propagation in the Python launcher.

---

### AMPLIHACK_GRAPH_DB_PATH

**Type:** path
**Example:** `/work/repo/.amplihack/graph_db`
**Set by:** `EnvBuilder::with_project_graph_db()`
**Read by:** `commands::memory::resolve_memory_graph_db_path()`

Overrides the code-graph database path used by Rust memory operations in launched child
processes. `amplihack launch` and the Rust recipe runner set it to the
project-local `.amplihack/graph_db` so launched sessions, hooks, and native
code-graph features operate on the same live store.

If this variable is absent, `amplihack` sets it to the project-local
`.amplihack/graph_db` directory. The legacy `AMPLIHACK_KUZU_DB_PATH`
override is accepted as an alias and translated to `AMPLIHACK_GRAPH_DB_PATH`
in the child process environment.

```sh
# Effective child-process environment for a project rooted at /work/repo
AMPLIHACK_GRAPH_DB_PATH=/work/repo/.amplihack/graph_db amplihack claude
```

**Why it exists:** Launched sessions, hooks, and native code-graph features
must all operate on the same project-local DB. Setting this variable ensures
every subprocess resolves to the correct location without relying on
filesystem detection heuristics.

---

### AMPLIHACK_KUZU_DB_PATH (backward-compatible alias)

Legacy compatibility alias for `AMPLIHACK_GRAPH_DB_PATH`.

If `AMPLIHACK_GRAPH_DB_PATH` is unset, Rust still reads `AMPLIHACK_KUZU_DB_PATH`
and also exports it for older child-process consumers. When both are present,
`AMPLIHACK_GRAPH_DB_PATH` wins.

```sh
# Backward-compatible older configuration still works
AMPLIHACK_KUZU_DB_PATH=/work/repo/.amplihack/graph_db amplihack claude
```

The alias remains because the storage engine was originally named Kuzu (now
rebranded to LadybugDB), but new automation should prefer
`AMPLIHACK_GRAPH_DB_PATH` so the public surface stays backend-neutral.

---

### AMPLIHACK_NONINTERACTIVE

**Type:** flag
**Values:** `1` (non-interactive) — absence or any other value means interactive
**Read by:** `util::is_noninteractive()`
**Set by:** `EnvBuilder::set_if(is_noninteractive(), "AMPLIHACK_NONINTERACTIVE", "1")`

Signals that the process is running in a non-interactive environment. When set to `1`, `amplihack` skips all interactive prompts and framework bootstrap guidance, preventing hangs in CI pipelines, pipes, and sandboxed environments.

```sh
# Run without interactive prompts (e.g. in CI)
AMPLIHACK_NONINTERACTIVE=1 amplihack claude --print 'Fix the lint errors'

# Pipe use also triggers non-interactive mode automatically (no TTY on stdin)
echo 'Summarize this file' | amplihack claude --print -
```

**Detection logic:**

Non-interactive mode is active when **either** condition is true:

1. `AMPLIHACK_NONINTERACTIVE=1` is set in the environment
2. `stdin` is not a TTY (detected via `std::io::IsTerminal`)

Condition 2 covers pipe usage without requiring the caller to set the variable manually.

**Effect on bootstrap:** When non-interactive mode is detected, `prepare_launcher()` returns immediately without running `check_required_tools()` or `ensure_framework_installed()`. The assumption is that CI environments are pre-provisioned and that interactive guidance output would be noise.

**Effect on update check:** Non-interactive mode also suppresses the pre-launch npm update check. No `npm` subprocesses are spawned. This is equivalent to passing `--skip-update-check` on every invocation. See [Manage Tool Update Notifications](../howto/manage-tool-update-checks.md) for details.

**Effect on startup self-update prompt:** A non-empty `AMPLIHACK_NONINTERACTIVE` (any value, not only `"1"`) also skips the `amplihack` startup self-update prompt — the `Update now? [y/N] (5s timeout):` line is never printed and stdin is never read. A single skip-line `amplihack: skipping update check (subprocess-safe / no TTY)` is emitted to stderr. See [Startup Self-Update Prompt — Subprocess-Safe Skip](../features/startup-update-prompt-subprocess-safe.md).

**Propagation:** Once detected, `AMPLIHACK_NONINTERACTIVE=1` is written into the child process environment so that nested invocations (e.g. sub-agents spawned by hooks) also behave non-interactively.

**Cross-language contract:** Only the value `"1"` triggers non-interactive mode. The strings `"true"`, `"yes"`, `"on"`, and `"TRUE"` are **not** recognised — this matches the Python launcher's behaviour.

**Python parity:** Corresponds to `AMPLIHACK_NONINTERACTIVE` check in `amplihack/cli/launch.py` (Python PRs #3103, #3066).

---

### AMPLIHACK_SESSION_ID

**Type:** string
**Example:** `rs-1741872000-12345`
**Set by:** `EnvBuilder::with_amplihack_session_id()`

A correlation ID for the current session. Used in log output and by the nesting detector to identify recursive `amplihack` invocations. Reused unchanged if already set in the environment (i.e. a nested invocation inherits the session ID of its parent).

Format: `rs-<unix_seconds>-<pid>`

---

### AMPLIHACK_DEPTH

**Type:** integer string
**Default:** `1`
**Set by:** `EnvBuilder::with_amplihack_session_id()`

Nesting depth of the current invocation. The root invocation receives `1`. Nested sessions (amplihack launched from within a Claude Code hook) inherit the value from the environment unchanged; the Python launcher increments it, but the Rust launcher propagates it as-is to match Python's observed behaviour for initial launches.

---

### AMPLIHACK_RUST_RUNTIME

**Type:** flag
**Value:** always `1`
**Set by:** `EnvBuilder::with_amplihack_vars()`

Indicates the session was started by the Rust CLI rather than the Python launcher. Hooks and recipe scripts can use this to branch on runtime differences.

```sh
# In a hook script
if [ "$AMPLIHACK_RUST_RUNTIME" = "1" ]; then
  # Rust-specific code path
fi
```

---

### AMPLIHACK_VERSION

**Type:** semver string
**Example:** `0.3.1`
**Set by:** `EnvBuilder::with_amplihack_vars()`

The version of the `amplihack-cli` binary that launched the session. Release
builds use `AMPLIHACK_RELEASE_VERSION` when it was set at compile time; local
developer builds fall back to `CARGO_PKG_VERSION`.

---

### AMPLIHACK_RELEASE_VERSION

**Type:** semver string
**Example:** `0.9.78`
**Set by:** release build environment
**Read by:** Rust compile-time `option_env!("AMPLIHACK_RELEASE_VERSION")`

Build-time override for the version embedded in released binaries. The release
workflow sets this value while compiling so `amplihack --version`, doctor
output, plugin manifests, hook context loading, and the runtime
`AMPLIHACK_VERSION` child-process variable all report the release tag version.

A build may [fetch a release tag](./framework-source-selection.md#release-tag-fetch)
for its framework bundle only when this variable was set at build time and the
version has no `+` build metadata.

Local builds normally leave this unset and use `CARGO_PKG_VERSION`.

```sh
AMPLIHACK_RELEASE_VERSION=0.9.78 cargo build --release --locked --bin amplihack
./target/release/amplihack --version
```

---

### NODE_OPTIONS

**Type:** space-separated Node.js CLI flags
**Set by:** launcher startup via `memory_config.rs`, then propagated by `EnvBuilder::with_amplihack_vars()`

`amplihack` now computes a smart `--max-old-space-size=<mb>` value at top-level launcher startup based on detected system RAM, persists the consent choice as [`node.heap_consent`](./user-config.md#nodeheap_consent-and-nodemax_old_space_mb) in `~/.amplihack/config.toml`, and displays the active choice on launch. `node.max_old_space_mb` pins the limit instead of computing it from RAM. A consent saved by an older version in `~/.amplihack/config` is migrated on first read; see [Migration](./user-config.md#migration-from-amplihackconfig). The resolved value is then propagated through `EnvBuilder`.

When startup does not supply an explicit value, `EnvBuilder` still falls back to `--max-old-space-size=32768`, and if ambient `NODE_OPTIONS` already contains `--max-old-space-size=` it is preserved rather than duplicated.

---

## Variables injected by recipe executor

These variables are read, set, or removed by the recipe execution path
(`amplihack recipe run`) while launching `recipe-runner-rs` and running recipe
steps. Heartbeat, snippet, and JSONL log variables are optional user
configuration. See [Recipe Executor Environment](./recipe-executor-environment.md)
and [Recipe Runner Logging](./recipe-runner-logging.md) for full details.

---

### AMPLIHACK_STEP_TIMEOUT

**Type:** string (unsigned integer as text)
**Values:** `"0"` (disable timeouts) | `"600"` (override to 600 seconds) | any non-negative integer
**Set by:** `amplihack recipe run --step-timeout <SECONDS>`, or from [`recipe.step_timeout`](./user-config.md#recipestep_timeout) in the config files
**Config key:** `recipe.step_timeout`

A value exported to the recipe runner and every step it starts. It has no effect (issue #3869): the runner only records it, and when it is set `amplihack recipe run` prints one warning line at start. No step has a time limit: the runner is started with `--timeout-action report`, so a step's own YAML `timeout:` only prints one line when the step passes it. A subprocess may honour it; a usage-limit wait does not (below).

This variable is present in the child environment when the user passes `--step-timeout`, when it is already set in the caller's environment (passed on unchanged), or when `recipe.step_timeout` is configured, in that order of precedence. When none applies, the variable is not set.

```sh
# Passes 600 on; it limits nothing and prints one warning line
amplihack recipe run recipe.yaml --step-timeout 600
# Child process sees: AMPLIHACK_STEP_TIMEOUT=600

# Passes 0 on; it also prints the warning
amplihack recipe run recipe.yaml --step-timeout 0
# Child process sees: AMPLIHACK_STEP_TIMEOUT=0

# No value: no warning
amplihack recipe run recipe.yaml
# AMPLIHACK_STEP_TIMEOUT is NOT set in child environment
```

**Effect:** none ([#3869](https://github.com/rysweet/amplihack-rs/issues/3869)). The runner only records the value; no step and no run has a time limit, with or without it. To end a run, use `amplihack recipe stop` or a signal.

**Security note:** The value is always a `u64` rendered as a string. No shell metacharacters are possible. The CLI rejects non-numeric input at parse time via clap's type enforcement.

**Usage-limit wait:** a usage-limit wait does not read this variable. A Claude agent step that waits on a usage limit, for a reset, for another login with capacity, or for the login in `~/.claude` to change, waits on its own terms and then runs the step again, however long the step has already run ([#3037](https://github.com/rysweet/amplihack-rs/issues/3037)). It used to end its wait 60 seconds before this timeout and fail the step with `failed reason=step_timeout`, on the reading that the recipe runner kills a step at this timeout. That was the only place the variable ended anything. To stop a step waiting, send it a stop signal; to keep steps from waiting at all, set [AMPLIHACK_USAGE_LIMIT_WAIT](#amplihack_usage_limit_wait) to `0`. See [The step timeout does not cut a wait](./usage-limit-waits.md#the-step-timeout-does-not-cut-a-wait).

---

### AMPLIHACK_NONINTERACTIVE (recipe runner subprocess)

**Type:** flag
**Value:** `1`
**Set by:** `amplihack recipe run` centralized subprocess environment

The recipe runner launch writes `AMPLIHACK_NONINTERACTIVE=1` into the
`recipe-runner-rs` child environment. This is stronger than top-level launcher
propagation: the value is forced for recipe execution even when the parent
process is interactive and the parent environment does not contain
`AMPLIHACK_NONINTERACTIVE`.

This prevents nested recipe, hook, and agent subprocesses from asking for input
or showing interactive update prompts while an automated workflow is already in
progress.

```sh
# The recipe-runner child receives AMPLIHACK_NONINTERACTIVE=1.
env -u AMPLIHACK_NONINTERACTIVE \
  amplihack recipe run default-workflow \
  -c task_description="Update generated docs" \
  -c repo_path=.
```

---

### AMPLIHACK_RECIPE_RUN_ID

**Type:** UUID string
**Set by:** `amplihack recipe run` centralized subprocess environment
**Read by:** `recipe-runner-rs`, recipe steps, child tools, and log consumers

Stable correlation identity for one `amplihack recipe run` invocation. The CLI
generates this UUID before spawning `recipe-runner-rs`, injects it into the child
environment, writes it to early and final `amplihack.recipe.log_pointer` stderr
events, and includes it in final JSON/YAML results as `run_id` when a result can
be produced.

```sh
amplihack recipe run default-workflow \
  -c task_description="Fix flaky retry tests" \
  -c repo_path=. \
  --format json > result.json 2> progress.log

jq -r '.run_id' result.json
grep '^amplihack\.recipe\.log_pointer ' progress.log
```

Treat this variable as read-only. Do not set it manually for normal use; the
wrapper creates a fresh UUID for each invocation so concurrent runs do not share
an identity.

See [Recipe Run Correlation Reference](./recipe-run-correlation.md) for the
pointer event schema and final result fields.

---

### AMPLIHACK_RUNTIME_ROOT

**Type:** absolute path
**Set by:** `amplihack recipe run` runtime-root resolver when absent; preserved
when explicitly supplied by the caller
**Read by:** launchers, recipe steps, workflow provenance logging, publish
helpers, finalization helpers, and nested agents

Directory where workflow-generated runtime files are written. The runtime root
keeps generated launcher state, provenance, logs, metrics, reflection output,
locks, and child-agent runtime files outside the commit worktree. The top-level
workflow establishes this value once and child workflows inherit it unchanged.

Resolution order:

| Priority | Source |
| --- | --- |
| 1 | Existing `AMPLIHACK_RUNTIME_ROOT` value |
| 2 | `$XDG_RUNTIME_DIR/amplihack-runtime/<branch>` |
| 3 | `${TMPDIR:-/tmp}/amplihack-runtime-<uid>/<branch>` |

The resolver creates the root and these subdirectories. Folders that it chooses
(priorities 2 and 3) are mode 0700, and one that is a symlink or that another
user owns is refused. A folder given in `AMPLIHACK_RUNTIME_ROOT` is used as it
is given: missing folders are made and nothing that exists is changed.

```text
locks/
logs/
metrics/
provenance/
reflection/
```

```sh
# Override the runtime root for one recipe run.
AMPLIHACK_RUNTIME_ROOT=/var/tmp/amplihack-runtime/login-fix \
  amplihack recipe run default-workflow \
  -c task_description="Fix login flake" \
  -c repo_path=.
```

Use a private path outside the repository worktree. Do not point this variable
at `.claude/runtime`, `worktrees/`, `target/`, or another generated directory
inside the active task worktree.

See [Workflow Runtime Artifacts Reference](./workflow-runtime-artifacts.md) for
the full runtime-root, cleanup, and lifecycle preflight contract.

---

### AMPLIHACK_RESULT_SINK

**Type:** absolute path
**Set by:** the orchestration runner (`run_delivered_command`) when a caller opts
in via `RunOptions.result_sink`
**Read by:** the spawned agent / recipe step

Names the **clean result channel** file for a step. When present and non-empty,
the child should write its final semantic answer (free text — JSON not required)
to this path *in addition to* whatever it prints on stdout. After the child
exits, the runner reads this file **verbatim** into `ProcessResult.result`,
giving consumers the answer without scraping ANSI / tracing / banner noise out of
stdout.

Key behaviours:

- **Opt-in only.** Exported *only* when `RunOptions.result_sink` is `Some`.
  Absent ⇒ legacy stdout-only capture (`result == None`).
- **No stale inheritance.** When the caller does not opt in, the runner
  `env_remove`s any inherited `AMPLIHACK_RESULT_SINK` so an ancestor value can
  never silently redirect capture.
- **Runner-owned path.** The path is allocated by the runner under the run's
  runtime directory with owner-only permissions; it is never taken from
  untrusted recipe context.
- **Verbatim.** The runner performs no ANSI-strip, trim, newline-normalize, or
  JSON parse. Oversize or non-UTF-8 contents yield `result == None` (fallback to
  stdout).

```sh
# Child-side idiom: honour the channel when the runner provides it.
if [ -n "${AMPLIHACK_RESULT_SINK:-}" ]; then
  printf '%s' "$FINAL_ANSWER" > "$AMPLIHACK_RESULT_SINK"
fi
```

See the [Clean Result Channel Reference](./clean-result-channel.md) for the full
contract, API, verbatim guarantee, and migration example.

---

### CLAUDECODE (recipe runner subprocess)

**Type:** removed environment variable
**Removed by:** `amplihack recipe run` centralized subprocess environment

The recipe runner launch explicitly removes `CLAUDECODE` from the
`recipe-runner-rs` child environment. The variable is Claude-Code-specific
session state, not a portable amplihack routing signal. Leaving it set in a
nested recipe can make downstream agents believe they are running inside the
original Claude Code host even when the active launcher is Copilot, Codex, or
Amplifier.

Use `AMPLIHACK_AGENT_BINARY` for runtime routing. It is validated, propagated,
and documented as the active agent selector.

Do not unset `CLAUDECODE` before calling `amplihack recipe run`. Recipe run
reads it, with the other session markers, to decide which agent CLI every step
uses, and only then removes it from the runner's environment. Stripping it
first could leave no marker at all, and the steps then ran under the `copilot`
default from inside a Claude Code session (issue #1481).

```sh
# The parent value is ignored for the recipe-runner child.
CLAUDECODE=1 amplihack recipe run smart-orchestrator \
  -c task_description="Review the open PR" \
  -c repo_path=.
```

---

### AMPLIHACK_RECIPE_HEARTBEAT_INTERVAL_SECONDS

**Type:** string (unsigned integer as text)
**Values:** `"0"` (disable heartbeats) | `"60"` (default) | any non-negative integer
**Read by:** `recipe-runner-rs`

Controls how often long-running recipe, agent, subprocess, and nested-recipe
steps emit heartbeat lines to stderr. The interval is rate-limited per active
step. Short steps that complete before one interval do not emit heartbeats.

```sh
# Emit a heartbeat every 15 seconds while debugging a long-running agent step
AMPLIHACK_RECIPE_HEARTBEAT_INTERVAL_SECONDS=15 \
amplihack recipe run default-workflow \
  -c task_description="Debug hanging test generation"

# Disable heartbeat lines while preserving start/completion/failure progress
AMPLIHACK_RECIPE_HEARTBEAT_INTERVAL_SECONDS=0 \
amplihack recipe run default-workflow \
  -c task_description="Run with minimal progress"
```

Equivalent config key: `recipe.heartbeat_interval_seconds` in
`~/.amplihack/config`.

---

### AMPLIHACK_RECIPE_SNIPPET_LINES

**Type:** string (unsigned integer as text)
**Default:** `20`
**Read by:** `recipe-runner-rs`

Maximum number of recent lines retained per active child source and stream.
Older lines are dropped from the rolling buffer. This bound applies to snippets
printed in failure diagnostics, included in JSON results, and written to JSONL
logs.

```sh
AMPLIHACK_RECIPE_SNIPPET_LINES=60 \
amplihack recipe run default-workflow \
  -c task_description="Diagnose compiler failure" \
  --format json > result.json
```

Equivalent config key: `recipe.snippet_lines` in `~/.amplihack/config`.

---

### AMPLIHACK_RECIPE_SNIPPET_BYTES

**Type:** string (unsigned integer as text)
**Default:** `8192`
**Read by:** `recipe-runner-rs`

Maximum bytes retained per active child source and stream. This byte bound is
enforced together with `AMPLIHACK_RECIPE_SNIPPET_LINES`; whichever limit is hit
first controls truncation.

```sh
AMPLIHACK_RECIPE_SNIPPET_BYTES=32768 \
amplihack recipe run default-workflow \
  -c task_description="Diagnose noisy subprocess output" \
  --format json > result.json
```

Equivalent config key: `recipe.snippet_bytes` in `~/.amplihack/config`.

---

### AMPLIHACK_RECIPE_TRANSIENT_MAX_ATTEMPTS

**Type:** string (unsigned integer as text)
**Default:** `3`
**Read by:** `amplihack recipe run`

Total attempts — the first try plus retries — made when a recipe run fails with
an **unambiguously transient transport fault** (HTTP 529/503/502/500/429, a
reset connection, a socket timeout). Nothing else is retried: a failing test, a
missing binary, or a policy refusal is terminal on the first attempt.

Values above `10` are clamped to `10`; `1` disables the retry entirely. Unset,
empty, `0`, and unparsable values fall back to the default.

```sh
AMPLIHACK_RECIPE_TRANSIENT_MAX_ATTEMPTS=5 \
amplihack recipe run default-workflow \
  -c task_description="Long run over a flaky endpoint"
```

See [Transient Failure Retry](./transient-failure-retry.md) (issue #1267) for
the classification rules and the greppable markers each decision writes.

---

### AMPLIHACK_RECIPE_TRANSIENT_BUDGET_SECS

**Type:** string (unsigned integer as text, seconds)
**Default:** `300`
**Read by:** `amplihack recipe run`

Budget for the total time spent **waiting on backoff** across all
transient-transport retries in one recipe run. Backoff delays start at 10s and
double with equal jitter, clamped so a wait never overshoots the remaining
budget. Whichever bound is reached first — this one or
`AMPLIHACK_RECIPE_TRANSIENT_MAX_ATTEMPTS` — ends the retry with a terminal
error naming the class.

This is deliberately **not** wall-clock time since the run started. A 529
typically arrives hours into a long workstream; a budget measured from the
start would already be exhausted at the first failure, and no retry would ever
be attempted. Only the idle waiting is charged against this budget, so the
duration of the work itself is irrelevant to it.

```sh
AMPLIHACK_RECIPE_TRANSIENT_BUDGET_SECS=900 \
amplihack recipe run default-workflow \
  -c task_description="Tolerate a longer provider outage"
```

---

### AMPLIHACK_RECIPE_LOG

**Type:** absolute path
**Set by:** `amplihack recipe run --detach`, which exports its own log path
**Inherited by:** anything that run starts, including a foreground run or
sub-recipe nested inside it, whose steps then append to the enclosing run's
log; a nested run that is itself detached overwrites it with its own path
**Read by:** the usage-limit wait in each supervised agent step

Internal. It names a detached run's own log file, the one
`amplihack recipe run --detach` prints as `log:`. A step that waits out a
usage limit appends two lines to it, one when the wait starts and one when it
ends, so a waiting step is visible to anyone reading the run's log instead of
looking hung behind the runner's heartbeat:

```
amplihack.recipe.usage_limit_wait start reason=usage_limit account=work reset=2026-11-16 13:00:00 +00:00 until=2026-11-16 13:02:00 +00:00 bound=reset+margin limit=session ends_on=reset_or_room
amplihack.recipe.usage_limit_wait end reason=login changed
```

A login-change wait's `start` line reads `reason=spend_limit`, since an
organisation spend limit is the only limit that starts one; every other wait
reads `reason=usage_limit`.

Both lines arrive whole. The detached run copies the runner's output into
the same file a line at a time, holding an unterminated tail back until its
line is complete, so a wait line never lands inside a half-written `working
(Ns elapsed)` heartbeat and `grep amplihack.recipe.usage_limit_wait` over
the log returns whole lines.

A top-level foreground `amplihack recipe run` has no log file of its own and
never sets the variable, so it writes no such lines; its stderr is on the
terminal already.

Do not set it by hand. It is not read from `config.toml`, a recipe spec or a
step's declared environment, and a detached run overwrites any value it
inherits, so no detached run's steps can append into another detached run's
log. Unset, empty or relative, it is ignored: no line is written, no file
is created, and the step behaves exactly as it would without it.

An absolute path is opened with `O_CREAT`, so one naming a file that does
not exist yet **is created**, `0600`, and written to — set the variable by
hand at a path you did not mean and you get a stray file there. A path that
exists but is not a private regular file this user owns — a directory, a
symlink, a file owned by another user, one readable or writable by group or
other, or one with more than one link — is refused instead, and nothing is
written or changed.

This is not `AMPLIHACK_RECIPE_LOG_JSONL`, and nothing is ever written to the
file that names. The full rules are in
[The wait in the recipe log](profile-command.md#the-wait-in-the-recipe-log).

---

### AMPLIHACK_RECIPE_LOG_JSONL

**Type:** path
**Read by:** `recipe-runner-rs`

When set, writes structured JSONL recipe events to the specified file. Events
include the recipe `run_id`, step lifecycle transitions, heartbeats, output
snippets, and failure context. Human-readable progress still goes to stderr.

```sh
AMPLIHACK_RECIPE_LOG_JSONL=/tmp/default-workflow.jsonl \
amplihack recipe run default-workflow \
  -c task_description="Add retry budget metrics"

jq 'select(.type == "heartbeat")' /tmp/default-workflow.jsonl
```

Equivalent config key: `recipe.log_jsonl` in `~/.amplihack/config`.

---

### AMPLIHACK_GUIDANCE_STEP_ID

**Type:** string, `[A-Za-z0-9._-]`, at most 200 bytes
**Set by:** the agent launcher (`amplihack claude`, `codex`, `copilot`), on
its agent child only, when `AMPLIHACK_RUN_GUIDANCE_DIRS` is set and not empty
**Read by:** `amplihack recipe guidance deliver`, which the agent step's
PostToolUse and UserPromptSubmit hooks run

The id of the running agent step: the recipe run id, a `-`, and a random
suffix. Every launch gets a new id, and a value inherited from a parent step
is replaced, so a nested launch never takes guidance meant for its parent.
Outside a recipe run the launcher removes the variable. See
[Guidance for a running step](./recipe-cli-reference.md#guidance-for-a-running-step).

---

### AMPLIHACK_RUN_GUIDANCE_DIRS

**Type:** OS path list (`:`-separated on Linux and macOS)
**Set by:** `amplihack recipe run`, on its runner child only
**Read by:** the agent-step launcher (`amplihack claude`, `launch`,
`RustyClawd`, `copilot` and `codex` when started by a recipe step)

The guidance folders whose entries are added to the end of each agent step's
prompt, as written by
[`amplihack recipe guide`](./recipe-cli-reference.md#amplihack-recipe-guide).
`recipe run` builds the list from:

1. its own `<work root>/runs/<run folder name>/guidance`;
2. the pull request's auto-drive guidance folder, when the run's context has
   `pr_url`, or a numeric `pr_number` with a `repo_path` whose `origin`
   remote is on `github.com`;
3. the value it inherited, so a nested `recipe run` also reads the outer
   runs' guidance.

Duplicates are removed and the order is kept. The run's own folders come
first so that, in a deep nesting, the 16-folder limit below leaves out the
outermost runs' folders, never the innermost run's own. Entries are sorted by
time across all folders, so this order does not change the block. A folder
whose path contains `:` cannot be listed; it is left out with a warning and
the other folders are kept.

When the context names a pull request that cannot be resolved (a `pr_url`
that is not a GitHub pull request URL, a `pr_number` that is not a positive
whole number, a `repo_path` whose `origin` cannot be read or is not on
`github.com`, or no usable state folder), the run starts without the pull
request's folder and prints one line on stderr naming the field and the
cause, for example:

```text
amplihack: no pull request operator guidance for this run: cannot resolve pr_number: the origin remote of repo_path is not a github.com repository
```

For example, in a round of an auto-drive for pull request 2535, the value
is:

```text
/home/alice/.amplihack/work/runs/8c0e2a54-1f7d-4c56-9a39-2d1b6f0c7e15/guidance:/home/alice/.amplihack/state/auto-drive/https___github.com_rysweet_amplihack-rs_2535/guidance
```

When the variable is unset, as in an interactive launch, the launcher reads
no guidance and the prompt is unchanged. The launcher reads at most 16
folders. It skips, with a warning naming it, a folder whose path is not
absolute, whose last part is not `guidance`, or which (or whose parent) is a
symbolic link, is owned by another user, or can be written by its group or
by others. Across all folders it uses the newest entries, up to 256 entries
and 256 KiB of text.

These checks start at the state folder and do not cover the folders above
it. `AMPLIHACK_STATE_DIR` must not sit under a folder that other users can
write to.

`--detach`, `$(amplihack agent-binary --shell)` and the test isolation
helpers remove the variable, so a new top-level run never reads another
run's guidance.

Do not set this variable by hand. To add guidance, use `amplihack recipe guide`.

---

### NONINTERACTIVE

**Type:** string
**Value:** `1`
**Set by:** Recipe executor, `execute_shell_step()`

Signals to general-purpose tools that they should not attempt interactive prompts. Not specific to any one tool — serves as a generic non-interactive flag.

---

### DEBIAN_FRONTEND

**Type:** string
**Value:** `noninteractive`
**Set by:** Recipe executor, `execute_shell_step()`

Suppresses interactive prompts from `dpkg` and `apt`. Standard Debian/Ubuntu convention for headless package management.

---

### CI (recipe context)

**Type:** string
**Value:** `true`
**Set by:** Recipe executor, `execute_shell_step()`

Signals CI-like behavior to npm, yarn, pip, and other tools that check this variable before prompting. Note: this is set by the recipe executor for all recipe steps, independent of whether the top-level process is actually running in a CI system.

---

### Context-derived recipe variables

**Type:** string (one variable per recipe context key)
**Examples:** `TASK_DESCRIPTION`, `REPO_PATH`, `ISSUE_NUMBER`, `BRANCH_NAME`
**Set by:** `amplihack recipe run`, context environment export (lowest precedence)

Every recipe context variable is exported to the `recipe-runner-rs` subprocess —
and therefore to every shell and nested sub-recipe step — as an environment
variable whose name is the ASCII-uppercased context key. For example,
`task_description` becomes `TASK_DESCRIPTION` and `repo_path` becomes
`REPO_PATH`. Bash steps can read these directly, including under `set -u`.

```bash
amplihack recipe run env-aware-recipe \
  -c task_description="Add validation" \
  -c repo_path=.
# A bash step sees: TASK_DESCRIPTION=Add validation, REPO_PATH=.
```

The exact set of names depends entirely on the recipe context. Rules:

- Names must be valid shell identifiers (`^[A-Z_][A-Z0-9_]*$`); keys that do not
  qualify after uppercasing are skipped with a name-only `WARN`.
- Reserved and dangerous names are never exported — including `PATH`, `HOME`,
  `SHELL`, `IFS`, the `LD_*`/`DYLD_*` loader variables, `BASH_ENV`, `ENV`, `PS4`,
  `PROMPT_COMMAND`, `SHELLOPTS`, `BASHOPTS`, `PYTHONPATH`, `NODE_OPTIONS`,
  `PERL5OPT`, `RUBYOPT`, and any name beginning with `AMPLIHACK_`.
- Context export is applied at the lowest precedence, so it can never override
  the `AMPLIHACK_*` variables or `AMPLIHACK_RECIPE_RUN_ID` documented above.

See [Recipe Context Environment Export](./recipe-context-environment.md) for the
full contract, denylist, and security model.

---

### AMPLIHACK_CONTEXT_ENV_BUDGET_BYTES

**Type:** string (unsigned integer as text)
**Values:** any non-negative integer (`0` = essentials only) | unset (adaptive default)
**Read by:** `amplihack recipe run`, context environment export

Overrides the **aggregate byte budget** for mirroring recipe context into the
`recipe-runner-rs` environment. The context mirror is inherited by every bash
step, so an unbounded mirror could push the cumulative environment past the
kernel's `ARG_MAX` and make a late step fail with
`Argument list too long (os error 7)` (issue #1023). By default the budget is
**derived adaptively** at spawn time from `sysconf(_SC_ARG_MAX)` minus the
inherited environment and a reservation; this variable pins it explicitly.

- When **unset**, the budget is derived adaptively (recommended).
- When set to a valid `usize`, that exact byte budget is used and takes
  precedence over the derived value.
- `0` is valid and means "mirror only the essential keys"
  (`task_description`, `repo_path`, `existing_branch`, `should_*`).
- An invalid value (non-numeric, negative, overflowing) is **ignored** with a
  name-only `WARN reason=invalid_env_budget_override`, and the derived budget is
  used — the run is never aborted for a bad override.

Essential keys are always exported regardless of the budget. Non-essential keys
are filled smallest-first until the budget is exhausted; any key dropped from the
mirror is still delivered to the runner as a `--set` argument for
`{{placeholder}}` substitution.

```sh
# Pin the mirror budget to 256 KB
AMPLIHACK_CONTEXT_ENV_BUDGET_BYTES=262144 \
amplihack recipe run default-workflow \
  -c task_description="Large multi-file campaign"

# Mirror only essential keys (drop all non-essential mirroring)
AMPLIHACK_CONTEXT_ENV_BUDGET_BYTES=0 \
amplihack recipe run default-workflow \
  -c task_description="Minimal env footprint"
```

See [Recipe Context Environment Export → Aggregate environment budget](./recipe-context-environment.md#aggregate-environment-budget)
for the derivation, essential-key set, and smallest-first fill.

---

## Variables read by amplihack

### AMPLIHACK_HOOK_TEXT

Set exactly `none` to omit the text participating hooks add to model context.
Unset preserves existing behaviour silently. Every other explicit value,
including an empty value, preserves behaviour and produces an escaped
diagnostic on stderr from a participating hook.

Context hooks still run their bookkeeping. Stop approves without lock mode,
power steering or reflection. PreToolUse enforcement, StopFailure limit-resume,
other hooks, control fields and failure output remain unchanged. Claude,
Copilot and Codex launches report suppression on stderr. Child sessions inherit
the setting. See [Omit hook context text](../howto/omit-hook-context-text.md).

A local-model Codex launch sets `AMPLIHACK_HOOK_TEXT=none` for its child process.

---

### AMPLIHACK_ROUTING_TEXT

`on` or `off`; unset means the `text.routing` key, whose default is `on`.
With `off`, the routing reminder, the session-start workflow section and the
router lines of the launch contract are left out. The contract keeps its
rules on waiting and on stopping processes. Takes precedence over the key in
any file. An empty value counts as unset; any other value leaves `on` in
force with one escaped line on stderr. Child sessions inherit it. See
[Switch off the routing text and the repeated preferences table](../howto/switch-off-routing-and-preferences-text.md).

---

### AMPLIHACK_PROMPT_PREFERENCES

`on` or `off`; unset means the `text.prompt_preferences` key, whose default
is `on`. With `off`, the prompt-event hook leaves out the preferences table
and the learned-patterns line. Session-start preferences are unchanged, and a
recipe step never receives the table on a prompt event. Values are read as
for `AMPLIHACK_ROUTING_TEXT`. See
[Switch off the routing text and the repeated preferences table](../howto/switch-off-routing-and-preferences-text.md).

---

### AMPLIHACK_CLAUDE_STEP_SETTINGS

The operator switch for the two Claude step settings below and for the
`AMPLIHACK_CLAUDE_RUN_PROMPT` mark. `1` turns it on. `0`, an empty value or
no variable leaves it off, which is the default. Values are matched exactly.

With the switch off, the launcher reads none of them and changes nothing,
for every program, and the goal loop does not export
`AMPLIHACK_RUN_PROMPT_DIR`. With the switch on, a Claude Code launch acts on
both settings and on the mark. Any other program, including `claude`
resolving to a RustyClawd binary, has both settings, the mark and
`AMPLIHACK_RUN_PROMPT_DIR` removed from its environment and receives nothing.

Any other value counts as off. A Claude Code launch reports it once (in the
run's recipe log during a recipe run, otherwise on stderr), naming the
variable and the accepted values but never the value given, and goes on. Child sessions inherit the switch. No bundled recipe sets
it.

---

### AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL

`5m` or `1h`. With `AMPLIHACK_CLAUDE_STEP_SETTINGS=1` and Claude Code as the
program, the launcher sets `CLAUDE_CODE_PROMPT_CACHE_TTL` to the value in the
Claude Code child. An empty value counts as unset, and an inherited
`CLAUDE_CODE_PROMPT_CACHE_TTL` is then left as it is. Any other value is
reported once (in the recipe log during a recipe run, otherwise on stderr),
naming the variable but never the value, and also counts as unset. The launch goes on, and `AMPLIHACK_CLAUDE_SKILL_LISTING`
still applies when its value is accepted. The variable itself is removed from
the child, so a nested launch acts only on a value set for it.

A recipe step sets it through the step `env` field. See
[Step Fields](../recipes/README.md#step-fields).

---

### AMPLIHACK_CLAUDE_SKILL_LISTING

`compact`. With `AMPLIHACK_CLAUDE_STEP_SETTINGS=1` and Claude Code as the
program, the launch passes its own scoped `--settings` file. It holds the
hooks the launch would otherwise pass, if any, and two keys:
`skillListingBudgetFraction` set to `0.0005` and `skillListingMaxDescChars`
set to `120`. An empty value counts as unset. Any other value is reported
once (in the recipe log during a recipe run, otherwise on stderr), naming the
variable but never the value, and also counts as unset. The launch goes on, and `AMPLIHACK_CLAUDE_PROMPT_CACHE_TTL` still
applies when its value is accepted. The variable itself is removed from the
child.

The keys are not added when the caller passed `--settings`, when the LiteLLM
proxy is in use, or when the file cannot be written. Each case writes one
notice that names the variable and the reason, and the launch goes on. See
[Launch settings file](./hook-block.md#launch-settings-file).

---

### AMPLIHACK_CLAUDE_RUN_PROMPT

The variable is a recipe step's mark, set in its `env` field. With the value
`1`, the operator switch `AMPLIHACK_CLAUDE_STEP_SETTINGS=1` and Claude Code as
the program, the launcher moves the run's goal and task text from the step's
prompt to the system prompt (#3642). The `decide` step of the bundled
`autodrive-goal-turn.yaml` has the mark. `0` or an empty value is no mark.
A `claude` launch reports any other value once, with the variable's name but
never the value, and counts it as no mark.

The launcher reads `GOAL` and `TASK` from the folder in
`AMPLIHACK_RUN_PROMPT_DIR`. It takes each text out of the prompt where it
appears exactly, the goal first and then the task, and leaves in its place
one line that points to the system prompt. It writes the operating contract
followed by the two texts to a 0600 file of its own and passes that file with
`--append-system-prompt-file` in place of the contract file. The file has the
same bytes at every turn of a run. Text from pull requests, issues, reviews,
the previous turn's record and guidance files is never written to it. A
prompt that arrives on stdin, as the recipe runner sends it, is read whole
first, and the guidance block follows it in the same form as after a prompt
the launcher forwards. A prompt on stdin of white space only gets no
guidance block, as with a forwarded prompt.

When the text cannot move, the launcher writes one notice with this
variable's name and the reason, and the prompt goes on exactly as it
arrived. The cases are a missing folder or file, a file that is a symbolic
link, larger than 1 MiB or not UTF-8, a text not found in the prompt, a
caller's own `--append-system-prompt` or `--append-system-prompt-file`, a
launch that appends no contract (`AMPLIHACK_NO_SYSTEM_PROMPT_APPEND=1`, or
`claude` resolving to a RustyClawd binary), and a file that cannot be
written. Inside a recipe run the notice goes to the recipe log. A prompt on
stdin that cannot be read to its end, or is not UTF-8, stops the launch
before the agent starts. Stdin cannot be read a second time, and the
launcher passes on only a whole prompt in UTF-8.

With the switch on, this variable and `AMPLIHACK_RUN_PROMPT_DIR` are removed
from every agent child's environment, so a nested launch acts only on values
set for it. With the switch off, neither is read and the launch is unchanged.
Any other agent program receives nothing.

The pinned recipe runner passes a step's `env` field to that step's agent
child, so the mark in the bundled recipe reaches the launcher. See
[Step Fields](../recipes/README.md#step-fields).

---

### AMPLIHACK_RUN_PROMPT_DIR

The variable contains the absolute path of the goal loop's private folder,
with the run's `GOAL` and `TASK` files in it. `autodrive_goal_loop.sh`
exports it to each turn run when `AMPLIHACK_CLAUDE_STEP_SETTINGS=1`. The
launcher reads it only for a step marked with `AMPLIHACK_CLAUDE_RUN_PROMPT=1`,
and only with the switch on. A path that is not absolute is reported and not
read.

---

### External LiteLLM gateway variables

These three variables form the complete opt-in external LiteLLM configuration.
If any one is present, all three must be valid. Invalid, empty, or partial
configuration fails before an agent process is spawned.

| Variable | Type and default | Purpose |
|---|---|---|
| `AMPLIHACK_LITELLM_ENDPOINT` | URL; unset | Gateway base URL. HTTPS is required except for literal loopback development URLs. |
| `AMPLIHACK_LITELLM_API_KEY` | secret string; unset | Restricted LiteLLM virtual key. It is never serialized or placed in child command arguments. Do not use an administrative master key. |
| `AMPLIHACK_LITELLM_MODEL` | model name; unset | Required for every supported launcher; selects the gateway model alias. |

LiteLLM and PostgreSQL own usage, spend, budgets, and rate limits. Amplihack
does not implement process-local gateway accounting or controls.

When the selected launcher is Claude Code, amplihack sets
`CLAUDE_CODE_SUBPROCESS_ENV_SCRUB=1`; users do not need to set that variable.
External Claude Code routing requires the exact `claude` executable to report
semantic version `2.1.247`. Amplihack probes it before checkout, auto-mode
staging, launch setup, session tracking, or Docker operations and rejects
missing executables, failed probes, malformed or unknown output, prereleases,
and all other versions. The probe will receive neither
`AMPLIHACK_LITELLM_API_KEY` nor direct provider credentials.

The Docker launcher rejects loopback gateway endpoints so normal container
network isolation remains intact. Use an HTTPS gateway reachable from the
container, or run the agent outside Docker for a host-loopback development
gateway.

See the
[external LiteLLM boundary](../concepts/external-litellm-boundary.md) for the
routing and ownership contract.

---

### AMPLIHACK_MEMORY_BACKEND

**Type:** string
**Values:** `sqlite` | `graph-db` | `kuzu`
**Read by:** `resolve_memory_backend_preference()`, `resolve_transfer_backend_choice()`, `resolve_backend_with_autodetect()`

Selects the memory storage backend for all memory commands: `memory tree`,
`memory clean`, `memory export`, and `memory import`. When unset, the backend
is chosen by probing the filesystem in priority order:

1. `AMPLIHACK_GRAPH_DB_PATH` path exists on disk → `graph-db`
2. `~/.amplihack/memory_graph.db` exists → `graph-db`
3. Neither exists → `sqlite` (default for new installs)

```sh
# Permanently opt into SQLite (add to shell profile)
export AMPLIHACK_MEMORY_BACKEND=sqlite

# Single-invocation override
AMPLIHACK_MEMORY_BACKEND=graph-db amplihack memory tree

# Legacy kuzu alias still works (backward-compatible)
AMPLIHACK_MEMORY_BACKEND=kuzu amplihack memory tree
```

Values outside the allowlist `['sqlite', 'kuzu', 'graph-db']` produce a
visible warning to stderr and fall back to the graph-db backend. There is no
silent acceptance of unrecognised values.

**Why it exists:** New installs default to SQLite (no native library
required). Existing installs with a populated `memory_graph.db` continue to
use graph-db automatically. This variable lets users and CI pipelines opt in
or out of either backend without modifying on-disk state.

See [Memory Backend Reference](./memory-backend.md) for the complete
backend configuration reference.

---

### AMPLIHACK_CODEX_LOCAL_MODEL

**Type:** string (Codex profile name)
**Values:** 1 to 64 characters from `A-Z`, `a-z`, `0-9`, `.`, `_` and `-`; not `.` or `..`
**Default:** unset, which gives an ordinary `amplihack codex` launch
**Config key:** none
**Read by:** `amplihack codex`, including recipe agent steps on Codex
**Set by:** a local-model `amplihack codex` launch, for the Codex process it starts

Makes an `amplihack codex` launch a
[local-model launch](./codex-local-model-launch.md), built from the profile
`<user Codex home>/<name>.config.toml`. It is the environment form of
`amplihack codex --local-model <name>`, for recipe agent steps, which cannot
add flags. The flag wins when both are given, an empty value counts as unset,
and an invalid name is an error. Other launchers ignore it. A Codex launch
with the variable set that does not go through `amplihack codex` fails with a
message giving the variable, rather than running as an ordinary launch. See
[Selecting a local-model launch](./codex-local-model-launch.md#selecting-a-local-model-launch)
and [Run amplihack codex with a Local Model](../howto/run-codex-with-a-local-model.md).

---

### AMPLIHACK_USAGE_LIMIT_WAIT

**Type:** string (boolean)
**Values:** `true` or `1` (on) | `false` or `0` (off)
**Default:** on, in CI as elsewhere (`CI` is not read)
**Config key:** [`recipe.usage_limit_wait`](./user-config.md#recipeusage_limit_wait) in `config.toml`
**Read by:** `amplihack claude -p` when it runs as a recipe agent step

Turns the usage-limit wait on or off: a recipe agent step that fails on a
Claude usage limit waits for the reset, or for a login with capacity, and
runs once more instead of ending the run. A reset more than five hours away
is waited out by a [capacity wait](./profile-command.md#capacity-wait) that
still ends at that reset. An unreadable reset starts a capacity wait with no
deadline, and an organisation spend limit with no reset starts a
[login-change wait](./profile-command.md#login-change-wait) with no deadline;
each ends when a login has room or the login changes. `false` or `0` turns the
wait off, and a limit is then passed up at once as `skipped reason=disabled`.
It is the only usage-limit wait setting: no variable sets how long a wait
lasts ([AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS](#amplihack_usage_limit_max_wait_secs)
is no longer read). Overrides the config files; empty means unset; an invalid
value prints one warning and is ignored. See the
[usage-limit wait reference](./profile-command.md#usage-limit-wait).

---

### AMPLIHACK_OVERFLOW_HARNESSES

**Type:** string (comma-separated list)
**Values:** `claude`, `codex` and `copilot`, in order, each at most once, any case | `off` or `none` (overflow off)
**Default:** unset (overflow off)
**Config key:** [`agent.overflow_harnesses`](./user-config.md#agentoverflow_harnesses) in `config.toml`
**Read by:** `amplihack claude -p` when it runs as a recipe agent step

The harnesses, in order, that a recipe agent step may run on when its own harness
cannot run it: the step met a usage limit and no login of its harness has
room, or its harness rejected the login. The step runs again from the start
on the first listed harness that has an overflow adapter, is installed and is
logged in. Codex is the one harness with an adapter. `off` or `none` turns
overflow off for one command, even when `agent.overflow_harnesses` is set.
Overrides the config files; empty means unset; an invalid value prints one
warning and is ignored. See
[Harness overflow](./usage-limit-waits.md#harness-overflow).

```sh
AMPLIHACK_OVERFLOW_HARNESSES=codex amplihack recipe run default-workflow -c task_description="..."
AMPLIHACK_OVERFLOW_HARNESSES=off amplihack recipe run default-workflow -c task_description="..."
```

---

### AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS

**Status:** no longer read
**Config key:** none; `recipe.usage_limit_max_wait_secs` has been removed and is reported as an `unknown key`

A usage-limit wait has no length setting: a wait for a stated reset ends at
that reset, and one whose limit stated no usable reset ends when a login has
room or the login changes. While the wait is on, a step that finds this
variable exported with a value prints one warning and otherwise ignores it:

```
warning: AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS is no longer read. A usage-limit wait has no timed bound: one whose limit stated a reset ends at that reset, and one whose limit stated none ends when a login has room or the login changes (`amplihack profile switch` makes that change). Set recipe.usage_limit_wait = false (AMPLIHACK_USAGE_LIMIT_WAIT=0) to stop steps waiting
```

Unset it to clear the warning. To stop steps waiting, set
[AMPLIHACK_USAGE_LIMIT_WAIT](#amplihack_usage_limit_wait) to `0`. See
[A wait has no length setting](./usage-limit-waits.md#a-wait-has-no-length-setting).

---

### AMPLIHACK_GOVERNOR

**Type:** string (boolean)
**Values:** `off`, `0` or `false` (off) | `on`, `1` or `true` (on)
**Default:** unset, so `governor.enabled` decides, which is `false`: the governor is opt-in
**Config key:** none; the governor reads this variable itself. It outranks [`governor.enabled`](./user-config.md#governor-keys).
**Read by:** `amplihack recipe run`, `amplihack claude`, `amplihack launch`, `amplihack governor status`

Turns the [capacity governor](./capacity-governor.md) on or off. It ships
off, so `AMPLIHACK_GOVERNOR=1` is how one shell opts in. When off,
the governor reads and writes no state and prints nothing, and starts
behave as they did without it. Outranks `governor.enabled`.

---

### AMPLIHACK_GOVERNOR_WAIT

**Type:** string (duration)
**Values:** one to six digits with an optional `s`, `m` or `h`; capped at 24 hours
**Default:** `governor.wait_secs`, else 10 minutes
**Config key:** none; the governor reads this variable itself. It outranks [`governor.wait_secs`](./user-config.md#governor-keys).
**Read by:** `amplihack recipe run`, `amplihack claude`, `amplihack launch`

Longest time a start waits for admission before it exits with 80 without
starting. `0` means do not wait. `--governor-wait` outranks it. See
[Waiting, denial and exit code 80](./capacity-governor.md#waiting-denial-and-exit-code-80).

---

### AMPLIHACK_GOVERNOR_CLASS

**Type:** string
**Values:** `coordination` | `recovery` | `review` | `ordinary`
**Default:** inferred from the task and recipe, else `ordinary`
**Read by:** `amplihack recipe run`, `amplihack claude`, `amplihack launch`

Priority class for admission. Classes other than `ordinary` may use the
weekly reserve. `--governor-class` outranks it. See
[Reserves and classes](./capacity-governor.md#reserves-and-classes).

---

### AMPLIHACK_GOVERNOR_MANIFEST

**Type:** string (absolute path)
**Default:** unset
**Read by:** `amplihack governor status`

A [workstream usage manifest](./workstream-usage.md) from which status
computes each workstream's `token_share`. It must be an absolute path to a
regular file owned by the current user. The path is never printed.

---

### AMPLIHACK_WORKSTREAM

**Type:** string, `[A-Za-z0-9._-]{1,64}`, not `.` or `..`
**Default:** `AMPLIHACK_WORKSTREAM_ISSUE` as `ws-<n>`, then `AMPLIHACK_RECIPE_RUN_ID` cleaned to fit the pattern, else `default`
**Read by:** `amplihack recipe run`, `amplihack claude`, `amplihack launch`

Workstream a start is counted against in the governor's
[fair queue](./capacity-governor.md#fair-queue). `--workstream` outranks it.
An invalid value becomes `default` with a warning that gives only its length.

---

### HOME

**Required:** yes (for most operations)

Standard Unix home directory. Used to resolve `~/.amplihack`, `~/.npm-global`, and shell profile paths.

---

### AMPLIHACK_DEFAULT_MODEL

**Type:** string
**Default:** `claude-opus-5-6[1m]` (a concrete model id, not an alias; issue #1421). An empty or whitespace-only value passes no `--model`.
**Used by:** `configured_default_model()` in `commands/launch/command.rs`

Sets the `--model` amplihack passes to Claude-compatible tools: `claude`,
`rusty`, `rustyclawd` and `amplifier`. `amplihack copilot` and `amplihack codex`
ignore it.

A set, non-blank value also replaces the model a tier maps to on the `claude`
column, on a launch that is not a recipe agent step; see rank 3 in
[Model Tiers: Precedence](./model-tiers.md#precedence). A recipe agent step,
which is a launch with `AMPLIHACK_RECIPE_RUN_ID` set as the recipe runner sets
it, does not read this variable at all (issue #2804): a value exported in the
shell that started `amplihack recipe run` leaves every step on its tier's model,
and a step with no tier gets `--model claude-opus-5-6[1m]`. To pin one model for
every step of a run, set `AMPLIHACK_FORCE_MODEL` or `model.force`.

| `AMPLIHACK_DEFAULT_MODEL` | What amplihack adds |
|---|---|
| unset, or not valid UTF-8 | `--model claude-opus-5-6[1m]` |
| a model id | `--model` with that id, trimmed of surrounding whitespace; a dotted Claude id is [rewritten to hyphens](#dotted-claude-model-ids) |
| empty or whitespace-only | nothing; the tool picks its own default |

Because amplihack passes `--model` unless this variable is empty, the `"model"`
in `~/.claude/settings.json` only takes effect when you set
`AMPLIHACK_DEFAULT_MODEL=` (empty).

When any [External LiteLLM gateway variable](#external-litellm-gateway-variables)
is set, this variable is not read: the model is the required
`AMPLIHACK_LITELLM_MODEL`, passed unchanged. It is never normalised, because the
gateway routes on the exact name.

**Why the default is a concrete id:** an alias such as `opus[1m]` is resolved by
the tool, and amplihack does not control the tool's version. On one install that
alias resolved to the retired `claude-opus-4-1-20250805`, and every agent step
failed with a 404 naming a model the user had never chosen. A concrete id either
works or fails naming the exact string amplihack sent.

```sh
# Pin a model for every Claude launch
AMPLIHACK_DEFAULT_MODEL=claude-sonnet-4-5 amplihack claude
# amplihack adds: --model claude-sonnet-4-5

# Let Claude Code (and ~/.claude/settings.json) choose
AMPLIHACK_DEFAULT_MODEL= amplihack claude
# amplihack adds no --model
```

Whenever amplihack adds `--model`, it prints one line to stderr naming the model
and where it came from, so a later "model not found" error can be traced back to
it:

```text
amplihack: passing `--model claude-sonnet-4-5` to `claude` (from AMPLIHACK_DEFAULT_MODEL). Set AMPLIHACK_DEFAULT_MODEL to override it, or to an empty value to let claude choose its own default model.
```

With the variable unset or not valid UTF-8, the source reads
`amplihack's built-in default`.

On the LiteLLM gateway path the line names `AMPLIHACK_LITELLM_MODEL`, both as
the source and as the variable to change, because this variable is not read
there:

```text
amplihack: passing `--model gateway-model` to `claude` (from AMPLIHACK_LITELLM_MODEL). Set AMPLIHACK_LITELLM_MODEL to change it. AMPLIHACK_DEFAULT_MODEL is not read while a LiteLLM gateway variable is set.
```

#### Dotted Claude model ids

GitHub Copilot CLI writes Claude model ids with a dot (`claude-opus-5.5`).
Claude model ids use hyphens (`claude-opus-5-5`; see Anthropic's
[models overview](https://docs.anthropic.com/en/docs/about-claude/models/overview)),
and the variable is only read for Claude-compatible launches. So amplihack
rewrites a dotted Claude id before passing it. Issue #1527 records what Claude
Code did with the dotted form when it was reported; this page does not repeat
it, because it depends on the Claude Code version.

```sh
AMPLIHACK_DEFAULT_MODEL='claude-opus-5.5[1m]' amplihack claude
# amplihack adds: --model claude-opus-5-5[1m]
```

The stderr line names both spellings:

```text
amplihack: passing `--model claude-opus-5-5[1m]` to `claude` (from AMPLIHACK_DEFAULT_MODEL, normalised from `claude-opus-5.5[1m]`: Claude model ids use hyphens, not dots). Set AMPLIHACK_DEFAULT_MODEL to override it, or to an empty value to let claude choose its own default model.
```

The rewrite applies only to a value (after trimming) of exactly the form
`claude-<family>-<major>.<minor><suffix>`, where:

- `<family>` is one or more lowercase ASCII letters
- `<major>` and `<minor>` are one or more ASCII digits
- `<suffix>` is empty or starts with `[` or `-`

Only the dot between `<major>` and `<minor>` changes, to a hyphen. The suffix is
copied as typed. Matching is case-sensitive and exact, with no aliases and no
fuzzy matching, so the result always names the same model you set.

| Rewritten | What amplihack adds |
|---|---|
| `claude-opus-5.5` | `--model claude-opus-5-5` |
| `claude-sonnet-4.5` | `--model claude-sonnet-4-5` |
| `claude-opus-5.5[1m]` | `--model claude-opus-5-5[1m]` |
| `claude-opus-4.1-20250805` | `--model claude-opus-4-1-20250805` |

Any other value is passed as-is:

| Passed as-is | Why |
|---|---|
| `claude-opus-5-5`, `claude-opus-5-6[1m]` | already hyphenated (the second is the built-in default) |
| `claude-opus-5` | no minor version |
| `opus[1m]`, `sonnet` | aliases, not full ids |
| `gpt-5.1`, `gemini-2.5-pro` | not Claude ids |
| `claude-3.5-sonnet` | the version comes before the family |
| `claude-opus-5.5.1` | the suffix starts with `.`, not `[` or `-` |
| `Claude-Opus-5.5` | not lowercase |

Only the `--model` argument is rewritten. The launched tool inherits
`AMPLIHACK_DEFAULT_MODEL` exactly as you set it. A nested amplihack launch reads
it again and produces the same rewrite, unless that launch has an explicit
`--model` or uses the LiteLLM gateway.

#### Explicit `--model`

A `--model <id>` or `--model=<id>` on the `amplihack` command line overrides
this variable. It is forwarded exactly as typed and is never rewritten, even
when dotted.

When an explicit value is a dotted Claude id of the form described above,
amplihack forwards it unchanged and prints one warning to stderr naming the
hyphenated spelling. The launched tool may not report the problem itself
(issue #1527), so without this line the launch could give no sign of it:

```text
amplihack: warning: passing `--model claude-opus-5.5` to `claude` as typed, but Claude model ids use hyphens, not dots. Use `--model claude-opus-5-5`.
```

The warning gives only the spelling, which amplihack can vouch for. It does not
describe what the launched tool does with the dotted id, because that depends on
the tool and its version.

There is no warning for any other explicit value, and none in these cases:

- `amplihack copilot` and `amplihack codex`. The dotted spelling is GitHub
  Copilot CLI's own, so `amplihack copilot --model claude-opus-4.5` is correct
  as typed.
- The LiteLLM gateway path, because the gateway routes on the exact name and a
  dot in it may be correct.

Neither the rewrite nor the warning looks at `ANTHROPIC_BASE_URL`, so both
apply whatever endpoint the launched tool talks to. If yours is a proxy that
serves the dotted spelling, pass it as an explicit `--model`. amplihack
forwards that as typed, and you can ignore the warning.

```sh
# The explicit --model wins over the variable and reaches claude unchanged
AMPLIHACK_DEFAULT_MODEL='claude-opus-5.5[1m]' amplihack claude --model claude-sonnet-4-5
# claude receives: --model claude-sonnet-4-5

# Forwarded unchanged, with the warning above
amplihack claude --model claude-opus-5.5

# Works
amplihack claude --model 'claude-opus-5-5[1m]'
```

For the other flags amplihack adds to the launch command, such as
`--dangerously-skip-permissions`, and the order of the assembled command line,
see [Launch Flag Injection](./launch-flag-injection.md).

---

### AMPLIHACK_ENABLE_BLARIFY

**Type:** flag
**Values:** `1` enables launcher-side code-indexing checks; absence or any other value disables them
**Read by:** `commands::launch::should_prompt_blarify_indexing()`

Opt-in gate for launcher-side code indexing. When set to `1` for `amplihack claude`, the Rust launcher checks whether code-graph artifacts are missing or stale, and whether the project-local `.amplihack/graph_db` store already exists, then either prompts or follows `AMPLIHACK_BLARIFY_MODE` if that mode is set.

Without `AMPLIHACK_BLARIFY_MODE`, interactive launches offer to either:

- import an existing fresh `.amplihack/blarify.json` via `amplihack index-code` when the code-graph DB is missing, or
- generate fresh native SCIP artifacts via `amplihack index-scip` when the existing artifact is stale or no fresh import input exists.

If the variable is unset, the launcher skips all code-indexing checks and proceeds directly to the target AI tool.

```sh
# Enable launcher-side code indexing prompts for Claude launches
AMPLIHACK_ENABLE_BLARIFY=1 amplihack claude

# Generate native SCIP artifacts manually instead of waiting for the prompt
amplihack index-scip --project-path .
```

**Artifact locations:**

- `.amplihack/blarify.json` — LadybugDB import input for `amplihack index-code`
- `.amplihack/indexes/<language>.scip` — per-language native SCIP artifacts from `amplihack index-scip`
- `.amplihack/graph_db` — native code-graph store populated by `index-code` or `index-scip`

**Why it exists:** Code-graph indexing is computationally expensive and should not run on every launch. This flag keeps the behavior opt-in so only projects that benefit from code-graph enrichment pay the cost.

---

### AMPLIHACK_BLARIFY_MODE

**Type:** string
**Values:** `skip` | `sync` | `background`
**Read by:** `commands::launch::blarify_mode()`

Controls how launcher-side code indexing behaves once `AMPLIHACK_ENABLE_BLARIFY=1` has opted the project in.

- `skip` — suppress indexing work for this launch
- `sync` — run indexing in the foreground before launching Claude
- `background` — start indexing in the background and continue launching Claude immediately

If the variable is unset or has any other value, interactive launches fall back to the prompt flow and non-interactive launches do nothing.

```sh
# Always skip indexing for this launch
AMPLIHACK_ENABLE_BLARIFY=1 AMPLIHACK_BLARIFY_MODE=skip amplihack claude

# Force synchronous indexing before Claude starts
AMPLIHACK_ENABLE_BLARIFY=1 AMPLIHACK_BLARIFY_MODE=sync amplihack claude

# Allow non-interactive launches to queue background indexing
AMPLIHACK_ENABLE_BLARIFY=1 AMPLIHACK_BLARIFY_MODE=background amplihack claude --print 'summarize src'
```

**Why it exists:** Python session-start integration already used a `skip` / `sync` / `background` contract. Reintroducing the same lifecycle knob in Rust lets automated and non-interactive launches opt into indexing policy without waiting on a TTY prompt.

---

### AMPLIHACK_NO_UPDATE_CHECK

**Type:** flag
**Values:** `1` (skip update check) — absence or any other value means check is enabled
**Used by:** `update::should_skip_update_check()`,
`update::classify_skip_reason()`,
`freshness::skip_freshness_checks()`. Also set to `1` on self-update subprocesses
by `update::build_install_command` / `update::install` as a recursion guard.

Permanently disables the update-check paths for every `amplihack` invocation:

1. The pre-launch **npm tool update check** (notice for `claude`, `copilot`,
   `codex` package versions).
2. The **startup self-update prompt** (`Update now? [y/N] (5s timeout):` for
   the `amplihack` binary itself).
3. The **bundle freshness check** (`skip_freshness_checks`), so the same
   opt-out silences freshness warnings alongside the update checks.

Unlike `AMPLIHACK_NONINTERACTIVE`, this variable suppresses only the update
checks and has no effect on bootstrap prompts or interactive behaviour. Unlike
the subprocess-safe skip signals (`CI`, `AMPLIHACK_NONINTERACTIVE`,
`--subprocess-safe`, non-TTY stdin), this variable
**does not** emit the `amplihack: skipping update check (subprocess-safe / no
TTY)` skip-line on stderr — the suppression is silent. Use this when you want
the pre-#625 silent-skip experience.

```sh
# Add to shell profile for a permanent per-user opt-out
export AMPLIHACK_NO_UPDATE_CHECK=1
```

Equivalent to passing `--skip-update-check` on every invocation, but without
requiring the flag to be typed or aliased.

**When to prefer this over `AMPLIHACK_NONINTERACTIVE`:** Use
`AMPLIHACK_NO_UPDATE_CHECK=1` when you want to silence the update banner on a
developer workstation while keeping interactive bootstrap prompts active. Use
`AMPLIHACK_NONINTERACTIVE=1` in CI environments where all interactive output
should be suppressed.

---

### AMPLIHACK_PARITY_TEST

**Type:** flag
**Values:** `1` (parity-test mode active) — absence or any other value has no effect
**Used by:** `update::should_skip_update_check()`,
`update::classify_skip_reason()`

Suppresses both update-check paths (pre-launch npm tool notice and startup
self-update prompt) without enabling full non-interactive mode. This is useful
for automation that compares command output against a known baseline, where
update-banner stderr output would create spurious differences. Suppression is
**silent** — the `amplihack: skipping update check (subprocess-safe / no
TTY)` skip-line introduced by issue [#625](https://github.com/rysweet/amplihack-rs/issues/625)
is **not** emitted, preserving byte-identical stderr against pre-#625 baselines.

```sh
AMPLIHACK_PARITY_TEST=1 amplihack claude --print 'run tests'
```

**Custom automation scripts** that compare `amplihack` output against a known
baseline should also set this variable:

```sh
#!/usr/bin/env bash
# my-output-capture.sh
export AMPLIHACK_PARITY_TEST=1
actual=$(amplihack mode detect 2>&1)
expected="local"
[[ "$actual" == "$expected" ]] || { echo "FAIL: got $actual"; exit 1; }
```

**Isolation contract:** `AMPLIHACK_PARITY_TEST=1` suppresses exactly one
behaviour: the update check. It does not propagate into the child tool process,
does not affect bootstrap logic, and does not change exit codes or stdout output.

---

### AMPLIHACK_FORCE_RECIPE_RUNNER_DOWNGRADE

**Type:** flag
**Values:** exactly `1` enables it; any other value, including `01`, `true`, `yes`, ` 1` and an empty value, is ignored
**Used by:** launcher freshness, `amplihack install`, `scripts/install-pinned-recipe-runner.sh`, `claude-plugin/bin/install-runtime`

Allows the recipe-runner installers to replace an installed `recipe-runner-rs`
that is newer than, diverged from, or not comparable with the pinned revision.
Without it they keep the installed runner and warn with both revisions. A
forced install logs both SHAs and "downgrade forced", and clears the launcher's
skip record. The shell installer also accepts `--force`. No other variable
name is recognised as an override.

```sh
AMPLIHACK_FORCE_RECIPE_RUNNER_DOWNGRADE=1 amplihack install
```

See: [Installer downgrade guard](recipe-runner-validation.md#installer-downgrade-guard).

---

### AMPLIHACK_SKIP_AUTO_INSTALL

**Type:** flag
**Values:** any non-empty value (suppresses self-heal) — absence or empty string means the check runs
**Used by:** `self_heal::ensure_assets_match_binary_version` (via `env_bypass_set`)

Suppresses the startup-time **self-heal check** that runs before every
`amplihack` command dispatch. With the bypass active, `amplihack` does **not**
compare `crate::VERSION` to `~/.amplihack/.installed-version` and does **not**
auto-run install when the stamp is missing or stale. Explicit `amplihack install`
invocations are unaffected.

**When to set it:**

- **CI pipelines** that pre-stage assets in a setup phase and then run many
  `amplihack` commands without wanting the binary to mutate `~/.amplihack`
  mid-run.
- **Unit/integration tests** that stub out the framework asset tree and need
  to guarantee the binary will not overwrite it on first launch.
- **Sandboxed parity test harnesses** that already manage the
  `~/.amplihack` layout deterministically.

```sh
# CI: stage once, then run many commands without per-launch self-heal
amplihack install
export AMPLIHACK_SKIP_AUTO_INSTALL=1
amplihack claude --print 'run tests'
amplihack copilot --print 'run tests'
```

**Truthiness:** any non-empty value triggers the bypass (`1`, `true`,
`yes`, `please-skip`, etc.). An empty string (`AMPLIHACK_SKIP_AUTO_INSTALL=""`)
is treated as **unset** and the check still runs.

**Diagnostic on skip-with-mismatch:** when the bypass is active *and* the
stamp does not match `crate::VERSION` or the installed bundle is incompatible,
`amplihack` emits one line on stderr before dispatch:

```
amplihack: AMPLIHACK_SKIP_AUTO_INSTALL set; skipping re-stage (stamp=<old> current=<version>; installed_bundle="compatible")
```

`stamp` is `<missing>` when there is no stamp file. `installed_bundle` is
`"compatible"`, or the reason the installed bundle failed the #1271 check.

This makes the "stale assets, intentionally" state visible in CI logs.
A matching stamp with a compatible bundle produces no output.

**Work it skips:** under the bypass, self-heal starts no `git` or `curl`
process, makes no release tag fetch, takes no install lock and writes no
`~/.amplihack/.tag-fetch-failed` marker. It still runs the bundle
compatibility check, which may write `~/.amplihack/.bundle-compat-cache.json`.
The npm update check is controlled separately, by `--skip-update-check` and
`AMPLIHACK_NONINTERACTIVE`. The full list, and the integration
test that pins it, are in
[Self-Heal: What the bypass skips](../features/self-heal-asset-restage.md#what-the-bypass-skips).

**What it does not do:**

- Does not affect the existing `update::post_install` hook fired by
  `amplihack update`.
- Does not propagate into child tool processes (`claude`, `copilot`, etc.) —
  inherited only because it is a normal env var, not because `amplihack`
  re-exports it.
- Does not change exit codes, stdout output, or any other behaviour besides
  the self-heal decision.

See: [Self-Heal: Auto-Restage Framework Assets](../features/self-heal-asset-restage.md).

---

### AMPLIHACK_SKIP_MMDC

**Type:** flag
**Values:** any non-empty value (skips the attempt) — absence or empty string means the step runs
**Used by:** `install::mermaid_cli::ensure_mermaid_cli` (during `amplihack install`)

Disables the **best-effort Mermaid CLI provisioning** step in
`amplihack install`. When set to any non-empty value, the installer does not
probe for `mmdc`, does not probe for `npm`, and does not run
`npm install -g @mermaid-js/mermaid-cli`. The step resolves to `SkippedByEnv`
and prints one informational line. `amplihack install` otherwise proceeds
normally — this step is optional and never gates a successful install.

**When to set it:**

- **Offline / air-gapped installs** that must not reach npm or download the
  puppeteer/Chromium payload (hundreds of MB).
- **Minimal containers or CI** where local mermaid rendering is unnecessary. On
  Azure DevOps targets that do not render mermaid natively, `pr-guide` keeps
  diagrams as source.
- **Deterministic test harnesses** that manage tool availability explicitly.

```sh
# Skip the best-effort mermaid CLI install entirely
AMPLIHACK_SKIP_MMDC=1 amplihack install
```

**Truthiness:** any non-empty value triggers the skip (`1`, `true`, `yes`,
etc.). An empty string (`AMPLIHACK_SKIP_MMDC=""`) is treated as **unset** and
the step runs. This matches the presence-flag convention used by
`AMPLIHACK_SKIP_AUTO_INSTALL`.

See: [Best-Effort Mermaid CLI Provisioning](../features/mermaid-cli-best-effort-install.md).

---

### AMPLIHACK_TEST_FAKE_LATEST_VERSION

**Type:** version tag string (test-only)
**Values:** any version tag accepted by `update::network::normalize_tag`
(e.g. `99.99.99`, `v0.9.3`); empty string is treated as unset.
**Used by:** `update::network::fetch_latest_release()`

Test-only short-circuit for the GitHub release lookup. It sets the answer of the
lookup made by `amplihack update` and `amplihack internal refresh-update-cache`:
when set non-empty, `fetch_latest_release` returns a synthetic `UpdateRelease`
with the supplied tag and **no network call** is made. A launch does not look
the release up itself. It prompts from the cached release, so the variable has
no effect on a launch until a lookup has written the cache.

The synthetic release uses an `asset_url` on the allowlisted `github.com`
host and `checksum_url=None`, so any download path remains gated by the
existing URL allowlist and SHA-256 verification: the variable cannot be
used to redirect real downloads or bypass artifact verification. It exists
for tests.

```sh
# In a throwaway home, so that the made-up release stays out of your cache.
export HOME="$(mktemp -d)"
# The lookup records the release in the cache.
AMPLIHACK_TEST_FAKE_LATEST_VERSION=99.99.99 amplihack internal refresh-update-cache
# The next launch at a terminal prompts from the cache.
amplihack copilot
```

**Production deployments should not set this variable.** It is documented for
completeness only.

See: [Startup Self-Update Prompt — Subprocess-Safe Skip](../features/startup-update-prompt-subprocess-safe.md).

---

### RECIPE_RUNNER_ANCESTRY_REPO

**Type:** repository URL or path (test-only)
**Values:** a local repository path, or an `https://` or `file://` URL; any
other value, including one starting with `-`, is rejected
**Used by:** `scripts/install-pinned-recipe-runner.sh` and
`claude-plugin/bin/install-runtime`

Replaces both ancestry sources of the shell installers' downgrade guard,
Cargo's git database and the fetch from
`https://github.com/rysweet/amplihack-recipe-runner`, so that the test suite
can order revisions against a local fixture repository. A rejected value is
never passed to Git; the guard classifies the installed runner as
`Unverifiable` and keeps it. It does not change where the runner is installed
from. The Rust installers do not read it; their tests pass the fixture
directly.

**Production deployments should not set this variable.**

See: [Installer downgrade guard](recipe-runner-validation.md#installer-downgrade-guard).

---

### CI

**Type:** flag (presence-based)
**Values:** any non-empty value (`1`, `true`, `yes`, anything) — empty string
or absence has no effect.
**Used by:** `update::classify_skip_reason()`

Conventional CI-runner marker recognised by `amplihack` as a subprocess-safe
signal. When set non-empty, the startup self-update prompt is skipped — the
`Update now? [y/N] (5s timeout):` line is never printed and stdin is never
read. A single skip-line `amplihack: skipping update check (subprocess-safe /
no TTY)` is emitted to stderr.

GitHub Actions, GitLab CI, CircleCI, Jenkins, Buildkite, and most other CI
runners set `CI=true` automatically, so this signal usually fires without any
explicit configuration.

```yaml
# .github/workflows/agent.yml — CI=true is set automatically by the runner.
- run: amplihack copilot -p "Run the test suite"
```

**Empty-string semantics:** `CI=""` does **not** trigger skip. Only non-empty
values are recognised — matching the convention used by
`commands::launch::command::resolve_subprocess_safe`.

**No effect on the npm pre-launch tool notice.** That notice is non-blocking
and is suppressed by `AMPLIHACK_NONINTERACTIVE` /
`AMPLIHACK_NO_UPDATE_CHECK` instead. See [Manage Tool Update
Notifications](../howto/manage-tool-update-checks.md).

**No effect on `--subprocess-safe` argv injection on the `copilot`
subcommand.** That feature uses its own resolver (see
[`COPILOT_SUBPROCESS_SAFE.md`](../COPILOT_SUBPROCESS_SAFE.md)); `CI` is one
of *its* signals as well, but the two paths are independent.

See: [Startup Self-Update Prompt — Subprocess-Safe Skip](../features/startup-update-prompt-subprocess-safe.md).

---

### UV_TOOL_BIN_DIR

**Type:** path
**Used by:** `bootstrap.rs` when installing `amplifier`

Override the directory where `uv tool install` places the `amplifier` binary. Defaults to `~/.local/bin`.

---

### IS_SANDBOX

**Type:** `1` to allow; `0` to refuse
**Used by:** every `claude --dangerously-skip-permissions` amplihack starts
(`amplihack claude`, recipe agent steps, the orchestration runner, the fleet
reasoner)

Claude Code refuses `--dangerously-skip-permissions` as root unless
`IS_SANDBOX=1` is set. It accepts only the exact value `1`. When amplihack runs
as root:

- `IS_SANDBOX=1`, or a truthy `CLAUDE_CODE_BUBBLEWRAP`, is passed through.
- `yes`, `true`, `on` and `y` are passed to `claude` as `1`.
- `0` or any other value is never overridden, and amplihack fails before
  starting `claude`.
- Unset in a detected container (`CLAUDE_CODE_REMOTE=true`, `/.dockerenv`,
  `/run/.containerenv`, or a container runtime in `/proc/1/cgroup`; the marker
  files count only outside WSL, which includes Docker Desktop containers on
  Windows, and only when `/` is PID 1's root, so not in a `chroot`): amplihack sets `IS_SANDBOX=1` on the `claude`
  child only and prints a one-line notice on stderr.
- Unset with no container detected: amplihack fails before starting `claude`.

Not root: ignored. See
[Agent steps fail as root](../howto/troubleshoot-recipe-execution.md#agent-steps-fail-as-root-with---dangerously-skip-permissions-cannot-be-used-with-root).

---

### AMPLIHACK_TOPIC_NAME

**Type:** string
**Values:** any topic name — absence falls back to `hive-graph`
**Used by:** `commands::hive_haymaker::run_hive_feed`,
`commands::hive_haymaker::run_hive_eval`

Overrides the default hive event-bus topic name used by the `hive feed` and
`hive eval` commands. An explicit `--topic` CLI argument takes precedence; when
no argument is given, `AMPLIHACK_TOPIC_NAME` is consulted, and if it is unset the
topic defaults to `hive-graph`.

```sh
export AMPLIHACK_TOPIC_NAME=my-hive
amplihack hive feed --deployment-id demo
```

---

### AMPLIHACK_PROJECT_ID

**Type:** string
**Values:** any project id — absence falls back to `amplihack`
**Used by:** `amplihack_memory::cli_memory::learning`

Sets the project id recorded on session-learning memory records. When unset, the
project id defaults to `amplihack`. Use this to segregate learned memories by
project.

```sh
export AMPLIHACK_PROJECT_ID=my-project
```

---

## Signal channel variables

These variables control the optional Signal channel (feature `signal`). They are
read only when the channel is active and, unlike the launcher variables above,
are documented authoritatively — with their TOML equivalents — in the
[Signal channel reference](../signal-channel.md#settings). The two variables
below govern **group strategy**. The channel's default is **per-session
groups**: every amplihack session creates its own fresh Signal group
(`amplihack-<session-id>-<unix-ts>`) and leaves it at Stop, so no session can see
another session's messages. Reusing a single shared "rolling" group is strictly
**opt-in**.

---

### AMPLIHACK_SIGNAL_REUSE_ROLLING_GROUP

**Type:** boolean (truthy: `1`, `true`, `yes`, `on`)
**TOML key:** `reuse_rolling_group`
**Default:** `false` (per-session groups)
**Read by:** `amplihack_signal::config::SignalConfig`

Opt-in switch for sharing one long-lived group across every session. When truthy,
amplihack reuses the group named by `AMPLIHACK_SIGNAL_ROLLING_GROUP_ID` and does
**not** quit it at Stop, giving one persistent operator thread. When unset,
empty, or an explicit false value (`0`, `false`, `no`, `off`), the channel
resolves **fail-closed to the per-session default** — never to shared
visibility. Unknown non-empty tokens are rejected so typos are visible. A truthy
value without a non-empty `AMPLIHACK_SIGNAL_ROLLING_GROUP_ID` is rejected so
rolling mode cannot create an untracked group. Like every Signal setting, the
environment variable overrides the TOML key of the same name.

---

### AMPLIHACK_SIGNAL_ROLLING_GROUP_ID

**Type:** string (signal-cli group id)
**TOML key:** `rolling_group_id`
**Default:** unset
**Read by:** `amplihack_signal::config::SignalConfig`

Binds rolling reuse to an **existing** group id. Only consulted when
`AMPLIHACK_SIGNAL_REUSE_ROLLING_GROUP` is truthy; it is ignored while the
per-session default is in effect. Setting this alone does **not** enable sharing
— both the opt-in flag and this id are required for a shared rolling group.

---

## Related

- [User Configuration](./user-config.md) — Config files and keys that persist several of these variables
- [AMPLIHACK_* Environment Variable Audit](./amplihack-env-vars.md) — Every `AMPLIHACK_*` name classified, with its config key
- [Agent Binary Routing](../concepts/agent-binary-routing.md) — Why `AMPLIHACK_AGENT_BINARY` exists and how recipe runner uses it
- [Run amplihack in Non-interactive Mode](../howto/run-in-noninteractive-mode.md) — CI and pipe usage guide
- [Bootstrap Parity](../concepts/bootstrap-parity.md) — How the Rust CLI matches the Python launcher's environment contract
- [Memory Backend Reference](./memory-backend.md) — `AMPLIHACK_MEMORY_BACKEND` values, storage paths, schema, and security
- [Signal Channel](../signal-channel.md) — Full reference for the Signal channel, including the per-session-default group strategy and the opt-in rolling-group variables
- [Recipe Runner Logging](./recipe-runner-logging.md) — Progress, heartbeat, snippet, and JSONL configuration
- [amplihack install](./install-command.md) — Variables read during installation
- [XPIA Configuration Reference](./xpia-configuration.md) — `XPIA_ENABLED` (off by default) and the other `XPIA_*` variables read by the `pre-tool-use` hook
- [Startup Self-Update Prompt — Subprocess-Safe Skip](../features/startup-update-prompt-subprocess-safe.md) — How `CI`, `AMPLIHACK_NONINTERACTIVE`, `--subprocess-safe`, and non-TTY stdin each suppress the `Update now? [y/N] (5s timeout):` prompt, and why `AMPLIHACK_AGENT_BINARY` does not (#1525)
- [Manage Tool Update Notifications](../howto/manage-tool-update-checks.md) — npm pre-launch tool update notice (separate code path)
