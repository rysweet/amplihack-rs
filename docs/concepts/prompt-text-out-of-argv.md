---
title: "Why Prompt Text Stays Out of argv"
description: "Why amplihack never puts the operating contract, a task prompt or a recipe brief in an agent process's command line, and the threat model behind the rule."
review_schedule: quarterly
owner: rysweet
doc_type: explanation
related:
  - ../reference/agent-prompt-channels.md
  - ../howto/check-agent-argv-for-prompt-text.md
  - ../SYSTEM_PROMPT_APPEND.md
  - ./large-payload-delivery.md
  - ../reference/recipe-context-transport.md
  - ../howto/stop-background-jobs-by-pid.md
---

# Why Prompt Text Stays Out of argv

amplihack keeps agent prompts, briefs and operating contracts out of
`/proc/<pid>/cmdline`. This page explains why. For the channel each launch path
uses now, see [Agent Prompt Channels Reference](../reference/agent-prompt-channels.md).

## Two problems, one channel

Text in argv causes two separate problems:

- **Accidental matches.** A pattern-based kill or search meant for one process
  matches every process whose prompt mentions the same words.
- **Exposure.** `/proc/<pid>/cmdline` may be readable by other users on the host, and
  it appears in `ps`, crash reports and process accounting. A prompt that names
  a private repository, an issue body or a customer is visible to all of them.

Both are fixed by the same rule: the text goes to the child on stdin or in a
file that only the session's user can read, and argv holds at most a path.

## The threat model

The rule protects against:

- other users on the same host reading prompts from the process table;
- any process, run by anyone, that selects processes by matching their command
  line.

It does not protect against a process running as the same user. That process
can read the contract file, the per-session files and `/proc/<pid>/environ`,
and can attach a debugger. Files are mode 0600 inside 0700 directories so that
other users cannot read them; there is no attempt to hide them from their owner.
A short window remains in which a same-user process could swap a file between
amplihack's check and the agent's read, or change `private/` between its mode
check and its use. That is accepted for the same reason: exploiting it needs
write access to the amplihack home.

Contract text in an environment variable was considered and rejected, because
the same user can read `/proc/<pid>/environ`, and the variable would also be
inherited by every child.

## What is left behind after a crash

Per-session files are removed when the agent exits, whether it succeeds, fails
or is stopped by a signal that amplihack forwards. If amplihack itself is
killed with SIGKILL, it cannot run any cleanup, and its 0700 per-session
directory stays in the temporary directory. Only its owner can read it, so this
is accepted rather than handled by a sweeper.

## What Copilot and Codex get

Copilot and interactive Codex cannot read a prompt from stdin or a file flag.
They receive a fixed pointer sentence, "Read and follow the complete
instructions in the file <path>", which holds a path and no task text.
`codex exec` reads its prompt from stdin. Neither CLI receives amplihack's
operating contract.

The same holds when a caller passes the prompt through the wrapper:
`amplihack codex -- exec <text>` becomes `exec -` with the text on stdin, and
`amplihack copilot -- -p <text>` becomes `-p` and the pointer sentence.
Codex options take values differently under each `exec` subcommand, so the
rewrite reads them with one table per subcommand, checked against Codex's
saved help text, and ends with an error where it cannot tell which word is the
prompt rather than leave the prompt on argv. Two
passthrough forms are left alone and listed as exceptions: an interactive
first prompt (`amplihack claude -- '<text>'`, `amplihack codex -- '<text>'`)
and `amplihack amplifier -- run <text>`. See
[What argv still contains](../reference/agent-prompt-channels.md#what-argv-still-contains).

## Why fail instead of falling back

Even a short prompt is visible in the process table if it travels in an argument. Automatic delivery therefore excludes argv at every fallback.

- automatic delivery tries stdin, then a pointer sentence naming a private
  file, then a prompt-file flag, and returns an error if none is available;
- a Claude Code older than 2.1.319 has no `--append-system-prompt-file`, so the
  launch fails with a message naming the version, instead of sending the
  contract as text;
- a launcher that amplihack does not recognise gets an error, not argv.

`AMPLIHACK_PROMPT_DELIVERY=argv` logs a warning and behaves as `auto`. An environment setting inherited by nested steps must not expose their prompts.

## Why one contract file per install

The contract is the same for every session, so it is written once to
`<amplihack home>/private/system-prompt-append.md` and shared. Writing it at
launch, rather than at install:

- lets an upgraded binary replace the file at its first launch;
- lets remote and fleet hosts write their own copy from their own binary;
- keeps it out of `install::essential_files`, which would arm the restage path
  described in [System Prompt Append](../SYSTEM_PROMPT_APPEND.md#there-is-no-install-side-gap-for-this-feature).

The bytes still come from the binary. amplihack compares the file with the
compiled-in contract and rewrites it if they differ, but never reads it as a
source of content, so editing the file does not change what the agent gets.

Task prompts, briefs and agent system prompts differ per session, so they go to
a new 0700 directory per session, which is removed when the session ends.

## The wrapper's own argv

Rewriting the child command cannot protect a brief already passed to the wrapper in argv. The runner uses `agent_prompt_file_v1` to pass a file instead. The [transport tests](../reference/recipe-context-transport.md#tests) inspect the wrapper and runner in `/proc`.

## Recipe context on the runner's argv

A task description passed as `--set key=value` can match a process search meant for a test named in the task. Keeping context out of argv prevents that match. It cannot prevent a signal sent to an entire process group.

The same rule now applies to recipe context. The pinned runner reports the
`context_file_v1` capability, so amplihack writes the context to a 0600 file
in the run's private runtime folder and passes only `--context-file <path>`.
The `--set` arguments are kept for one case: a runner supplied through
`RECIPE_RUNNER_RS_PATH` that is older than the pin and has no other way to
receive the context.

That remaining path is compatibility with an older binary someone chose to
run, not a quiet weakening of the new one. The choice between the two is made
from the capability report alone; it is recorded in the run log by name, so a
run that took the older path can be seen; and a run that should use the file
and cannot write it ends with an error rather than putting the values on argv,
for the same reason as in [Why fail instead of falling back](#why-fail-instead-of-falling-back).

The same applies one level down. The bundled callers that start a nested
`amplihack recipe run`, the auto-drive loop's health evaluator and the
quality loop's PR dispatch, pass agent output and task text with
`--context-from-file` from a private file, not with `-c key="$VALUE"`. The
nested `amplihack` process therefore has paths, labels and numbers on its argv,
not the text.

The runner advertises file transport separately for context (`context_file_v1`) and agent prompts (`agent_prompt_file_v1`).

Agents should stop only their own jobs using the PID recorded at launch. See
[Stop Background Jobs by PID](../howto/stop-background-jobs-by-pid.md).

Rules, file locations and errors are in the
[Recipe Context Transport Reference](../reference/recipe-context-transport.md).

## Related

- [Recipe Context Transport Reference](../reference/recipe-context-transport.md) - How recipe context reaches the runner without argv
- [Stop Background Jobs by PID](../howto/stop-background-jobs-by-pid.md) - The agent guidance against pattern kills
- [Agent Prompt Channels Reference](../reference/agent-prompt-channels.md) - Channels, files, the Claude Code version requirement and errors
- [Check Agent Processes for Prompt Text](../howto/check-agent-argv-for-prompt-text.md) - Run the `/proc` check
- [System Prompt Append](../SYSTEM_PROMPT_APPEND.md) - What the contract is for
- [Large Payload Delivery to Child Processes](./large-payload-delivery.md) - The `E2BIG` side of the same delivery layer
