# User Configuration — Reference

`amplihack` reads persistent defaults from two TOML files: one for you, one for
a project. `amplihack config` reads and edits them. Environment variables
and command-line flags win over the files.

## Contents

- [Quick start](#quick-start)
- [Files](#files)
- [Precedence](#precedence)
- [Keys](#keys)
  - [agent.binary](#agentbinary)
  - [agent.overflow_harnesses](#agentoverflow_harnesses)
  - [paths.home](#pathshome)
  - [lists.set and lists.enabled](#listsset-and-listsenabled)
  - [node.heap_consent and node.max_old_space_mb](#nodeheap_consent-and-nodemax_old_space_mb)
  - [recipe.verbose](#recipeverbose)
  - [recipe.step_timeout](#recipestep_timeout)
  - [recipe.detach, recipe.tmux_session_pattern and recipe.log_dir](#recipedetach)
  - [recipe.usage_limit_wait](#recipeusage_limit_wait)
  - [orchestrator.max_depth](#orchestratormax_depth)
  - [model.force](#modelforce)
  - [model.tier_map](#modeltier_map)
  - [Review keys](#review-keys)
  - [Governor keys](#governor-keys)
  - [await.sources](#awaitsources)
  - [agent.standing](#agentstanding)
  - [sessions.daily_archive](#sessionsdaily_archive)
  - [sessions.archive_days and sessions.archive_dest](#sessionsarchive_days-and-sessionsarchive_dest)
  - [policy.deny_commands](#policydeny_commands)
  - [text.routing and text.prompt_preferences](#textrouting-and-textprompt_preferences)
- [The config command](#the-config-command)
  - [config get](#config-get)
  - [config set](#config-set)
  - [config unset](#config-unset)
  - [config list](#config-list)
  - [config edit](#config-edit)
  - [config path](#config-path)
  - [Exit codes](#exit-codes)
- [Validation and diagnostics](#validation-and-diagnostics)
- [Trust rules](#trust-rules)
- [Migration from ~/.amplihack/config](#migration-from-amplihackconfig)
  - [When migration runs](#when-migration-runs)
  - [Details](#details)
- [Where the effective config is reported](#where-the-effective-config-is-reported)
- [How files are written](#how-files-are-written)
- [Related](#related)

## Quick start

Choose your agent CLI once, then check what amplihack will use:

```sh
amplihack config set agent.binary claude
amplihack config set recipe.verbose true
amplihack config list --show-origin
```

```text
agent.binary = "claude"  # user (/home/alice/.amplihack/config.toml)
paths.home = (unset)  # default
lists.set = "default"  # default
lists.enabled = []  # default
node.heap_consent = true  # user (/home/alice/.amplihack/config.toml)
node.max_old_space_mb = (unset)  # default
recipe.verbose = true  # user (/home/alice/.amplihack/config.toml)
recipe.step_timeout = (unset)  # default
recipe.detach = "none"  # default
recipe.tmux_session_pattern = "amp-{recipe}-{repo}-{ts}"  # default
recipe.log_dir = (unset)  # default
recipe.usage_limit_wait = true  # default
policy.deny_commands = (unset)  # default
orchestrator.max_depth = 3  # default
model.force = (unset)  # default
model.tier_map = (unset)  # default
review.combined_small_diff = false  # default
review.combined_diff_threshold = 200  # default
governor.enabled = false  # default
governor.max_concurrency = 4  # default
governor.reserve_points = 10  # default
governor.step = 1  # default
governor.band_pct = 10  # default
governor.eval_interval_secs = 60  # default
governor.wait_secs = 600  # default
governor.max_reading_age_secs = 3600  # default
sessions.daily_archive = true  # default
sessions.archive_days = 3  # default
sessions.archive_dest = (unset)  # default
text.routing = "on"  # default
text.prompt_preferences = "on"  # default
```

`amplihack agent-binary` then answers `claude (user_config)`, even inside a tmux
server that some other CLI started.

## Files

| Layer | Path | Written by |
|-------|------|------------|
| user | `$HOME/.amplihack/config.toml` | `amplihack config set`, `unset`, `edit` |
| project | `<dir>/.amplihack/config.toml` | `amplihack config set --project`, `unset --project`, `edit --project` |
| legacy | `$HOME/.amplihack/config` (JSON) | Only the migration, which renames it or removes its two `node_options_*` keys. See [Migration](#migration-from-amplihackconfig). |

- `HOME` comes from the environment. `AMPLIHACK_HOME` never moves the user file.
- **Finding the project file:** amplihack first finds the git root: the
  nearest directory, from the current directory upward, that holds a `.git`
  file (a worktree or submodule) or a `.git` directory containing `HEAD`. An
  empty `.git` directory does not count, as it does not for git. It then searches
  from the current directory up to that root, and uses the first
  `.amplihack/config.toml` it finds.
  - The search never goes above the git root. In a nested repository or a
    submodule, the outer repository's project file is not read.
  - Outside a git repository there is no project layer. A
    `.amplihack/config.toml` in a directory that is not inside a git
    repository is ignored, even in the current directory.
  - When the project file is the same file as the user file (you are in
    `$HOME` and `$HOME` is a git repository), it is read once, as the user
    layer.
  - When no project file exists yet, `--project` writes
    `<git root>/.amplihack/config.toml`.
- Both files are plain TOML. Keys are grouped into tables:

```toml
# ~/.amplihack/config.toml
[agent]
binary = "claude"

[node]
heap_consent = true

[recipe]
verbose = true
step_timeout = 3600

[orchestrator]
max_depth = 4
```

`amplihack config set agent.binary claude` and writing `[agent]` /
`binary = "claude"` by hand are equivalent.

## Precedence

For each key, the first layer that sets it wins:

| Rank | Origin label | Source |
|------|--------------|--------|
| 1 | `flag` | A command-line flag, for the keys that have one (`--verbose`, `--step-timeout`, `sessions archive --days`, `--dest`) |
| 2 | `env` | The key's environment variable, for the keys that have one |
| 3 | `project` | The project file |
| 4 | `user` | The user file |
| 5 | `legacy` | `~/.amplihack/config`, only while a migration could not complete |
| 6 | `default` | The built-in default, or `(unset)` when the key has none |

Two keys bend this order so that a cloned repository cannot raise your limits:
the project file can only lower `orchestrator.max_depth` and
`recipe.step_timeout`. See [Trust rules](#trust-rules).

`config get --show-origin`, `config list --show-origin` and `amplihack doctor`
print the labels from rank 2 down. `config` cannot see the flags of another
command, so it never prints `flag`.

## Keys

| Key | Type | Default | Env var | Flag | Files |
|-----|------|---------|---------|------|-------|
| `agent.binary` | `claude`, `copilot`, `codex` or `amplifier` | (unset) | `AMPLIHACK_AGENT_BINARY` | none | user only |
| `agent.overflow_harnesses` | list of `claude`, `codex` and `copilot`, each at most once | (unset: off) | `AMPLIHACK_OVERFLOW_HARNESSES` | none | user only |
| `paths.home` | absolute path to an existing directory | (unset) | `AMPLIHACK_HOME` | none | user only |
| `lists.set` | `default` or `all` | `default` | none | none | user only |
| `lists.enabled` | array of qualified skill and agent identities | `[]` | none | none | user only |
| `node.heap_consent` | bool | (unset) | none | none | user only |
| `node.max_old_space_mb` | integer, 8192 to 32768 | (unset) | none | none | user only |
| `recipe.verbose` | bool | `false` | none | `--verbose` | user, project |
| `recipe.step_timeout` | integer seconds, at least 1 | (unset) | `AMPLIHACK_STEP_TIMEOUT` | `--step-timeout` | user, project (lower only) |
| `recipe.detach` | `tmux` or `none` | `none` | none | `--detach`, `--no-detach` | user, project |
| `recipe.tmux_session_pattern` | session-name pattern | `amp-{recipe}-{repo}-{ts}` | none | none | user, project |
| `recipe.log_dir` | absolute path | (unset: `~/.amplihack/recipe-logs`) | none | none | user only |
| `recipe.usage_limit_wait` | bool | `true` | `AMPLIHACK_USAGE_LIMIT_WAIT` | none | user, project |
| `policy.deny_commands` | list of command prefixes | (unset: the shipped defaults only) | none | none | user only |
| `orchestrator.max_depth` | integer, 0 to 32 | `3` | `AMPLIHACK_MAX_DEPTH` | none | user, project (lower only) |
| `model.force` | model id | (unset) | `AMPLIHACK_FORCE_MODEL` | none | user only |
| `model.tier_map` | absolute path | (unset: `$AMPLIHACK_HOME/model-tiers.toml`, then `~/.amplihack/model-tiers.toml`) | none | none | user only |
| `review.combined_small_diff` | bool | `false` | none | none | user only |
| `review.combined_diff_threshold` | integer lines, 1 to 100000 | `200` | none | none | user only |
| `governor.enabled` | bool | `false` | none | none | user only |
| `governor.max_concurrency` | integer, 1 to 64 | `4` | none | none | user only |
| `governor.reserve_points` | integer, 0 to 100 | `10` | none | none | user only |
| `governor.step` | integer, 1 to 8 | `1` | none | none | user only |
| `governor.band_pct` | integer, 0 to 50 | `10` | none | none | user only |
| `governor.eval_interval_secs` | integer seconds, 1 to 3600 | `60` | none | none | user only |
| `governor.wait_secs` | integer seconds, 0 to 86400 | `600` | none | none | user only |
| `governor.max_reading_age_secs` | integer seconds, 60 to 86400 | `3600` | none | none | user only |
| `agent.standing` | bool | `false` | none | `--standing`, `--no-standing` | user only |
| `sessions.daily_archive` | bool | `true` | none | none | user only |
| `sessions.archive_days` | integer days, 1 to 4294967295 | `3` | none | `--days` | user only |
| `sessions.archive_dest` | absolute path | (unset: `~/.amplihack/session-archive`) | none | `--dest` | user only |
| `text.routing` | `on` or `off` | `on` | `AMPLIHACK_ROUTING_TEXT` | none | user, project |
| `text.prompt_preferences` | `on` or `off` | `on` | `AMPLIHACK_PROMPT_PREFERENCES` | none | user, project |

Any other key is an error for `config set` and a diagnostic when found in a
file. A user-only key in a project file is reported and ignored.

### agent.binary

The agent CLI that recipe steps, hooks and sub-agents call back into. A
configured value is an explicit choice of yours, so it is labelled
`user_config`. It is user-only: a cloned repository must not switch the CLI
your agent steps run under, so a project file's `agent.binary` is reported and
ignored, and `config set agent.binary --project` is a usage error. The
resolver order becomes:

| # | Source | Label |
|---|--------|-------|
| 1 | `AMPLIHACK_AGENT_BINARY` that you set: untagged, carrying a tag amplihack does not recognise, or carrying a `user_config:` tag for a *different* binary | `env` |
| 2 | The CLI this process actually runs in: a live session marker such as `CLAUDECODE` or `COPILOT_CLI`, or a launcher's `session:<cli>` tag (what `amplihack claude` exports) | `session_marker` |
| 3 | `agent.binary` from the user file, else an inherited `AMPLIHACK_AGENT_BINARY` tagged `user_config:<same binary>` | `user_config` |
| 4 | What a tmux server supplied: a `tmux_server:*`-tagged value, then a session marker the server's global environment also holds | `env`, `session_marker` |
| 5 | `.claude/runtime/launcher_context.json`, then the built-in default `copilot` (a `default:*` tag is ignored) | `launcher_context`, `default` |

Rank 3 sits below the session you are actually in and above anything a tmux
server handed down. Inside tmux, a session marker counts as rank 2 only when
the server's global environment does not hold it too (or, when amplihack
launched the session, does not hold the same `AMPLIHACK_SESSION_NONCE`, a
random value each `amplihack <cli>` launch exports). When the config answers
over a marker of another CLI, `recipe run` and `agent-binary` say so on
stderr. A tmux server started from a Copilot session holds `COPILOT_CLI=1`
and gives it to every pane, so in that server a run with
`agent.binary = "claude"` configured still uses claude.
Inside `amplihack claude`, or a Claude Code session, steps run under claude
whatever `agent.binary` says.

```console
$ amplihack config set agent.binary claude
set agent.binary = "claude" in /home/alice/.amplihack/config.toml
$ amplihack agent-binary            # in a pane of a server Copilot started
claude (user_config)
$ COPILOT_CLI=1 amplihack agent-binary   # a Copilot session, outside tmux
copilot (session_marker)
$ AMPLIHACK_AGENT_BINARY=codex amplihack agent-binary
codex (env)
```

When amplihack exports a `user_config` answer to a child, it tags it:

```sh
AMPLIHACK_AGENT_BINARY=claude
AMPLIHACK_AGENT_BINARY_SOURCE=user_config:claude
```

- The tag uses the same `kind:<binary>` form as `session:` and `default:`, so
  it binds to its value. If you later set `AMPLIHACK_AGENT_BINARY=codex` by
  hand next to a stale `user_config:claude` tag, the tag no longer describes
  the value and `codex` is treated as your explicit choice (rank 1).
- A bare `user_config` tag, with no binary, binds to whatever value is next to
  it.
- This process's own `agent.binary` beats an inherited `user_config:<binary>`
  value, so a `config set` takes effect even in the panes of a tmux server
  that captured the old value, and `config list --show-origin` shows what
  runs. With nothing configured, the inherited value answers.
- Tags are bookkeeping, not a security control. Every value, tagged or not, is
  checked against the allowlist before its tag is read.
- A `user_config` answer may be written to `launcher_context.json`, unlike a
  `default` guess.

`amplihack agent-binary --shell` renders the same tag. It does so even inside a
tmux server whose global environment holds another CLI's session marker. The configured value decided the answer,
not the marker, so the tag is `user_config:<binary>` and never
`tmux_server:<marker>`:

```console
$ amplihack agent-binary --shell
env -u CLAUDECODE -u CLAUDE_CODE -u CLAUDE_CODE_SESSION_ID -u ANTIGRAVITY_CONVERSATION_ID -u GEMINI_CLI -u GEMINI_PROJECT_DIR -u CLAUDE_PROJECT_DIR -u CLAUDE_CODE_ENTRYPOINT -u COPILOT_CLI -u GITHUB_COPILOT -u GITHUB_COPILOT_AGENT -u COPILOT_AGENT -u AMPLIHACK_PARENT_RECIPE_PID -u AMPLIHACK_PARENT_RECIPE_STARTTIME -u AMPLIHACK_AUTODRIVE_STATE_DIR -u AMPLIHACK_RUN_GUIDANCE_DIRS AMPLIHACK_AGENT_BINARY=claude AMPLIHACK_AGENT_BINARY_SOURCE=user_config:claude
```

The full resolver is described in [Active Agent Binary](./active-agent-binary.md).

### agent.overflow_harnesses

The harnesses a recipe agent step may run on when its own harness cannot run
it, in order. Unset, overflow is off and steps behave as they do without this
key. With a list, a supervised Claude step that meets a usage limit with no
Claude login with room, or whose login Claude rejects, runs again from the
start on the first listed harness that has an overflow adapter, is installed
and is logged in. Codex is the one harness with an adapter; `claude` and
`copilot` are accepted names and are skipped as `no_adapter`.
[Harness overflow](./usage-limit-waits.md#harness-overflow) describes when a
step overflows, how later steps return and what is recorded. A recipe step that
names `agent_binary` or `stand_ins` does not overflow: the recipe runner sets
`AMPLIHACK_OVERFLOW_HARNESSES=off` for it.

`config set` takes a comma-separated list, matched without regard to case and
stored in lowercase as a TOML array. `off` or `none` sets the empty list. An
unknown name or a name given twice is a usage error.

```console
$ amplihack config set agent.overflow_harnesses codex
$ amplihack config get agent.overflow_harnesses
codex
$ amplihack config unset agent.overflow_harnesses
```

```toml
[agent]
overflow_harnesses = ["codex"]
```

`AMPLIHACK_OVERFLOW_HARNESSES` outranks the key. `off` or `none` in the
variable turns overflow off for one command while the key stays set. A step
that overflow has moved never exits
[`83`](./usage-limit-waits.md#a-launch-that-was-turned-away), so a caller with
stand-ins of its own sets `off`.

The key is user-only, for the reason `agent.binary` is: a cloned repository
must not choose the CLI your agent steps run under. A project file's value is
reported and ignored.

### paths.home

Where amplihack loads its framework assets, hooks and runtime state from. The
resolution order becomes:

1. `AMPLIHACK_HOME` from the environment
2. `paths.home` from the user file
3. The bundle root found by walking up from the working directory (a checkout
   or worktree with an `amplifier-bundle/` directory)
4. `$HOME/.amplihack`
5. The executable's directory

`config set` accepts only an absolute path, without `..` components, control
characters or NUL, at most 4096 bytes, naming an existing directory that you
own. If the directory is later removed or changes owner, the value is skipped
with a logged warning and the next step answers.

`paths.home` is user-only. A project file cannot set it, because the home
decides which hooks run.

```sh
amplihack config set paths.home /opt/amplihack
```

### lists.set and lists.enabled

`lists.set` chooses which installed skills and agents a tool lists to the model.
`default` selects the shared set of 30 skills and 12 agents, plus entries in
`lists.enabled`. `all` selects each tool's full inventory. The complete
framework and directory index remain available in both modes.

`lists.enabled` is a TOML array. Use directory commands to change one entry at
a time; `config set lists.enabled` is not supported:

```sh
amplihack directory enable skill:design-patterns-expert
amplihack directory enable agent:core/guide
amplihack config get lists.enabled
```

Use `skill:<leaf-name>` for a skill and
`agent:<bundle-relative-path-without-extension>` for an agent. Writes check
entries against the installed directory index. Unknown entries are rejected
before the configuration changes. Duplicate entries and entries already in
the default set are omitted. An empty array means no extensions.

Both settings are user-only. A project file cannot change them. Extensions
remain recorded in `all` mode for a later return to `default`.

Only `config set lists.set` applies the selection immediately to every tool
already installed for amplihack, including when the value is unchanged.
`config unset` and `config edit` change only the configuration; those changes
apply at the next install or update, or with `config set lists.set <value>`.
Applying a list change requires the installed framework version to match the
binary. Otherwise the command changes no configuration or tool files and
asks for `amplihack install`. List changes never refresh framework definitions
or install another tool. Start a new tool session to use
the changed lists. If one publication fails, the command exits non-zero and
reports failed and completed applications. The desired configuration remains
saved; repeat the command after correcting the problem to finish publication.

Restore the full lists with one command, without a separate install:

```sh
amplihack config set lists.set all
```

Setting `lists.set` back to `default` restores the smaller set plus saved
extensions immediately. Unsetting it selects that set for the next install
or update. Unsetting `lists.enabled` removes all explicit extensions from
the configuration. Codex's `all` mode keeps its established analyst exclusions;
explicitly enabled analyst skills are packaged in `default` mode.

For individual changes, use [`directory enable` and `directory disable`](directory-command.md#persistent-extensions).
The [how-to](../howto/choose-listed-skills-and-agents.md) covers upgrades and
the repository plugin limitation. That plugin always exposes the shared
default set and reads neither list setting.

### node.heap_consent and node.max_old_space_mb

The launcher asks once whether it may set `NODE_OPTIONS=--max-old-space-size=<mb>`
for the agent CLIs it starts. Your answer is saved as `node.heap_consent` in
the user file. The launcher reports the saved choice on every launch:

```text
ℹ NODE_OPTIONS=--max-old-space-size=32768 (saved preference). To change: amplihack config set node.heap_consent <true|false>
```

- `node.heap_consent = true` applies the limit without asking.
- `node.heap_consent = false` skips it without asking.
- Unset, the launcher asks.
- The launcher saves your answer without an `fsync`, so a crash soon after the
  first launch can lose it and the launcher asks again. `amplihack config set
  node.heap_consent` saves it durably. See
  [How files are written](#how-files-are-written).
- `node.max_old_space_mb` overrides the limit. Unset, the limit is computed
  from the machine's RAM on every launch. Values outside 8192 to
  32768 are rejected.

Both keys are user-only.

### recipe.verbose

Turns on `amplihack recipe run --verbose` by default. The flag and the config
value are combined with OR: `--verbose` always turns it on, and there is no
flag to turn a configured `true` off for one run. Use
`amplihack config unset recipe.verbose` instead.

### recipe.step_timeout

The runner records this value in seconds. No step has a time limit. When any of
the three below is set `recipe run` prints one warning line at start. The
first of these wins:

1. `--step-timeout <SECONDS>`. It is exported to the runner as
   `AMPLIHACK_STEP_TIMEOUT`.
2. `AMPLIHACK_STEP_TIMEOUT` already in the environment. It is passed on
   unchanged, and its origin is `env`.
3. `recipe.step_timeout` from the config files. It is exported as
   `AMPLIHACK_STEP_TIMEOUT`.

Unset everywhere, the runner's own default applies (agent steps have no
timeout). The config value must be at least 1; to disable timeouts for one
run, pass `--step-timeout 0`.

A usage-limit wait does not read this value: a step timeout does not cut a
wait or stop the retry after it (see
[The step timeout does not cut a wait](./usage-limit-waits.md#the-step-timeout-does-not-cut-a-wait)).

A project file can only lower this value below the user file's. When the user
file does not set it, the project value applies.

### recipe.detach

`recipe.detach = "tmux"` makes every `amplihack recipe run` start detached, as
`--detach` does: in a new tmux session with a private log. `--no-detach` runs
one in the foreground anyway. See
[Detached runs](./recipe-command.md#detached-runs).

### recipe.tmux_session_pattern

The name of the tmux session a detached run creates. `{recipe}` is the
recipe's file stem or name, `{repo}` the directory name of the git root above
the working directory, and `{ts}` the UTC time as `YYYYMMDD-HHMMSS`. The
pattern is 1 to 64 characters of letters, digits, `-` and `_` besides those
placeholders, so a session name never needs quoting.

A session name is at most 80 characters, before any `-<n>` suffix for a name
already taken. A longer one loses the end of the text before `{ts}`, so that it
keeps the launch time. If the text from `{ts}` on is over 80 characters by
itself, nothing before `{ts}` is kept and the name loses its end. A pattern
without `{ts}` loses its end.

### recipe.log_dir

Where detached runs write their logs, as `<session>.log`. Unset, it is
`~/.amplihack/recipe-logs`. The directory is created with mode 0700, and an
existing one must be yours; each log is created with mode 0600. User-only,
like every path.

### recipe.usage_limit_wait

Whether a recipe agent step that fails on a Claude usage limit waits, for
the reset, for another login with capacity, or for the login in `~/.claude`
to change, and runs once more, instead of ending the run. See the
[usage-limit wait](./profile-command.md#usage-limit-wait). With no setting
in the environment or a file, it is on. `CI=true` does not disable waits
because the delegation layer sets it for every delegated `claude -p`.
Set the option to `false` to let a limit end a step,
and that is intended: the limit result is passed up at once
(`skipped reason=disabled`) and the run is recorded as resumable with the
cause `usage_limit`. The environment variable also accepts `1` and `0`. Such
a Claude step
[exits `83` with a reason line](./usage-limit-waits.md#a-launch-that-was-turned-away).
The recipe runner sets the variable to `0` for a turn that a
[stand-in](../recipes/README.md#stand-ins-for-a-step-agent_binary-and-stand_ins)
can follow, and the stand-in then takes the step. The option also decides
whether `amplihack gemini`
[starts Gemini again](./gemini-agent-binary.md#who-retries-a-stop) after a
usage limit.

No key sets how long a wait lasts. A wait for a stated reset ends at the
reset plus 120 seconds, however far away, or sooner on room or a login change;
a wait whose limit stated no usable reset has no deadline and ends when a
login has room or the login changes. See
[A wait has no length setting](./usage-limit-waits.md#a-wait-has-no-length-setting).

`recipe.usage_limit_max_wait_secs` has been removed. A file that still sets
it gets `recipe.usage_limit_max_wait_secs: unknown key` when it loads, and the
rest of the file applies; `amplihack config set` refuses the key as unknown
(exit code `2`). `AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS` is no longer read.

```sh
amplihack config set recipe.usage_limit_wait false
```

### orchestrator.max_depth

The session-tree recursion ceiling for a new root session, replacing the
built-in default of 3. `AMPLIHACK_MAX_DEPTH` still wins over the config.

A tree that is already running keeps its sealed ceiling. Neither the
environment nor the config can raise it: a child session in a tree sealed at 2
stays at 2 even with `orchestrator.max_depth = 10` configured. See
[Session Tree Recursion Control](./session-tree-recursion-control.md).

A project file can only lower this value: the result is the smaller of the
project value and the user value (or the default, 3).

### model.force

One model id for every launch, whatever tier a step declared and whatever the
[tier mapping](./model-tiers.md) says. `AMPLIHACK_FORCE_MODEL` sets the same
thing for one run.

```sh
amplihack config set model.force claude-sonnet-5-5
```

This is the only setting that replaces a concrete `--model` already on a
launched command line. It
fires only from your own user file or your own environment, and the stderr
line names it as the origin:

```text
amplihack: model.force is set, so `claude` is launched with `--model claude-sonnet-5-5` whatever the step asked for. Unset model.force or AMPLIHACK_FORCE_MODEL to restore per-step tiers.
```

Like every other model line amplihack prints, it ends by naming the setting
that controls it, so the line and the lever cannot drift apart.

The reasoning effort of the step's tier still applies, so forcing one model
across a mixed-tier recipe does not flatten Codex effort to a single value. A
launch through the LiteLLM gateway ignores it, as it ignores tiers.

The value is validated the way `agent.binary` is: at most 128 bytes, no
control characters or whitespace, none of `/`, `\`, `;`, `$`, a backtick, `'` or `"`, not starting
with `-`, and drawn from letters, digits and `. _ [ ] @ : -`. It lands as the
argument right after `--model`, and both Codex and Claude Code have
single-token flags that bypass their sandbox, so a value that could act as
another argument is rejected rather than passed on.

User-only.

### model.tier_map

Where the [model tier](./model-tiers.md) mapping is read from.

`model.tier_map` names the mapping file. Unset, amplihack reads
`$AMPLIHACK_HOME/model-tiers.toml`, then `~/.amplihack/model-tiers.toml`.
Exactly one file is read, and its entries merge cell by cell over the mapping
that ships with amplihack. A cell the file names replaces the shipped cell
whole, so a `[codex.<tier>]` cell that names a `model` restates its `effort`.
Per-step tier overrides live in the same file, in its `[step_tiers]` table.

The file is read once per process through the same reader every other
amplihack config file uses: at most 64 KiB, regular files only, opened
non-blocking, so a FIFO, device file or directory is reported rather than
read. A symlink that resolves to a regular file is followed, exactly as
`~/.amplihack/config.toml` is; a dangling one is reported rather than taken
for "no file". A file amplihack cannot use produces one stderr line naming it
and the reason, and the shipped mapping then applies.

Both keys are user-only, like every path-valued key. A project file arrives
with a repository you may have just cloned, and these files drive amplihack's
rewriting of recipe YAML, whose steps run shell commands.

### Review keys

Whether the separate code, security and philosophy review passes of the
refactor-review phase may run as one combined pass on a small change.

- `review.combined_small_diff` turns it on. Default `false`, so the three
  passes run separately exactly as they did before the setting existed.
- `review.combined_diff_threshold` is the changed-line count at or below which
  a diff counts as small. Default `200`, accepted range 1 to 100000.

```sh
amplihack config set review.combined_small_diff true
amplihack config set review.combined_diff_threshold 120
```

Above the threshold the three passes run separately whatever the first key
says. Both keys are user-only: the review step reads them from inside the
worktree under review, so a project value would let a cloned repository decide
that its own security and philosophy passes do not run. This applies to the
refactor-review phase of a build, not to PR review.
See [Combined review for small
diffs](./model-tiers.md#combined-review-for-small-diffs).

### Governor keys

Settings for the [capacity governor](./capacity-governor.md), which decides
when `recipe run`, `claude` and `launch` may start.

| Key | Effect |
|-----|--------|
| `governor.enabled` | Turns the governor on or off. Off by default: the governor is opt-in. `AMPLIHACK_GOVERNOR` (`off`, `0`, `false`, `on`, `1`, `true`) outranks it. |
| `governor.max_concurrency` | Highest concurrency limit; the limit never goes below 1. |
| `governor.reserve_points` | Weekly points kept for coordination, recovery and review work. |
| `governor.step` | How far one rate evaluation moves the limit. |
| `governor.band_pct` | Width of the band around the sustainable rate in which the limit stays put. |
| `governor.eval_interval_secs` | Shortest time between two rate evaluations. |
| `governor.wait_secs` | Default longest wait for admission; `0` means do not wait. |
| `governor.max_reading_age_secs` | Oldest stored usage reading the governor trusts for room; a profile with an older reading is left out of the pool unless that reading shows a window exhausted with its reset still ahead, in which case it stays in the pool as exhausted. |

All eight are user-only, so a project file cannot turn the governor on or
off, or loosen it.

The Keys table lists no environment variable or flag for these keys. The
governor reads `AMPLIHACK_GOVERNOR`, `AMPLIHACK_GOVERNOR_WAIT` and
`--governor-wait` itself, because they accept values the config file does not
(`off`, `15m`). They outrank `governor.enabled` and `governor.wait_secs`, but
`config get --show-origin` does not see them and reports the file or default
the key came from.

```sh
amplihack config set governor.enabled true
amplihack config set governor.max_concurrency 2
amplihack config set governor.wait_secs 1800
```

### await.sources

Event sources that a paused recipe run can wait on, by name, beside the
built-in kinds of [Await-Answer](./await-answer.md#configured-event-sources).
Read only from the user file; in a project file the table is ignored with a
diagnostic. It is not a key of `amplihack config`; edit the file.

```toml
[await.sources.chat]
command = ["/usr/local/bin/chat-answer", "--channel", "ops"]
```

`command` is an argument list whose first element is an absolute path. It runs
with no shell, once per check, with the event params as JSON on stdin. Exit 0
means the event happened (stdout is the JSON result), exit 1 means not yet,
and any other exit is an error.

### agent.standing

Whether a session started with `amplihack claude --supervise NAME` is a
standing session. When its Claude Code process exits for any reason other
than you ending it, the wrapper relaunches it in the same pane with
`claude --continue`. See
[Keep a session running after its process exits](../howto/keep-sessions-running.md).

The value is `true` or `false`, and the default is `false`.

```sh
amplihack config set agent.standing true
```

`--standing` and `--no-standing` on `amplihack claude --supervise` override the
key for one launch. The key applies to every supervised session of the user
account; to mark one session and not another, use the flag.

The key is user-only, because it makes amplihack start agents without anyone
at the keyboard: a project-scoped `agent.standing` is reported and ignored, so
a cloned repository cannot make your sessions standing. A user file that
cannot give the key a value (unreadable, not `true` or `false`) is read as
`false`, with a warning on stderr.

### sessions.daily_archive

Whether the Claude login rotator runs its
[daily session archive](./profile-command.md#rotate-daily-session-archive),
which moves session logs older than three days out of `~/.claude/projects`.
On by default.

```sh
amplihack config set sessions.daily_archive false
```

The rotator reads the key from the user file each time a run is due, so a
change reaches a rotator that is already running. It has no environment
variable: the background rotator does not inherit the launching shell's
`AMPLIHACK_ROTATE*` variables, so a variable would not reach it. It is
user-only, because it decides whether files are removed from your home
directory; a project file's `sessions.daily_archive` is reported and ignored.

Because the run removes files, the rotator treats a user file it cannot use
as off for that day, not as the default: a file that cannot be read or
parsed, a value that is not `true` or `false`, or a file that group or
others can write. The rotator log then says
`sessions archive: cannot read sessions.daily_archive (<why>); not run`.

### sessions.archive_days and sessions.archive_dest

The days and the destination for
[`amplihack sessions archive`](./sessions-command.md#configuration),
`sessions restore` and the rotator's
[daily session archive](./profile-command.md#rotate-daily-session-archive).
A session is archived when nothing in it has been written for
`sessions.archive_days` days. Archives, the manifest and the lock go in
`sessions.archive_dest`, which must be an absolute path to a directory you
own that group and others cannot write, outside `~/.claude/projects`.
`--days` and `--dest` override the keys for one command.

```sh
amplihack config set sessions.archive_days 7
amplihack config set sessions.archive_dest /mnt/backup/claude-sessions
```

The command and the rotator read the keys from the user file each time
they start a run, so a rotator that is already running uses a new value
from its next run, and `sessions restore` looks in the directory the daily
run wrote to. They have no environment variables: a rotator keeps the
environment it was started with, so a variable exported later in a shell
would reach `restore` but not the rotator. Both are user-only; a project
file's value is reported and ignored.

As with `sessions.daily_archive`, a user file that cannot give a key a
value is not replaced by the default. The command prints
`cannot read <key> (<why>)` and exits 1, and the daily run logs
`sessions archive: cannot read <key> (<why>); not run`. A flag still works,
because the key is then not read.

### policy.deny_commands

Extra entries for amplihack's
[dangerous-command policy](./dangerous-command-policy.md), the list it writes
into Claude Code's `permissions.deny`, the Codex execpolicy rules file and the
Copilot CLI command line.

This key is set by editing the user file:

```toml
[policy]
deny_commands = ["shutdown", "systemctl stop", "docker rm -f"]
```

```console
$ amplihack config get policy.deny_commands --show-origin
shutdown, systemctl stop, docker rm -f  # user (/home/alice/.amplihack/config.toml)
```

The entries print on one line, separated by `, `; a comma is not an accepted
character in an entry, so the separator is unambiguous. `config get` prints
one value and `--show-origin` adds one trailing comment for it, not one per
entry. `config list` prints every value in TOML syntax rather than bare, so
its row reads
`policy.deny_commands = ["shutdown", "systemctl stop", "docker rm -f"]`, and
`(unset)` when the key is absent. `config set policy.deny_commands <value>`
is a usage error that names the file to edit. `config unset
policy.deny_commands` removes the key.

- Entries are added **after** the shipped defaults, in the order written, with
  duplicates removed. An entry can never remove a default; there is no
  removal mechanism for the defaults.
- The list holds at most 64 entries. A longer list is reported and ignored,
  on the same terms as a bad entry.
- Each entry is a command prefix: ASCII letters, digits and `. _ / @ = + -`,
  single spaces between 1 to 8 tokens, 1 to 128 bytes. Quotes, backslashes,
  parentheses, colons, globs, control characters and NUL are rejected, because
  each is syntax in at least one harness's rule format. One rejected entry is
  reported once and rejects the whole value, which then reverts to unset: an
  entry silently dropped from a deny list would leave a shorter list that is
  still believed. The shipped defaults live in code and are written either
  way, so a bad line here cannot switch the policy off.
- The key is user-only, because it decides what your agents may run. A project
  file's value is reported and ignored, and an insecure user file (group- or
  world-writable, or owned by somebody else) contributes no entries, while the
  shipped defaults are still written.
- On Copilot CLI the entries become command-line arguments of the launched
  process, so they are readable by every user on the host through `/proc`.
  Write short command prefixes only: a host name, a service name, a login or
  anything else you would not publish does not belong in this list. The
  shipped defaults are command names and reveal nothing; what you add is
  yours to judge. This is the same rule that keeps prompt text out of argv.

The defaults apply whether or not this key is set. Claude Code and Copilot
CLI pick a change up on the next launch; a Codex rules file is refreshed on
the next `amplihack codex`. Run `amplihack update` after changing it to
write every harness at once, and to reach the managed profiles, which only
an install refreshes.

### text.routing and text.prompt_preferences

Two switches for text that amplihack inserts into a session. Both take `on`
or `off`, default to `on`, and may be set in the user file or a project
file. With nothing set, a session receives all of this text.

- `text.routing = "off"` leaves out the routing reminder on prompt events,
  the session-start section that sends development and investigation work
  to the orchestrator, and the router lines of the launch contract. The
  contract keeps its rules on waiting and on stopping processes. The text
  that tells a nested recipe session not to start a workflow stays.
- `text.prompt_preferences = "off"` leaves out the preferences table and the
  learned-patterns line that the prompt-event hook adds. The preferences
  inserted at session start stay. A recipe step never receives this table
  on a prompt event, whatever the key says.

`AMPLIHACK_ROUTING_TEXT` and `AMPLIHACK_PROMPT_PREFERENCES` set the same
values for one launch. The hook program reads these keys with the same code
as `amplihack config get`, so the two report the same value. A value that is
neither `on` nor `off`, in the variable or in a file, leaves `on` in force:
the hook reports it once on stderr, and `config get` prints `on`. The layers
below an unknown value are not consulted.

```sh
amplihack config set text.prompt_preferences off
AMPLIHACK_ROUTING_TEXT=off amplihack claude
```

The how-to is
[Switch off the routing text and the repeated preferences table](../howto/switch-off-routing-and-preferences-text.md).

## The config command

```
amplihack config get <KEY> [--show-origin]
amplihack config set <KEY> <VALUE> [--project]
amplihack config unset <KEY> [--project]
amplihack config list [--show-origin]
amplihack config edit [--project]
amplihack config path
```

`set`, `unset` and `edit` act on the user file unless you pass `--project`.
`--project` outside a git repository is a usage error.

Every subcommand, including the read-only `get`, `list` and `path`, loads the
config, and loading the config runs the one-time
[migration](#migration-from-amplihackconfig) when a legacy file is waiting.

stdout carries only the data described below. Warnings and errors go to
stderr.

### config get

Prints the effective value of one key, as a bare value with no quotes. An
unset key prints an empty line and exits 0. An unknown key is a usage error.

```console
$ amplihack config get agent.binary
claude
$ amplihack config get agent.binary --show-origin
claude  # user (/home/alice/.amplihack/config.toml)
$ amplihack config get recipe.step_timeout

```

### config set

Validates the value, writes it, and prints what it wrote and where.

```console
$ amplihack config set orchestrator.max_depth 2 --project
set orchestrator.max_depth = 2 in /home/alice/src/myapp/.amplihack/config.toml
$ amplihack config set orchestrator.max_depth 99
error: orchestrator.max_depth: must be an integer from 0 to 32
$ echo $?
2
$ amplihack config set paths.home /opt/amplihack --project
error: paths.home: can only be set in the user file
```

`set` refuses to write a file that has a TOML syntax error, and exits 1. Fix
it with `amplihack config edit` first. Comments and formatting in the file are
kept.

Bools accept `true` and `false`. Integers are decimal.

### config unset

Removes a key from the file. Removing a key that is not set is a no-op that
exits 0.

```console
$ amplihack config unset recipe.verbose
unset recipe.verbose in /home/alice/.amplihack/config.toml
$ amplihack config unset recipe.verbose
recipe.verbose is not set in /home/alice/.amplihack/config.toml
```

### config list

Prints every key, in the order of the [Keys](#keys) table, one per line:

```text
<key> = <value>
```

Values are written in TOML syntax: strings quoted, bools and integers bare.
A key with no value prints `(unset)`. With `--show-origin`, each line gains two
spaces and `# <origin>`:

| Origin | Printed as |
|--------|------------|
| environment | `# env (AMPLIHACK_MAX_DEPTH)` |
| environment, invalid value | `# env (invalid: AMPLIHACK_MAX_DEPTH is not an integer)` |
| a file | `# project (<path>)`, `# user (<path>)`, `# legacy (<path>)` |
| built-in | `# default` |

When any file has a problem, a `Config problems:` block follows the rows. See
[Validation and diagnostics](#validation-and-diagnostics). `list` exits 0 even
when it prints problems.

```console
$ AMPLIHACK_MAX_DEPTH=5 amplihack config list --show-origin
agent.binary = "claude"  # user (/home/alice/.amplihack/config.toml)
paths.home = (unset)  # default
node.heap_consent = true  # user (/home/alice/.amplihack/config.toml)
node.max_old_space_mb = (unset)  # default
recipe.verbose = false  # default
recipe.step_timeout = 1800  # project (/home/alice/src/myapp/.amplihack/config.toml)
recipe.detach = "none"  # default
recipe.tmux_session_pattern = "amp-{recipe}-{repo}-{ts}"  # default
recipe.log_dir = (unset)  # default
orchestrator.max_depth = 5  # env (AMPLIHACK_MAX_DEPTH)

Config problems:
  /home/alice/src/myapp/.amplihack/config.toml: paths.home: can only be set in the user file; ignored
```

An invalid environment value is shown with its origin, but amplihack keeps its
existing handling of that variable: each consumer parses its own variable, as
before.

### config edit

Opens the file in `$VISUAL`, then `$EDITOR`, then `vi`. The editor is never
read from a config file. The path is passed as a separate argument, so a path
with spaces or shell metacharacters is safe.

- The parent directory is created (mode 0700) if it does not exist.
- After the editor exits, the file is validated. Any problems are printed and
  the command exits 1. The file is kept as you wrote it.

```sh
amplihack config edit --project
```

### config path

Prints the files amplihack reads:

```console
$ amplihack config path
user: /home/alice/.amplihack/config.toml
project: /home/alice/src/myapp/.amplihack/config.toml
legacy: /home/alice/.amplihack/config
```

- `project:` is the file the search found, or the file `--project` would
  create. Outside a git repository it reads
  `project: (none: not in a git repository)`.
- The `legacy:` line appears only while `~/.amplihack/config` still holds
  `node_options_consent` or `node_options_limit_mb`, that is, while a
  migration is waiting or could not complete. A legacy file that holds only
  other settings, such as `git_identity`, is not listed.

### Exit codes

| Code | Meaning |
|------|---------|
| `0` | Success. Also: `get` of an unset key, `unset` of an absent key, and `list` with problems. |
| `1` | Runtime or state error: an unreadable or unwritable file, `set` on a file with a syntax error, `edit` that leaves problems. |
| `2` | Usage error: an unknown key, an invalid value, a user-only key with `--project`, `--project` outside a git repository. |

## Validation and diagnostics

`config set` and `config unset` validate before writing. A hand-edited file is
checked every time it is read:

- **An unknown key, a bad value, or a key in the wrong file** is reported and
  that key falls back to the lower layers. The rest of the file still applies.
- **A TOML syntax error** makes amplihack ignore the whole file. The report
  gives the line and column, never the file's contents.
- **A file that is not a regular file, or is larger than 64 KiB,** is ignored
  and reported. A FIFO or `/dev/zero` cannot hang a command.

Every command that reads the config prints each problem once per process, on
stderr, and keeps running:

```text
warning: /home/alice/.amplihack/config.toml: orchestrator.max_depth: must be an integer from 0 to 32
warning: /home/alice/src/myapp/.amplihack/config.toml: TOML syntax error at line 4, column 9; file ignored
```

`config list` and `amplihack doctor` print the same problems in a
`Config problems:` block, one per line, indented by two spaces, as
`<path>: <key>: <reason>`, or `<path>: <reason>` for a whole-file problem.

Keys, values and paths taken from a file are escaped before they are printed:
control characters, DEL and bidirectional overrides are shown as escapes, and
anything longer than 200 characters is truncated.

## Trust rules

The user file is yours. The project file arrives with a repository you may
have just cloned, so it is trusted less.

- **The user file must be owned by you and not writable by group or others.**
  If it is not, its user-only keys (`agent.binary`, `paths.home`, `node.*`,
  `recipe.log_dir`, `model.*`, `review.*`, `governor.*`, `sessions.*`,
  `policy.deny_commands`) are ignored and reported. Its other keys still apply.
- **The project file never names a path, a command, an executable or the
  agent CLI.** `agent.binary` and every path-valued key are user-only.
- **The project file cannot choose a model, the tier mapping or the review
  passes.** `model.force`, `model.tier_map` and both `review.*` keys are
  user-only. A forced model becomes the argument right after `--model`;
  `model.tier_map` names the file that drives amplihack's rewriting of recipe
  YAML, whose steps run shell commands; and the review step reads the `review.*`
  keys from inside the worktree under review, so a project value would let a
  repository decide whether its own security pass runs.
- **The project file cannot change the capacity governor.** Every
  `governor.*` key is user-only.
- **`config set --project` and `config edit --project` refuse a project
  `config.toml` that is a symlink, or whose directory resolves outside the git
  repository**, and exit 1.
- **The project file can only lower `orchestrator.max_depth` and
  `recipe.step_timeout`.** The result is the smaller of the project value and
  the user value (or the default). A higher project value is ignored and
  reported:

  ```text
  warning: /home/alice/src/myapp/.amplihack/config.toml: orchestrator.max_depth: 8 is above the user value 3; a project file can only lower it
  ```

- **Environment variables still win.** A project file never overrides a
  variable you exported.

## Migration from ~/.amplihack/config

When loading the config, amplihack checks `~/.amplihack/config` for the JSON
keys `node_options_consent` and `node_options_limit_mb`. If either is present,
amplihack migrates the settings as follows.

1. It parses the JSON. A file that is not a JSON object, or has values of the
   wrong type, is reported as a config problem and left untouched. It never
   causes a crash.
2. It writes `node_options_consent` to `node.heap_consent` in
   `~/.amplihack/config.toml`, unless that file already sets
   `node.heap_consent`. If the user file already sets it, that value is kept
   and the legacy value is discarded.
3. It removes the two keys from the legacy file:
   - If the file holds nothing but `node_options_consent` and
     `node_options_limit_mb`, it is renamed to
     `~/.amplihack/config.json.migrated`.
   - Otherwise it is rewritten in place without those two keys. Every other
     key, such as the `git_identity` block, keeps its value. Whitespace and
     key order may change. The rewrite is atomic, like every other config
     write (see [How files are written](#how-files-are-written)).

Step 3 runs only after step 2 has succeeded, so the consent always exists in
at least one file. After step 3 the legacy file holds nothing amplihack reads,
so the user file is the only place the consent lives.

### When migration runs

- The migration runs on any config load. Read-only commands count: `config
  get`, `config list`, `config path`, `amplihack doctor` and every launch.
  The first of them after an upgrade may create `~/.amplihack/config.toml` and
  rename or rewrite `~/.amplihack/config`. Later loads find no legacy keys
  and write nothing.
- A legacy file with neither key, for example one that holds only
  `git_identity`, is never written and is not a config layer.

### Details

- `node_options_limit_mb` is **not** copied to `node.max_old_space_mb`. It
  only recorded the recommendation at the time it was saved; the limit is
  computed from RAM on each launch. Set
  `node.max_old_space_mb` yourself to pin a limit.
- `amplifier-bundle/tools/git-identity.sh` reads a `git_identity` block from
  JSON files. It checks `$AMPLIHACK_CONFIG`, `$HOME/.amplihack/config`,
  `$AMPLIHACK_HOME/config` and `$AMPLIHACK_HOME/.amplihack/config`. Only
  `$HOME/.amplihack/config` is migrated, and the migration keeps its
  `git_identity` block where the script looks for it. amplihack never reads or
  writes the other three paths.
- If step 2 or step 3 fails, for example because `$HOME` is read-only, the
  remaining legacy keys are still read as the `legacy` layer. The migration
  is retried on the next load and a config problem is printed until it
  succeeds. Your consent is never lost:

  ```console
  $ amplihack config get node.heap_consent --show-origin
  true  # legacy (/home/alice/.amplihack/config)
  ```

- `config set node.heap_consent` and `config unset node.heap_consent` run
  the migration first. If the legacy keys cannot be removed, the command
  exits 1 without changing anything. Otherwise the legacy layer would serve
  the old consent again after an `unset`, or migrate it back on the next load.
- Apart from the migration, nothing writes the JSON file.

## Where the effective config is reported

- **`amplihack doctor`** prints an `Effective config` section with the same
  rows as `config list --show-origin`, followed by any `Config problems:`.
  The section is informational: it never makes `doctor` fail. See
  [amplihack doctor](./doctor-command.md).
- **`amplihack recipe run`** adds `agent_binary`, `agent_binary_source` and
  `amplihack_home` to both its `early` and `final`
  `amplihack.recipe.log_pointer` events, so a run's log records which CLI it
  used and why:

  ```text
  amplihack.recipe.log_pointer {"schema_version":1,"event":"early","run_id":"5b60657b-76ef-4f49-8a22-8b89ed75f43e","recipe_name":"default-workflow","cwd":"/home/alice/src/myapp","worktree":"/home/alice/src/myapp","branch":"main","runner_path":"/home/alice/.local/bin/recipe-runner-rs","agent_binary":"claude","agent_binary_source":"user_config","amplihack_home":"/home/alice/.amplihack","timestamp":"2026-06-12T03:55:11Z"}
  ```

  See [Recipe Run Correlation](./recipe-run-correlation.md#pointer-event-schema).

## How files are written

- Writes are atomic: a temporary file with a random name in the same
  directory, set to mode 0600 before anything is written, synced, then
  renamed over the target. A reader never sees a half-written file.
- One write is not synced: the launcher's save of `node.heap_consent` on the
  first launch. It is still atomic and 0600, but skips the `fsync`, which took
  9.76 s on a host under write load and delayed claude's start. If a crash
  loses it, the next launch asks again. `config set`, `config unset` and the
  migration from `~/.amplihack/config` all sync. `config edit` hands the file
  to your editor, which decides how it is written. See
  [Config Write Durability](../concepts/config-write-durability.md).
- The user file is created with mode 0600. A new `~/.amplihack` is created
  with mode 0700; an existing one that you own loses group and other access.
  Your own permission bits are never widened.
- An existing project `.amplihack/` directory is never chmodded.
- If the target is a symlink, amplihack writes the file it points to and keeps
  the symlink. A dotfiles setup that links `~/.amplihack/config.toml` into a
  repository keeps working.

## Related

- [AMPLIHACK_* Environment Variable Audit](./amplihack-env-vars.md) — Every `AMPLIHACK_*` name in the code, classified, with its config key where one exists
- [Environment Variables](./environment-variables.md) — What each variable does
- [Active Agent Binary](./active-agent-binary.md) — The full agent-binary resolver, including the `user_config` layer
- [amplihack doctor](./doctor-command.md) — The `Effective config` section
- [Model Tiers](./model-tiers.md) — What the `model.*` and `review.*` keys control: the tier vocabulary, the per-harness mapping, precedence and the run-summary section
- [Capacity Governor](./capacity-governor.md): What the `governor.*` keys control
- [Memory Configuration Consent](../features/memory-consent-prompt.md) — The NODE_OPTIONS prompt whose answer `node.heap_consent` stores
- [Config Write Durability](../concepts/config-write-durability.md): Why the launcher's consent save skips the `fsync` that other config writes perform
- [Dangerous Command Policy](./dangerous-command-policy.md): The policy list `policy.deny_commands` adds to, and the files each harness receives
