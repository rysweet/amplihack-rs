# agy Agent Binary Reference

`agy`, Google's Antigravity CLI, is an agent binary on a par with `codex` and
`gemini` (issue #3827). This page says how amplihack resolves it, starts it,
gives it a prompt, its hooks, its skills and its agents, and reads its limit
stops. The flags are those of agy 1.6.1, read from `agy --help` (frozen in
`crates/amplihack-cli/src/commands/launch/fixtures/agy-help-1.6.1.txt`).
Everything else comes from the
[Antigravity documentation](https://antigravity.google/docs/cli/headless), or
from agy 1.6.1 itself where [the two differ](#where-agy-161-differs-from-its-documentation).

amplihack never installs agy. `amplihack agy` runs the `agy` it finds on
`PATH`. It stores no credential, and never reads, lists, copies or watches
agy's sign-in.

## Resolution

Each layer of [Active Agent Binary](active-agent-binary.md) can name `agy`:

| Layer | Names agy when |
|---|---|
| `AMPLIHACK_AGENT_BINARY` | the value is `agy` |
| `agent.binary` setting | the value is `agy` |
| Session marker | `ANTIGRAVITY_CONVERSATION_ID` is in the environment |
| `amplihack agy` | the children it starts carry `AMPLIHACK_AGENT_BINARY=agy`, tagged `session:agy` |

The marker comes after the Claude Code markers and before the Gemini ones.

## Launch

`amplihack agy -- <arguments>` starts agy in the current directory. Recipe
agent steps, auto-mode and auto-drive reach agy through the same path, so
these rules apply to them too:

| Caller passes | agy receives |
|---|---|
| `-p`, `--print` or `--prompt` with text, or the runner's `-p <pointer sentence>` | the same flag and a pointer to a private 0600 copy, with `--add-dir <private folder>` |
| a prompt with no `--dangerously-skip-permissions` and no `--mode` | `--dangerously-skip-permissions` as well |
| `--add-dir`, `--model`, `--effort` | unchanged |
| any launch that is not an agy subcommand, with amplihack installed | `--add-dir ~/.amplihack/.claude` as well, for [skills and agents](#skills-and-agents) |
| anything after `--`, and an agy subcommand | unchanged |

`--dangerously-skip-permissions` is agy's documented flag for a run with no one
to answer a permission request. Without it agy refuses the tool and still exits
0, so a step would look finished. A caller's own permission flag or `--mode` is
never replaced.

agy prints its reply on stdout, which amplihack leaves alone. A second prompt
flag stops the launch.

### Prompt and system-prompt text

The private copy holds amplihack's routing contract, a `---` line, the task,
and the run's operator guidance if there is any. The contract is the text
Claude Code gets through `--append-system-prompt-file`; the same opt-out
(`AMPLIHACK_NO_SYSTEM_PROMPT_APPEND=1`) and `text.routing` setting apply. agy
has no flag for a system-prompt file. The copy is removed when agy exits. A
prompt file the launcher cannot read is passed on unchanged, with a warning.

## Hooks

agy reads hooks from the `.agents/hooks.json` of its workspace. amplihack owns
one key in that file, `amplihack`, and keeps every other key.

| Who writes | File | When |
|---|---|---|
| `amplihack agy` | `.agents/hooks.json` at the root of the git checkout, or in the starting folder outside one | before every launch that runs an agent |
| `amplihack agy` | the same file in a private folder, passed with `--add-dir` | instead, when git does not ignore the workspace file |
| `amplihack install`, repo-local scope | `.agents/hooks.json` at the root of the checkout | when `agy` is on `PATH` and git ignores the file |

A launch does not depend on an install, and `amplihack install` in its global
scope writes nothing for agy. agy's
[hooks page](https://antigravity.google/docs/hooks) also names a global file,
`~/.gemini/config/hooks.json`. amplihack neither reads nor writes it, because
no live agy has been seen to load it; [#4021](https://github.com/rysweet/amplihack-rs/issues/4021)
is the follow-up.

The entry names this machine's hooks binary, so a launch leaves no change that
a recipe would commit:

- When amplihack creates the workspace file inside a git checkout, it adds the
  file to the checkout's `info/exclude`. It does the same for an untracked
  file that holds only amplihack's entry, which a launch leaves when the folder
  becomes a repository afterwards.
- Any other file that git does not ignore, because the repository tracks it or
  it holds hooks of the user's, is left as it is. The hooks then go into the
  private folder, which is removed when agy exits. agy runs them beside the
  workspace's own hooks. If such a file already holds amplihack's entry, those
  hooks can run twice.
- An agy subcommand that takes no `--add-dir`, such as `agentview`, starts
  without amplihack's hooks in such a repository, with a warning.

There is one file for a checkout because agy also loads the root's file when it
starts in a folder below, and runs the hooks of every file it loads, even when
two files use the same hook name.

The write takes a lock, replaces the file by a rename and reads it back. It is
refused when `.agents` or the file is a link, or when the file is not a JSON
object. The launch then goes on without amplihack's hooks, in headless mode
too, and prints one line on stderr that starts
`amplihack: warning: agy starts without amplihack's hooks` and gives the
reason. It does the same when no hooks binary is found, or when the binary's
path holds a character that is unsafe in a hook command; the line then names
`amplihack install`, which puts the hooks in place.

The entry in a checkout stays after agy exits, because another launch in the
same checkout may be using it. `amplihack uninstall` leaves it, and its hooks
then name a missing binary; agy goes on when a hook cannot run.

Each hook runs `env AMPLIHACK_HOOK_PROTOCOL=agy <amplihack-hooks> <subcommand>`.

| amplihack hook | Event | Notes |
|---|---|---|
| `session-start` | `SessionStart` | added context is an `injectSteps` system message |
| `pre-tool-use` | `PreToolUse` | `run_command` is checked as `Bash`, `write_file` as `Write`, `edit_file` as `Edit`, `read_file` as `Read`; a refusal is `{"decision":"deny","reason":…}` |
| `post-tool-use` | `PostToolUse` | added context and operator guidance are appended to the tool's result with `overwriteResult` |
| `stop` | `Stop` | a request to go on (lock mode) is `{"decision":"continue","reason":…}` |

agy runs the tool when a hook exits non-zero. A `PreToolUse` check that cannot
run, or an event that names no tool, is therefore answered with a refusal and
exit 0. A hook binary that cannot start at all, or one that times out, does not
stop the tool. A shell call in which the check finds no command runs, and the
hook says so in one line on stderr.

A recipe step whose hooks were put in place is recorded as having a hook, so
guidance sent with `amplihack recipe guide` while it runs reaches it at its next
tool call. If none of its hooks runs, `recipe guide` says that the step is
[not yet confirmed](recipe-cli-reference.md#guidance-for-a-running-step).

agy starts a hook in the folder holding its hooks file. amplihack's hooks move
to the event's `cwd` first, so their checks and state files are about the
session's folder.

### What was seen on a live agy

Checked on 2026-12-22 with agy 1.6.1, `amplihack agy -p` and the hooks binary
of this change, once with the workspace file and once with a tracked file and
the private folder. All four hooks ran each time.

| Seen | Result |
|---|---|
| a `git commit` with the flag that skips the commit hooks, in a scratch repository | refused by `pre-tool-use`; no commit was made |
| `cat` of a file | ran |
| added context from `post-tool-use` | reached the model through `overwriteResult` |
| argument names of a `run_command` event | `CommandLine`, `WaitMsBeforeAsync`, `toolSummary` |
| argument names of the file tools | `Path`; `Content` and `Overwrite` for `write_file`; `Target` and `Replacement` for `edit_file` |

The recorded shell event is a fixture of
`bins/amplihack-hooks/tests/agy_native_protocol.rs`, which feeds it to the real
hook binary. No automated test starts agy.

### Hooks with no agy equivalent

| amplihack hook | Claude Code event | What its absence changes |
|---|---|---|
| `workflow-classification-reminder`, `user-prompt-submit` | `UserPromptSubmit` | A prompt typed in an interactive session gets no routing reminder. A headless launch has the routing contract in its prompt. |
| `session-stop-event` | `SessionEnd` | A session that joined a Signal channel does not leave it when it ends. |
| `pre-compact` | `PreCompact` | The conversation is not exported before agy compacts it. |
| `limit-resume` | `StopFailure` (background) | A session stopped by a usage limit is not woken inside the session at the reset. |
| `move-resume` | `Stop` (background) | No login move is resumed inside a running session. |

agy's transcript is not a Claude transcript, so its path is not read. Power
steering and reflection, which read it, let an agy turn end; lock mode works.
`AMPLIHACK_EXTRA_HOOKS_FILE` hooks are written for Claude Code and are not
applied to an agy step.

## Skills and agents

`amplihack agy` adds the installed framework, `~/.amplihack/.claude`, to agy's
workspace. Its `.agents/skills.json` and `.agents/agents.json` are agy
[discovery manifests](https://antigravity.google/docs/customization-discovery)
that name the skills and agents on the user's `lists.set` and `lists.enabled`
settings, nested skills included. Each launch brings them up to date. Nothing
is copied, and nothing is written in the user's checkout for them.

agy gives all skills, agents and MCP tools 20,000 tokens for their
descriptions together. With `lists.set = "all"` it may show some by name only.

What has no equivalent:

- Slash commands. agy makes one from each skill, so `/default-workflow` works
  in an interactive session. amplihack's own command files
  (`/amplihack:lock` and the rest) are not delivered.
- `@path` includes in an agent's text. agy shows the line as it is and does not
  read the file in.

## Model tiers

The shipped `agy` column has no cells, so each tier runs agy's own default
model and the record names `agy` and the tier. An `[agy.<tier>]` cell reaches
agy as `--model` and `--effort`. See [model tiers](model-tiers.md).

## Limit stops

When a headless turn ends on a model error, agy prints one `AGY_ERROR: {…}`
line on stderr and exits 3. `amplihack agy` passes stderr on, reads that line,
and for a quota stop prints one line of its own,
`agy usage limit (<kind>): <message> · resets <UTC instant>`, which the limit
readers shared by every harness recognise.

| agy error | Limit kind | Reset |
|---|---|---|
| a quota stop that names credits | credits | none |
| a quota stop that names a spend or spending cap | spend | none |
| a quota stop that names a weekly window | weekly | the one the report states, if any |
| any other quota stop | session | the one the report states, if any |
| a capacity shortage, or a stop agy marks retryable, with no reset | not a limit | |
| every other error | not a limit | |

A quota stop is a `RESOURCE_EXHAUSTED` status, a code of 429, or one of agy's
own phrases such as `Usage limit reached`.

These shapes come from agy 1.6.1's release notes and message texts. No live
quota stop was seen. The documentation names no keys for the report, so
amplihack accepts several spellings of each.

The recipe runner's own retry of a 429 is left as it is: `amplihack agy` does
not start agy again after a short stop, as `amplihack gemini` does
([#4022](https://github.com/rysweet/amplihack-rs/issues/4022) is the follow-up,
for when a real stop has been recorded). An
auto-drive run waits for the stated reset, for guidance or for the owner's
stop. It does not watch agy's sign-in, so a new login does not end the wait.
`agy` is not a value of `agent.overflow_harnesses`.

No usage record is written to `agent-usage.jsonl` for an agy step.

## Where agy 1.6.1 differs from its documentation

| Subject | Documentation | agy 1.6.1 |
|---|---|---|
| Sign-in storage | the OS keyring | With no desktop keyring, agy uses a file store when it detects an SSH session (`SSH_CONNECTION` set) and otherwise stops with `authentication required`. amplihack does not set that variable. |
| Hook environment | no variable is listed | Hooks get `ANTIGRAVITY_CONVERSATION_ID`. |
| Hook working directory | not stated | A hook starts in the `.agents` folder its file is in. |
| Hooks of an added folder | not stated on the hooks page | `.agents/hooks.json` in a folder passed with `--add-dir` is loaded. |
| Paths in a workspace manifest | absolute and `~` paths work | A path outside the folder holding the manifest is refused (`escapes workspace` in agy's log), and a linked skill whose target is outside is skipped. |
