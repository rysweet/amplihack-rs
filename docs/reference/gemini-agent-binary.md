# Gemini Agent Binary Reference

`gemini` is an agent binary on a par with `codex`. This page
says how amplihack resolves it, starts it, gives it a prompt and the
system-prompt text, and delivers its hooks. The flags and payloads are those
of Gemini CLI 0.74.0, read from its `gemini --help` (frozen in
`crates/amplihack-cli/src/commands/launch/fixtures/gemini-help-0.74.0.txt`)
and the documentation in its npm package.

The model ids and the shapes of Gemini's JSON result and stop report are read
from the released source at the v0.74.0 tag, not from a live run. The lines
that decide them are frozen, with the archive's checksum, in
`fixtures/gemini-models-0.74.0.ts.txt` and
`fixtures/gemini-json-output-0.74.0.ts.txt`, and tests check the shipped ids
and the parser's inputs against them. `fixtures/gemini-result-0.74.0.json`
and `fixtures/gemini-quota-stop-0.74.0.stderr` are a result and a stop built
by those lines, serialised by Node's own `JSON.stringify(output, null, 2)`;
their counts and the server's sentence in the stop are stand-ins.

amplihack never installs the Gemini CLI. `amplihack gemini` runs the
`gemini` it finds on `PATH`, and stores no credential.

## Resolution

Each layer of [Active Agent Binary](active-agent-binary.md) can name
`gemini`:

| Layer | Names gemini when |
|---|---|
| `AMPLIHACK_AGENT_BINARY` | the value is `gemini` |
| `agent.binary` setting | the value is `gemini` |
| Session marker | `GEMINI_CLI` (set for Gemini's shell tool) or `GEMINI_PROJECT_DIR` (set for Gemini's hooks) is in the environment |
| `amplihack gemini` | the children it starts carry `AMPLIHACK_AGENT_BINARY=gemini`, tagged `session:gemini` |

The Gemini markers come after `CLAUDECODE`, `CLAUDE_CODE` and
`CLAUDE_CODE_SESSION_ID` and before `CLAUDE_PROJECT_DIR`. Gemini also sets
`CLAUDE_PROJECT_DIR` for its hooks, so a later position would read a Gemini
hook as Claude. A Claude Code session started inside Gemini still answers
`claude`.

## Launch

`amplihack gemini [-- <args>]` rewrites the arguments the recipe runner
sends every agent that is neither Claude nor Codex:

| Caller passes | Gemini receives |
|---|---|
| `--add-dir D` | `--include-directories D`, after the other flags |
| `-p <text>` or the runner's `-p <pointer sentence>` | `-p` and a pointer to a private 0600 copy |
| `-p` with no approval choice | `--approval-mode yolo` as well |
| `-p` with no `--skip-trust` and no `GEMINI_CLI_TRUST_WORKSPACE` | `--skip-trust` as well, whatever the approval mode |
| `--model M` | unchanged |
| anything after `--`, and an interactive launch | unchanged, apart from `--add-dir` |

`--approval-mode yolo` gives a step the trust a Codex step
(`danger-full-access`) or a Claude step (`--dangerously-skip-permissions`)
gets. `--skip-trust` is needed because Gemini 0.74.0 turns folder trust on
by default and stops a headless run in a folder it has not been told to
trust. The two are decided apart. `--approval-mode yolo` is not added when
the caller passed `--approval-mode`, `-y` or `--yolo`. `--skip-trust` is
added beside any approval mode, and is left out only when
`GEMINI_CLI_TRUST_WORKSPACE` is set or the caller passed `--skip-trust`.

Recipe agent steps and auto-drive reach Gemini through the same path:
`AMPLIHACK_AGENT_BINARY=gemini` makes the runner start `amplihack gemini`.
An auto-mode turn (`amplihack gemini --auto`) does the same: auto-mode
passes `--approval-mode yolo` to the nested `amplihack gemini`, which still
adds `--skip-trust`.

## Prompt and system-prompt text

Gemini reads files only inside its workspace, so the runner's prompt file is
never handed over. The launcher writes a private copy in a 0700
`amplihack-prompt-*` directory, adds that directory with
`--include-directories`, and removes it when Gemini exits. The copy holds:

1. amplihack's routing contract, the text Claude Code gets through
   `--append-system-prompt-file` (the same opt-out,
   `AMPLIHACK_NO_SYSTEM_PROMPT_APPEND=1`, and the same `text.routing`
   setting apply);
2. a `---` line, then the task;
3. the run's operator guidance, if there is any.

`GEMINI_SYSTEM_MD` is not used: it replaces Gemini's own system prompt,
including its tool rules.

Gemini's file reader shortens every line longer than 2,000 characters. A
line longer than 1,900 is split in the copy, each piece but the last ending
with ` ⏎`, and a note at the top says so. No text is dropped. A prompt file
the launcher cannot read is passed on unchanged, with a warning.

## Hooks

Gemini takes hooks from its settings files and from the extensions in its
home folder. Each launch gets a private home (0700, named
`gemini-home-<pid>-…`, in the `runtime/` directory of the amplihack home) and
names it in `GEMINI_CLI_HOME` for the child only. It holds:

- a link to each entry of `~/.gemini`, and to `~/.env` and `~/.agents` when
  they exist, so the user's login, settings, sessions and extensions are in
  use;
- one extension, `amplihack-launch-hooks`, with amplihack's hooks.

amplihack adds nothing of its own to `~/.gemini`, and reads and copies no
credential. Gemini saves some files (its login, `settings.json`,
`projects.json`) by renaming a new file into place, which replaces the link.
When the launch ends, amplihack moves those files to `~/.gemini`, where Gemini
would have saved them. If another session saved the same file later, the later
one stays. The private home is then removed. If amplihack was killed before it
could do this, the next `amplihack gemini` does it, once the Gemini process
that launch started has also gone. The home records that process in
`gemini-child`, with its start time, so a later process given the same id
does not keep the home. A launch killed in the moment between starting Gemini
and writing that record leaves a home the next launch may remove while that
Gemini still runs.

`AMPLIHACK_GEMINI_USER_HOME` records the home that Gemini would have used
without amplihack. A launch made from inside a Gemini session links to that
home, because the outer session's private home may be removed first.

The system settings file is not used for this. Gemini 0.74.0 skips one that
root does not own, even when `GEMINI_CLI_SYSTEM_SETTINGS_PATH` names it.

A launch goes on without amplihack's hooks, in the user's own home, in these
cases. Except for the subcommands, it prints `amplihack: warning: amplihack
hooks not added to this Gemini launch: …`.

| Case | Reason |
|---|---|
| The caller passed `-e` or `--extensions` | That list decides which extensions run. |
| `--sandbox`, `-s` or `GEMINI_SANDBOX` is set | The sandbox cannot reach the hooks binary. |
| `gemini extensions`, `mcp`, `skills`, `hooks` or `gemma` | They manage the user's own folder and run no agent. |

Gemini's own controls still apply, and amplihack does not see them. The hooks
do not run when `hooksConfig.enabled` is `false`, when an administrator has
switched extensions off, or when `security.allowedExtensions` is set.

An extension uninstalled from inside a session stays in `~/.gemini`. Use
`gemini extensions uninstall` outside a session.

Each hook runs `env AMPLIHACK_HOOK_PROTOCOL=gemini <amplihack-hooks> <subcommand>`.
`amplihack-hooks` maps Gemini's payload to amplihack's, and its answer back
to the fields Gemini documents for the event. A `BeforeTool` check that
cannot run refuses the tool (`{"decision":"deny",…}`, or exit 2 when even
that cannot be written), as under the Codex protocol.

| amplihack hook | Claude Code event | Gemini event | Notes |
|---|---|---|---|
| `pre-tool-use` | `PreToolUse` | `BeforeTool` | `run_shell_command` is checked as `Bash`, `write_file` as `Write`, `replace` as `Edit`, `read_file` as `Read` |
| `post-tool-use` | `PostToolUse` | `AfterTool` | added context and operator guidance go in `hookSpecificOutput.additionalContext` |
| `workflow-classification-reminder`, `user-prompt-submit` | `UserPromptSubmit` | `BeforeAgent` | in that order |
| `stop` | `Stop` | `AfterAgent` | a request to go on (lock mode) is `decision: deny` with the next prompt as `reason` |
| `session-start` | `SessionStart` | `SessionStart` | |
| `session-stop-event` | `SessionEnd` | `SessionEnd` | Gemini does not wait for it |
| `pre-compact` | `PreCompact` | `PreCompress` | |

Gemini's session file is not a Claude transcript, so its path is not read,
as for Codex. Power steering and reflection, which read the transcript,
therefore let a Gemini turn end; lock mode works.

### Hooks with no Gemini equivalent

| amplihack hook | Claude Code event | What its absence changes |
|---|---|---|
| `limit-resume` | `StopFailure` (background) | Gemini has no event for a turn that ended on an API error and runs no hook in the background to wake a session. A Gemini session that stops on a usage limit is not woken inside the session when the limit resets. |
| `move-resume` | `Stop` (background) | No login move is resumed inside a running Gemini session. |
| Copilot's stop handler | Copilot `agentStop` | Copilot only; not applicable. |

Gemini has no subagent-stop event, and amplihack registers none for any
host. The `AMPLIHACK_EXTRA_HOOKS_FILE` hooks are written for Claude Code and
are not applied to a Gemini step; the launch names the step as launched
without them, as for Codex.

When the Gemini process runs under GitHub Actions (`GITHUB_SHA` set), Gemini
removes every variable outside its allow list from a hook's environment,
`AMPLIHACK_*` included. The hooks still run, but without the recipe step's
variables they cannot deliver operator guidance to a running step.

## Model tiers

The shipped `gemini` column maps `strong` to `gemini-2.5-pro`, `standard` to
`gemini-3.5-flash` and `fast` to `gemini-3.1-flash-lite`. A step's tier reaches
Gemini as `--model <id>`, and its line in `model-tiers.jsonl` names the
`gemini` column and the tier. Gemini CLI has no reasoning-effort control, so
none is written. See [model tiers](model-tiers.md).

Each id is the constant Gemini CLI 0.74.0 defines for its class:
`DEFAULT_GEMINI_MODEL`, `BASE_GEMINI_FLASH_MODEL` and
`BASE_GEMINI_FLASH_LITE_MODEL`. `strong` is a generation behind `standard`
because every newer pro model in 0.74.0 (`gemini-3-pro-preview`,
`gemini-3.1-pro-preview`) is a preview, reachable only by an account with
preview access. An instance that has it sets its own `[gemini.strong]` cell.

## Limit stops

Under `-o json` Gemini CLI reports a stop on stderr as pretty-printed JSON,
`{"session_id", "error": {"type", "message", "code"}}`, after it has retried
a 429 itself. In 0.74.0 the report carries no `[ERROR] ` prefix: the
listener that adds one is removed before the stop is reported, so Gemini's
fallback listener prints the object bare. amplihack reads the last JSON
object with an `error` object that opens a stderr line, with or without that
prefix. `amplihack gemini` reads `error.type` and
`error.message` from that report and, for a quota stop, prints one line of
its own that the limit readers shared by every harness recognise:

| Gemini error | Limit kind | Reset |
|---|---|---|
| `TerminalQuotaError` or `RetryableQuotaError` whose message names a spend or spending cap | spend | none |
| any other `TerminalQuotaError` or `RetryableQuotaError`, such as the daily quota | session | the relative reset the message states, if any (see below) |
| a server capacity shortage that states no reset | not a limit | |
| every other error | not a limit | |

### Who retries a stop

The report names the HTTP status, `"code": 429` for every quota stop, and
the recipe runner retries a failed Gemini step whose output holds `429` as a
status (as in `"code": 429`) or `rate limit`, five times over about 25
minutes by default. It reads Claude Code and Copilot steps the same way, and a
Codex step by the error that closes its run. It cannot tell a
quota that lifts in hours from a 429 that lifts in seconds. So a run whose
agent binary is `gemini` sets `AMPLIHACK_RATELIMIT_MAX_RETRIES=0` for the
runner, with `AMPLIHACK_RATELIMIT_RETRIES_TAKEN_OVER=1` beside it, and
`amplihack gemini`, which reads the report, takes the retry over for the
stops that are short-lived:

| Stop | What `amplihack gemini` does |
|---|---|
| a server capacity shortage that states no reset | starts Gemini again |
| a stated reset of at most five minutes (Gemini CLI's own ceiling), such as `Please retry in 34.07s` | waits at least until the reset, then starts Gemini again |
| a `RetryableQuotaError` that states no reset | starts Gemini again |
| a spend stop, or a stated reset over five minutes | nothing: the step fails at once and the limit line decides what follows |
| every other error | nothing |

With the usage-limit wait off (`AMPLIHACK_USAGE_LIMIT_WAIT=0` or
`recipe.usage_limit_wait = false`), a stop that is a usage limit is not
started again: the launch fails at once with its limit line. Every quota stop is
one, except a capacity shortage that states no reset, which is still started
again. A capacity shortage that states a reset, such as
`MODEL_CAPACITY_EXHAUSTED` with `Please retry in 20s`, is a usage limit. The
recipe runner sets the variable for a turn that a
[stand-in](../recipes/README.md#stand-ins-for-a-step-agent_binary-and-stand_ins)
can follow, so the failed launch passes the step to that stand-in.

Who retries follows the program of the run, not of the step. A step that names
`agent_binary: gemini` in a run on another program is not taken over by
`amplihack gemini`: on its last entry the runner retries it as above. In a run
on Gemini, the last entry of a step on another program gets no runner retry,
because the zero is set for the whole run. A turn that a stand-in can follow is
not retried by the runner in either run.

The bounds are the runner's: at most five relaunches, waiting 60s, 120s,
240s, 480s and 600s, or longer to reach a stated reset.
`AMPLIHACK_RATELIMIT_BASE_DELAY_SECS` and `AMPLIHACK_RATELIMIT_MAX_DELAY_SECS`
change the delays as they do the runner's. A launch that printed an answer
is not started again. A signal ends the wait.

Stdin does not stop a relaunch, and no timer decides what a step is
given. The pinned runner pipes stdin only to `claude`, `launch` and
RustyClawd steps, so a `gemini` step inherits the stdin of whoever started
`amplihack recipe run`: input the runner never meant for the step. Gemini's
`-p` reads stdin as well as its argument, so `amplihack gemini` settles what
every launch gets before the first one:

| amplihack's stdin | What each launch gets |
|---|---|
| a terminal, `/dev/null` or an empty file | the same stdin |
| a non-empty regular file | the file, reopened from the offset it had; it is not read into memory |
| a pipe or a socket | no stdin; stderr says `stdin is a pipe or socket; Gemini is started with no stdin (set AMPLIHACK_GEMINI_STEP_STDIN=read to give it what arrives there)` |
| a pipe or a socket, with `AMPLIHACK_GEMINI_STEP_STDIN=read` | what the pipe gave, read to its end before the first launch |

The opted-in read takes at most 8 MiB. A pipe that gives more stops the
step before Gemini starts, and the error says `more than 8388608 bytes
arrived on stdin`. The opted-in read has no deadline: a producer that keeps the
pipe open and writes nothing more (`sleep infinity | amplihack recipe run …`)
holds the step, as it would hold Gemini's own read of stdin. A producer that
writes without end (`yes | …`) reaches the 8 MiB limit and stops the step
with that error. Set the switch only for a producer that ends. When the relaunches run out, the step fails with the
last stop, and with its limit line for a quota stop.

Only one layer retries. An operator who sets
`AMPLIHACK_RATELIMIT_MAX_RETRIES` keeps the runner's retry with that count,
and `amplihack gemini` then starts nothing again; `0` stops the step on its
first stop. A nested `amplihack recipe run` on another binary inherits the
pair, recognises the zero as amplihack's and removes both, so its runner
keeps its retry. A value changed after amplihack set it is the operator's.

Gemini states a reset only as a time from its stop, after one of three
phrases:

- `Suggested retry after 3600s.`: what Gemini CLI appends to the server's
  message when the response carries a `RetryInfo` delay
  (`packages/core/src/utils/googleQuotaErrors.ts`). A delay over five
  minutes makes the stop a `TerminalQuotaError`.
- `Please retry in 34.07s` (or `250ms`): the server's text, which Gemini CLI
  reads when there is no `RetryInfo` and passes on unchanged.
- `Your quota will reset after 2h30m15s.`: the server's text for an
  exhausted quota.

The first of these whose time parses is the reset. Seconds and
milliseconds round up to whole seconds.

Gemini CLI raises a server capacity shortage as a `TerminalQuotaError` so
that it can fall back to another model. Treating it as not a limit of the
account is amplihack's choice: a message with Gemini's capacity words
(`exhausted your capacity`, `capacity exceeded`,
`MODEL_CAPACITY_EXHAUSTED`) that states no reset fails the step as an
ordinary error, after the relaunches in [Who retries a stop](#who-retries-a-stop).
Gemini also raises a capacity stop from the response's
`ErrorInfo` reason with the server's message, which need not contain those
words. The JSON report carries only the error's type, message and code, so
such a stop reads as a session limit.

A relative reset means nothing to a later reader, so the line ends with
the instant it comes to, counted from when Gemini exited, as
`· resets 2026-10-18T17:30:15Z` (UTC), so that a reader later on gets the same
instant. A spend stop's line has none. A relative reset longer than seven
days, or one that does not parse, gives no reset; none is guessed.

What reads the line:

| Reader | What it does with a Gemini stop |
|---|---|
| The recipe runner's verdict | Classes the run `usage_limit` and quotes the instant (`it resets 2026-10-18T17:30:15Z`). The marker carries it as `limit_resets_at`. |
| The auto-drive goal loop | After two turns fail on the same stop before the agent starts, waits until the stated reset comes, the Gemini login (`~/.gemini/oauth_creds.json`) changes, guidance arrives or the owner stops the run. See [Waits after a repeated pre-agent failure](autodrive-goal-loop.md#waits-after-a-repeated-pre-agent-failure). |
| The step itself | Nothing. A Gemini step is not supervised, as a Copilot step is not: it does not wait inside the step and does not overflow to another harness. Outside auto-drive, the run ends with the verdict above, and the operator resumes it after the reset. |

`gemini` is not a value of `agent.overflow_harnesses`: no overflow adapter
exists for it. The recipe classifier's generic 429 phrases
(`api error: 429`, `429 too many requests`, `rate_limit_error`,
`rate limit exceeded`) are unchanged. Gemini's own report matches none of
them, so a Gemini stop is never retried as a transport fault of the whole
run; its short-lived stops are retried inside the step, as above. Gemini's workspace-credits
stop (`INSUFFICIENT_G1_CREDITS_BALANCE`) does not reach the JSON report by
name, so it is read as a session stop rather than a credits one.

## Output and usage record

A headless launch (`-p`) with no `-o` or `--output-format` of the caller's
own gets `--output-format json`. amplihack reads Gemini's JSON result and
prints only its `response` on stdout, so a recipe step's answer is plain
text, as for the other binaries. Gemini's stderr is passed on line by line.
Output that is not Gemini's JSON is passed on as it came. A caller who
chose an output format gets Gemini's own output, and no usage is recorded;
inside a run, a warning says so.

Once Gemini exits, its stdout and stderr are read for at most five more
seconds. A process Gemini started that inherited a pipe (a backgrounded
command, or a stdio MCP server that outlives it) holds the pipe open, and
EOF would never come. Gemini writes its JSON result before it exits, so the
launch goes on with what was read and prints one warning naming the pipe
left open.

Each headless launch inside a run (`AMPLIHACK_RUN_DIR` set) appends one line
to `agent-usage.jsonl` in the run directory. Writing waits up to two seconds
for another launch's lock, so two Gemini steps of one run that finish
together each get their line. It follows the other rules of
`model-tiers.jsonl`: no symlink is followed and the file's mode is 0600.

When a launch inside a run writes no line, it prints one warning on stderr,
`amplihack: gemini: no usage line written to agent-usage.jsonl for step
<id>: <reason>`, and the step's result is otherwise unchanged. The reasons
are:

| Reason | When |
|---|---|
| the caller chose Gemini's output format | `-o` or `--output-format` was given with `-p`, so amplihack does not read the output |
| not its JSON result | Gemini's stdout did not parse as its JSON result |
| named no model | the JSON result had no entry in `stats.models` |
| larger than 67108864 bytes | stdout outgrew the size held to be read as JSON and was passed on as it came |
| could not be read | the stdout pipe failed before any byte arrived |
| the run directory does not exist | `AMPLIHACK_RUN_DIR` names no existing directory |
| the file could not be opened | the open failed, a symlink in the file's place included |
| not a regular file | something other than a file is at `agent-usage.jsonl` |
| another writer held the file's lock | the lock was still held after two seconds |
| the line could not be serialised | the line could not be built |
| the write failed | the line could not be written |

Outside a run (`AMPLIHACK_RUN_DIR` unset) there is no record to fall short,
so nothing is written and nothing is printed. Each line has these fields:

| Field | Meaning |
|---|---|
| `v` | schema version, `1` |
| `seq` | launch number within the run |
| `run_id`, `step_id` | the run and the step, when set |
| `harness` | `gemini` |
| `models` | the model ids Gemini reported |
| `input_tokens`, `output_tokens`, `cached_tokens`, `thoughts_tokens`, `tool_tokens`, `total_tokens` | Gemini's `stats.models.*.tokens`, summed over the models |
| `cost_usd` | left out: Gemini CLI reports no cost |

The line holds counts only: no prompt, response, path, argv or credential.
amplihack enforces no cap. A caller settles the counts against its own.
