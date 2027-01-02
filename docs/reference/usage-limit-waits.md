# Usage-limit waits and limit records

With the wait on, a supervised recipe agent step that meets a usage, spend or
credit limit does not end because of it. It records the limit for the login it ran under, waits,
and runs the step again. Nothing ends that chain: not the number of limits,
not the time spent waiting, and not the step timeout.

A wait ends only on an event: its stated reset passing, a login with room,
the login changing, a stop signal, or the end of the step's session. No timer
ends a wait. It blocks on writes to the files that record those events and
reads them only after a write ([How a wait wakes](#how-a-wait-wakes)). A limit
that states a reset still ahead is waited for to that reset, however far away.
A limit that states no usable reset gives the wait no deadline: it waits for a
login with room or a login change, and says so
([A wait with no deadline](#a-wait-with-no-deadline)).

A wait is the last resort. Before any wait an auto-switch step moves to
another stored login under the auto-switch threshold
([Other logins](#other-logins)).

This page owns the tables for limit kinds, the limit record, which wait a
limit starts and the `waiting_for_capacity` line. The log grammar is in the
[usage-limit wait reference](./profile-command.md#usage-limit-wait), and
task-oriented guidance is in the
[how-to](../howto/claude-profiles.md#waiting-for-a-usage-limit-reset).

## Contents

- [What ends a step and what does not](#what-ends-a-step-and-what-does-not)
    - [Turning the wait off](#turning-the-wait-off)
    - [A step that is not supervised](#a-step-that-is-not-supervised)
    - [The step timeout does not cut a wait](#the-step-timeout-does-not-cut-a-wait)
    - [A prompt piped to the step](#a-prompt-piped-to-the-step)
    - [A prompt that could not be read to its end](#a-prompt-that-could-not-be-read-to-its-end)
- [Limit kinds](#limit-kinds)
- [The limit record](#the-limit-record)
- [Which wait a limit starts](#which-wait-a-limit-starts)
- [A limit on one model on a credit login](#a-limit-on-one-model-on-a-credit-login)
- [How a wait wakes](#how-a-wait-wakes)
    - [A wait with no file events](#a-wait-with-no-file-events)
- [The waiting_for_capacity line](#the-waiting_for_capacity-line)
- [A wait with no deadline](#a-wait-with-no-deadline)
    - [What ends a wait with no deadline](#what-ends-a-wait-with-no-deadline)
- [Other logins](#other-logins)
    - [Moving to another login before a wait](#moving-to-another-login-before-a-wait)
    - [The login a wait names](#the-login-a-wait-names)
    - [A swap onto a full login](#a-swap-onto-a-full-login)
- [What a start line says it waits for](#what-a-start-line-says-it-waits-for)
- [The timed parts that remain](#the-timed-parts-that-remain)
- [A wait has no length setting](#a-wait-has-no-length-setting)
- [Codex limit messages](#codex-limit-messages)
- [Removed endings](#removed-endings)
- [Harness overflow](#harness-overflow)
    - [When a step overflows](#when-a-step-overflows)
    - [Which harness runs it](#which-harness-runs-it)
    - [Later steps of the run](#later-steps-of-the-run)
    - [A limit on the overflow harness](#a-limit-on-the-overflow-harness)
    - [What is recorded](#what-is-recorded)
- [Limits of this behaviour](#limits-of-this-behaviour)

## What ends a step and what does not

With the wait on, a limit never ends a supervised step. These end a step that
has met one:

| Ending | Reason |
|--------|--------|
| A stop signal | Returns at once, also during a wait. |
| The session ends | Nothing is left to continue. |
| `recipe.usage_limit_wait = false` or `AMPLIHACK_USAGE_LIMIT_WAIT=0` | The wait is off, so the limit result is passed up at once (`skipped reason=disabled`), with exit status `83`. This is intended ([below](#turning-the-wait-off)). |
| `skipped reason=no_limit_message` | The output carried no message in a harness's limit shape, so it is not a limit. |
| `failed reason=prompt_cut_short` | The step's prompt came on a pipe and could not be read to its end. This is a lost prompt, not a limit ending ([below](#a-prompt-that-could-not-be-read-to-its-end)). |

There is no retry count and no budget. A step that meets a second, third or
tenth limit waits for each.

### Turning the wait off

`recipe.usage_limit_wait = false` is the one setting that lets a limit end a
step, and it does so on purpose: it is how a job with a timeout of its own, or
an operator who would rather relaunch by hand, asks for the limit result at
once. The run still learns of the limit as a limit. The recipe runner classes
the failure `usage_limit` and records the run as resumable, so the same
command launched again resumes at the step. Nothing in amplihack writes the
key or its variable.

The pinned recipe runner (see `claude-plugin/recipe-runner.rev`) sets the
variable itself for each turn of a step that a
[stand-in](../recipes/README.md#stand-ins-for-a-step-agent_binary-and-stand_ins)
can follow. There a limit ends the turn, not the run: the next entry takes the
step. The last entry, and a step without stand-ins, keep the run's own
setting, so the run fails on a limit only when no entry is left to take the
step.

The setting also governs `amplihack gemini`, which then
[does not start Gemini again](./gemini-agent-binary.md#who-retries-a-stop)
after a usage limit. It says so in a line of its own; `skipped
reason=disabled` is written by the Claude step supervisor only.

`CI=true` does not disable waits. Tools set it to suppress prompts, including
the delegation layer for every delegated `claude -p`.

A recipe `-p` step is supervised with the wait off too, so that amplihack can
read the limit. No wait is added. A step with an inherited profile and
auto-switch on can still run again: [auto-switch](#other-logins) reruns it under
another login, and [harness overflow](#harness-overflow), where its list is set,
runs it on another harness after a rejected login, or starts it there when an
earlier step of the run left Claude. Without either the step runs once. As for
every supervised step, its standard output is held until the step ends, and a
piped prompt is copied.

### A launch that was turned away

`amplihack <program>` exits `83` when a launch was turned away. The status is
given only where the supervisor, with a wait, another login or another program
at hand, would itself have run the step again; it may be stricter than that,
never looser. A usage limit can be met in the middle of a turn, so a step turned
away by one may have done work. The launch writes one line on standard error
with the reason:

```
amplihack.launch.turned_away reason=<reason>[ kind=<kind>][ reset=<instant>]
```

| Field | Values |
|-------|--------|
| `reason` | `usage_limit`, `rate_limit`, `sign_in_rejected` or `program_unavailable` |
| `kind` | Only with `usage_limit`: `session`, `weekly`, `spend` or `credits` |
| `reset` | Only with `usage_limit`, when the limit message stated a reset: UTC, such as `2026-10-18T15:30:00Z` |

The fields are in this order. The line holds no account, profile, path or
program name and no text of the client.

| `reason` | When |
|----------|------|
| `usage_limit` | A recipe `-p` step with the wait off met a limit message, and no login of the same program could take it. |
| `rate_limit` | A recipe `-p` step with the wait off failed on a 429 report. |
| `sign_in_rejected` | A supervised step failed because the client rejected the sign-in, with the wait on or off. |
| `program_unavailable` | Before any client ran in the step, no runnable program was found or the file to start did not exist. This includes a launch by a person. |

The supervisor reads both of these Claude Code messages as
[429 reports](./profile-command.md#a-limit-after-a-wait). The text after
the middle dot comes from the server and can vary.

- `API Error: Request rejected (429) · …` names the HTTP status.
- `API Error: Server is temporarily limiting requests (not your usage limit) · …`
  reports the same response on a subscription. The words in parentheses
  rule out a usage limit. They never mark the login full, move the step to
  another login or report a usage limit to recipe recovery.

With the wait off, either report gives exit status `83` and
`amplihack.launch.turned_away reason=rate_limit`. A separate usage-limit
message still takes precedence.

`usage_limit`, `rate_limit` and `sign_in_rejected` are read from the output of
a failed attempt where a limit is read: a line of standard error, or the last
non-empty line of standard output.

With `--output-format json` or `stream-json`, Claude Code puts these messages
inside a JSON object, and amplihack does not read them there. A usage limit, a
429 report or a rejected sign-in then gives no status `83` and no reason line,
and the message starts no wait and no [harness overflow](#harness-overflow). The
launch keeps the client's status. [Auto-switch](#other-logins) still matches
usage-limit words anywhere in the output, so it can run a limited step again
under another login. A caller that asks for JSON can read the failure from the
`is_error`, `api_error_status` and `result` fields of the final `result` object.
`program_unavailable` is given as usual.

A turn that ran and failed for another cause keeps its own exit status and
writes no such line. So does a step told to stop by a signal (`128` plus the
signal), a step whose prompt was cut short, output with a limit word but no
limit message, and a step that
[harness overflow](#harness-overflow) has already run on another harness.

Once a client has run in the step, a missing program on a later attempt gives
the ordinary launch error (status `1`) with no reason line.
This includes a switch to another Claude or Codex account and a Gemini
relaunch after a short-lived stop.

The supervisor decides whether to run a Claude step again before it decides
whether to report `83`. It checks the last 64 KiB of standard error and the
last 64 KiB of standard output.

- **Usage limit.** A work failure such as `test result: FAILED` or an
  environmental failure such as `permission denied` takes priority anywhere
  in that output, even before the limit line. That limit causes no switch,
  overflow or wait because a rerun could repeat failed work or encounter
  the same problem. Unless a rejection or 429 below takes effect, the
  step keeps the client's status.
- **Rejected sign-in.** A rejected sign-in normally prevents a turn from
  starting, so the [client's rejection line](#when-a-step-overflows) can
  still trigger overflow even beside a work failure. On the overflow
  program, the same combination ends overflow. Without a move, a work
  failure keeps the client's status. An environmental failure alone does
  not rule out `83` for a rejected sign-in.
- **429 report.** With the wait on, a 429 normally passes through. On the
  first retry after a wait signals that a login may be usable, a 429
  contradicts that signal. Even beside a work or environmental failure, it
  starts a [capacity wait](./profile-command.md#capacity-wait) if another
  login could take over. Otherwise the client's status stands. With the
  wait off, either failure rules out `83` for a 429.
- **Signal.** A stop signal to the supervisor ends the step. If a signal
  kills the launcher, the supervisor ignores that attempt's output for
  routing. If only the client dies and the launcher exits with a status
  above `128` (for example, `143` for `SIGTERM`), that status alone does
  not establish that anyone asked the supervisor to stop. A limit or
  rejection can still lead to a switch, overflow or wait. For every
  program, once a signal has ended any attempt's client, the launcher never
  assigns `83` or writes a reason line, whatever a later attempt meets. The
  step keeps the last attempt's status. An overflow attempt that
  [ended overflow](#a-limit-on-the-overflow-harness) does not count: if no
  attempt follows it, the step keeps the status of the attempt before it.

A client that exits `83` by itself keeps that status and no line is written.
The launcher that the supervisor starts for an attempt confirms its own refusal
in a file that the supervisor names, which its client is not told of.

### A step that is not supervised

When the supervisor cannot start (Docker or auto mode, a step with an
inherited profile whose profile root cannot be used, no private scratch
directory, no stop-signal handler, or a first attempt that
never spawned), the step writes `skipped reason=not_supervised` and runs once
as a plain launch, which waits for nothing and reports no limit: a limit there
ends with the client's own status, not `83`, and `skipped
reason=not_supervised` is written only while the wait is on. A launch with
`--profile` is not supervised either. The stop-signal handlers and the
socket they write to, which wakes a wait on a stop signal, are made together,
so a supervisor that cannot make the socket stands down in the same way
(`warning: the usage-limit wait cannot supervise this step (cannot catch stop
signals: ...); running it once`, with `auto-switch` in place of `the
usage-limit wait` when auto-switch is on). The conditions are listed in the
[profile reference](./profile-command.md#stdin-handling).

### The step timeout does not cut a wait

`AMPLIHACK_STEP_TIMEOUT` (`--step-timeout`, `recipe.step_timeout`) does not end
a limit wait. The setting has no effect. A step’s own YAML `timeout:`
does not end a wait either: `amplihack recipe run` starts the runner with
`--timeout-action report`, so a step that passes its `timeout:` gets one line
and is not killed.

### A prompt piped to the step

A recipe agent step is given its prompt on a pipe. The supervisor keeps a copy
in memory as it arrives, so every retry reads the same bytes from the first
one. Nothing is written to disk.

| Case | What happens |
|------|--------------|
| stdin is an `--input-format` stream channel | It is copied and replayed like any piped prompt. Standard output of an attempt that is run again is discarded, so the caller sees only the attempt that finishes. |
| the copy cannot be set up (a process out of descriptors or threads) | The step is not run, so no limit is met. |
| the prompt is still arriving when the retry is due | The retry starts at once, fed the copy already held and then each byte as the caller writes it. Nothing waits on the caller's pipe. |

### A prompt that could not be read to its end

`failed reason=prompt_cut_short` is reached only when a read of the step's
standard input failed part way, or the copier panicked part way. The attempt
was given part of its task and cannot tell, so the step fails whether or not
it meets a limit, and no retry can be given more. A step whose prompt was read
whole never reaches this ending.

When a limit also stands, the run learns of it as data. The supervisor
reports every limit as `Outcome::UsageLimit`. The runner writes
it into the run's result as `failure_cause`
(`{"class":"usage_limit","origin":{...}}`), the run is classed `usage_limit`
and recorded as resumable, and the same command launched again resumes at the
step with its whole prompt. `issue_2911_prompt_loss_resumes` runs that path on
the pinned runner. No amplihack code relaunches a run by itself; whatever
started it does (auto-drive stops a drive as `USAGE_LIMIT`,
[auto-drive](./auto-drive-to-merge.md#how-a-run-ends)).
The resume starts at the failed step when the checkout ignores
`.claude/runtime/`, as the worktrees the bundled workflow uses do
([workflow runtime artifacts](./workflow-runtime-artifacts.md)); elsewhere it
starts at the first step that depends on the repository.

Beside the event the step writes one sentence for the person reading the log,
followed by when the limit lifts: `amplihack: the limit resets <time>` for a
reset still ahead, a line saying a stated reset has already passed, or
`amplihack: no reset is known for this limit.`

## Limit kinds

| Kind | Words that select it |
|------|----------------------|
| `session` | `5-hour limit`, `session limit`, Codex's `Usage limit reached` and `service rate limit` lines, and any limit wording it does not recognise |
| `weekly` | `weekly limit` |
| `spend` | the organisation spend-limit phrase |
| `credits` | `Your workspace is out of credits` (Codex) |

Unrecognised wording is read as `session`, the shortest window.

## The limit record

Every limit the supervisor sees is handed to the rotator for the login the
attempt ran under, before the wait is planned
(`note_limit` in `crates/amplihack-cli/src/commands/profile/rotate/step_block.rs`).
It returns nothing, so the hand-off can never delay, refuse or end a step.

The hand-off is one file in `<root>/.auto-switch.d/rotate/handoff/` naming
the login, the time and the limit kind. Nothing is written to the rotate
ledger, and no lock is taken. The rotator's watch on that folder wakes it,
and the next cycle reads every pending hand-off, counts each login named as
having no room for that cycle only, removes the file and logs one line per
login. Later cycles decide from their own readings. A limit naming no model
is never stored as anything that keeps a login out.

```
2026-11-21T18:05:00Z ALERT: login work hit its week limit; handed to the next rotate cycle
2026-11-21T18:05:01Z limit: login work hit its week limit; no room this cycle
```

The first line is the step's, on its stderr and in the rotate log. The
second is the cycle's. A hand-off that cannot be written gives
`ALERT: login work week limit not handed to the rotator (hand-off not written)`
in place of the first, and the cycle sees nothing.

Two limits hand on no event, each with one line on stderr and in the rotate
log:

- a session, weekly or credits limit met on a credit login, an entry of the
  overflow order that is not an API-key profile, that the rotate ledger does
  not record as live
  (`note: login <name> <kind> not counted (credit login; its own probe decides)`).
  The rotator's own probe of that login decides whether it can serve. A
  spend limit on a credit login is handed on like any other;
- a limit on one model, a message about the Fable, Opus or Sonnet
  limit. The login can still serve every other model. The step records the
  limit for the login and model instead, and the rotator reads the login as
  having no room for that model while the record stands (see
  [A limit on one model](./profile-command.md#a-limit-on-one-model)).

A host with no rotate ledger under the root has no rotator to read a
hand-off, so nothing is written and the step says so on stderr only
(`amplihack: login <name> <kind> not handed to the rotator (no rotate ledger)`).

A stop in a session that no step supervises reaches the same writers
through the `limit-resume` hook, which hands a limit stop on the rotator's
live login of a `~/.claude` session to `amplihack profile note-limit`.
It does so for a repeat delivery of a stop it has already
seen and for a print-mode session too, which it then leaves without a wait.
A model record that already stands is kept as it is. See
[Resume decision](./profile-command.md#resume-decision).

A supervised step is left to the supervisor alone. Each supervised attempt
starts Claude with `AMPLIHACK_STEP_SUPERVISED` set to the attempt launch's
own process id, and the hook hands no print-mode stop on from a session
whose Claude process is a child of that launch. The supervisor knows
the step's `--model` and the hook does not, so only the supervisor can
apply the step's own rules: a spend limit that names no model, met on a
plan login by a step on one model, is recorded as a limit on that model
and hands on no event, and a spend limit that states a
window's reset is handed on as that window's limit.
`note-limit` would hand on a spend limit for either, and in the first case
the rotator would move off a login that still serves every other model. An
`amplihack` launch that is not itself a supervised attempt removes the
variable, so a step nested inside a supervised one does not inherit it. A
`claude` started directly from inside a supervised step (by a tool call, or
by a program that runs `claude` itself) does inherit it, but its parent is
a shell, Claude Code or that program, not the launch the variable names.
The supervisor never sees that session's output, so the hook is its one
witness and hands its print-mode stop on.

A launch whose `claude` is a wrapper that starts Claude Code as a child,
rather than replacing itself with it, puts the wrapper between the launch
and Claude Code. The hook then does not count the session as the attempt,
and hands its print-mode stop on as well as the supervisor recording it.

The rotator's side is in the
[profile reference](./profile-command.md#limit-events-from-steps).

## Which wait a limit starts

| Limit | Wait | Ends on | Deadline (`bound=`) |
|-------|------|---------|---------------------|
| Reset within five hours | reset wait | the reset plus 120 s, a login with room, or a login change | the reset plus 120 s (`reset+margin`) |
| Reset more than five hours away | capacity wait | the reset plus 120 s, held to the kind's window, a login with room, or a login change | the held reset plus 120 s (`reset+margin`) |
| Reset not readable | capacity wait | a login with room, or a login change | none (`none`) |
| Reset already behind the clock | capacity wait | a login with room, or a login change | none (`none`) |
| A bare `429` that another login could take over | capacity wait | a login with room, or a login change | none (`none`) |
| Spend limit stating no reset | login-change wait | the login in `~/.claude` changing | none (`none`) |
| Credits (Codex) reaching the Claude supervisor | capacity wait | a login with room, or a login change | none (`none`) |

Every wait also ends on a stop signal or the end of the step's session, which
end the step rather than retry it.

The `start` line of each wait names the limit and the events in this table:
see [What a start line says it waits for](#what-a-start-line-says-it-waits-for).

A step whose attempt started on a credit login, an entry of the `overflow=`
order that is not an API-key profile, takes the same rows as a step on a plan
login, on `~/.claude` and under an inherited profile alike. A spend limit met
there is handed to the rotator like any other limit
([The limit record](#the-limit-record)), so the next cycle counts that login
as having no room and moves off it if it can. The wait itself is the one the
message gives: a spend limit stating no reset takes the login-change wait,
and one stating a reset is waited for to that reset, held to the 62-day span,
and also ends on a login with room or a login change. A limit on one model
is the exception described in
[A limit on one model on a credit login](#a-limit-on-one-model-on-a-credit-login).

The step's limit is attributed to the login it started on, and only when
that login did not move while the attempt ran. When a swap
record was written during the attempt, or the live login at the limit
differs or cannot be read, the limit is attributed to no login and the step
takes the wait for an unknown login, so a credit login's limit never starts
a wait keyed on a plan login moved in while the attempt ran.

A stated reset is held to its kind's window:
five hours for `session`, seven days for `weekly`, and the 62-day span for
`spend`. A weekly limit days away is therefore waited for once, to its reset,
and the agent runs again there. The step cannot tell the harness's message
from a model that printed one, and the hold bounds how long a forged message
can hold it.

A login-change wait is never ended by a capacity reading, because a reading
reports session and weekly windows and never organisation credit.

A bare `429` rate-limit envelope is not a limit. On the retry that a signalled
wait earned, with another login that could take over, it becomes a capacity wait
with `reset=none`; without one the step writes no wait line and hands the `429`
back to the recipe runner. Everywhere else it starts no wait, and a recipe step
with the wait off that fails on it is
[turned away](#a-launch-that-was-turned-away).

No wait is planned with a deadline of now. A reset already behind the clock
becomes a capacity wait with no deadline, so the retry does not meet the same
limit in a loop.

## A limit on one model on a credit login

A step whose attempt started on a credit login and met a limit on one model,
such as the Fable limit, keeps the wait the rows above give it: a reset wait
to the stated reset, or a capacity wait. It hands on no limit event. It records the
limit for the login and the model in the rotate ledger, with `credit` set, and
that record ends at the reset the message stated, which can be up to a month
away (see
[A limit on one model on a credit login](./profile-command.md#a-limit-on-one-model-on-a-credit-login)).
The wait also watches the rotate ledger for that record:

- It ends `record ended` when a reading shows the record no longer standing
  after an earlier reading showed it standing. The rotator ends the record
  when a call naming the model on the login is accepted, and it lapses at its
  `until`. The step's own write counts as the first reading when it left the
  record standing, so a record the rotator ends before the wait first reads
  the ledger still ends the wait. When the record was handed on to a busy
  rotator, or not written, the first reading that shows it standing is the
  baseline, and a wait that never reads it standing does not end this way.
  The retry runs on the login now live, or under the inherited profile.
- On a `$HOME/.claude` step, while a rotator is rotating logins for the
  profile root, a change of the live login, and room the rotator records, end
  the wait only when the ledger's live login is not the recorded login and
  holds no standing record for the model. A swap records both, and room on a
  login holding the record is not room for that model. A ledger that cannot
  be read, or names no live login, holds the change back. The room gate every
  change passes still applies.
- With no rotator running, or one that auto-switch leaves idle, the ledger's
  `live` need not follow `$HOME/.claude`, so the hold does not apply and the
  wait follows the usual reset or capacity rules.

A step under an inherited profile gets only the `record ended` end, because
the rotator swaps no directory but `$HOME/.claude`. A ledger that is missing
or cannot be read is no reading: it neither ends the wait nor holds a change
back beyond what is described above. Nothing sets a timer or polls.

While a supervised step waits after a limit that named one model, on a plan
login or a credit login, it also holds a marker in the rotate state
directory's `model_waits/`, removed when the wait ends. The rotator reads the
markers only when choosing a credit login to move to, and passes over one
whose record names a model a step is waiting on when another usable credit
login has none. A marker that cannot be written leaves the wait as it was,
and the step prints one line on stderr naming the cause.

## How a wait wakes

The wait blocks in one call on everything it can end on, and reads its files
only after one of them is written:

| Source | What it records | How the wait learns of it |
|--------|-----------------|---------------------------|
| The rotate ledger and swap record (`<root>/.auto-switch.d/rotate/`) | a rotator cycle with room, the login it swapped in | a file event |
| The auto-switch readings and ledger (`<root>/.auto-switch.d/`) | another login with room | a file event |
| `.claude.json` and `.credentials.json` | the login in the step's directory | a file event |
| A stop signal (SIGTERM, SIGHUP, SIGINT) | | the socket the step's signal handlers write to |
| The exit of the process that started the step | | a pidfd on Linux, `EVFILT_PROC` on macOS |
| The reset plus 120 s, for a wait that has a deadline | | the call's timeout |

File events are inotify on Linux and kqueue on macOS. A directory that does
not exist yet is watched through the nearest one above it, so a rotator or
login that appears during the wait is seen. Writes that arrive within a
second of the last read are gathered into one read, because `$HOME/.claude.json`
is rewritten by every Claude session on the host. That spacing starts only
from a write, and the wait keeps blocking on events while it lasts.

The stop-signal socket is made once for each supervised step, with the
stop-signal handlers, so every wait has one
([A step that is not supervised](#a-step-that-is-not-supervised)).

The wait also wakes once a minute to write its `progress` line. It reads no
file and launches nothing then. The line is how an operator sees the step is
waiting rather than hung, and it keeps a supervisor that ends a silent child
(`AMPLIHACK_IDLE_TIMEOUT_SECS`) from ending a step that waits for hours.

A `.claude.json` that is there but does not parse is a read made during
another process's write. It is no reading: it neither ends the wait nor
becomes its baseline, and the write that completes the file wakes the wait
again.

### A wait with no file events

Where no file event can be had, the wait writes one `no_file_events` line and
one sentence on standard error, once per wait:

```
amplihack.recipe.usage_limit_wait no_file_events reason=watch_failed
amplihack: this wait cannot watch its files, so it cannot see another login gain room or the login change; it ends at its reset, on a stop signal or when its session ends, and a wait whose limit stated no reset waits for one of the last two. See docs/reference/usage-limit-waits.md
```

| `reason=` | Cause |
|-----------|-------|
| `unsupported` | A platform other than Linux or macOS. |
| `watch_failed` | The watches could not be made, for example on a host out of inotify instances. |
| `wait_failed` | The event source failed part way through the wait. The wait reads its files once, for any write the failed source may have missed. |

After that the wait reads nothing on a timer. It cannot see a login gain room
or the login change, so it ends at its reset, on a stop signal, or when its
session ends. A wait whose limit stated no reset has no deadline, so only a
stop signal or the end of the session ends it.

## The waiting_for_capacity line

When a capacity or login-change wait begins, the supervisor says so on
standard error and in the recipe log (`AMPLIHACK_RECIPE_LOG`) immediately
before the wait's `start` line. In the recipe log `account=<login>` replaces
`harness=`:

```
amplihack.recipe.usage_limit_wait waiting_for_capacity reason=reset_too_far account=work until=2026-11-23 00:02:00 +00:00
amplihack.recipe.usage_limit_wait waiting_for_capacity reason=no_reset account=work until=none
```

| `reason=` | Why the wait is for capacity | `until=` |
|-----------|------------------------------|----------|
| `reset_too_far` | The stated reset is more than five hours away; the wait still ends at it. | the held reset plus 120 s |
| `no_reset` | The message states no readable reset, or a bare `429` that another login could take over. | `none` |
| `spend_limit` | A spend limit stating no reset. | `none` |
| `credits` | A credit-exhaustion message. | `none` |
| `passed_reset` | The stated reset is already behind the clock. | `none` |

`until` is the wait's deadline, or `none` for a wait that has no deadline
([A wait with no deadline](#a-wait-with-no-deadline)). The line carries no
text from the harness's output.

```sh
grep 'usage_limit_wait waiting_for_capacity' "$AMPLIHACK_RECIPE_LOG"
```

## A wait with no deadline

A limit that states no usable reset gives its wait no deadline. That covers a
message stating no readable reset, Codex credit exhaustion, a stated reset
already behind the clock, a bare `429` that another login could take over,
and a spend limit stating no reset (the login-change wait). Nothing records
when such a limit lifts, so the wait waits for the events it can see: a
login with room or a login change. It does not end on a timer.

The wait's lines say so. `until=none` and `bound=none` mark a wait with no
deadline, and its progress line reads `remaining=none`:

```
amplihack.recipe.usage_limit_wait waiting_for_capacity reason=no_reset harness=claude until=none
amplihack.recipe.usage_limit_wait start reason=usage_limit wait=capacity harness=claude reset=none until=none bound=none limit=session ends_on=room
amplihack.recipe.usage_limit_wait progress remaining=none
```

A passed reset keeps the stated time in `reset=` and reads
`reason=passed_reset`. A spend limit stating no reset starts a login-change
wait:

```
amplihack.recipe.usage_limit_wait waiting_for_capacity reason=spend_limit harness=claude until=none
amplihack.recipe.usage_limit_wait start reason=spend_limit wait=login_change harness=claude reset=none until=none bound=none limit=spend ends_on=login_change
```

In the recipe log `account=<login>` replaces `harness=`. On standard error
only, between the `waiting_for_capacity` line and the `start` line, the step
also writes one sentence for the person reading it:

```
amplihack: nothing records when this limit lifts, so this step waits with no deadline until a login has room or the login changes. `amplihack profile switch` ends such a wait for a step on ~/.claude; a stop signal ends the step. See docs/reference/usage-limit-waits.md
```

### What ends a wait with no deadline

| Event | `end reason=` | Then |
|-------|---------------|------|
| The wait for a full login reaches the deadline it kept from the wait it replaced ([A swap onto a full login](#a-swap-onto-a-full-login)) | `inherited deadline` | the step runs again once; a limit on that retry is not a re-entry, so no `reentered` line is written |
| The rotator records a cycle with room after the wait began (a step on `$HOME/.claude`) | `rotator capacity` | the step runs again on the live login |
| A reading shows another stored login with room (a step under an inherited profile with auto-switch on) | `login capacity` | the step runs again under that profile |
| The credit login the step started on no longer holds the record of the one-model limit that started the wait, after a reading showed it standing: a call naming the model on it was accepted, or the record reached its `until` (a credit login's one-model wait only; see [A limit on one model on a credit login](#a-limit-on-one-model-on-a-credit-login)) | `record ended` | the step runs again on the login now live, or under its inherited profile |
| The login in the step's directory changes | `login changed` | the step runs again on the login now live |
| The rotator points new launches at an in-use credit login through the default pointer, and the pointer did not name that login when the step's attempt was launched (a step on `$HOME/.claude`) | `credit pointer` | the step runs again on that credit login, since the retry resolves its launch again; the login in `~/.claude` stays as it was |
| The login in `~/.claude` changes to a login the rotator records with no room (a step on `$HOME/.claude` with a rotate ledger) | `login full` | no retry: a wait for that login starts at once ([A swap onto a full login](#a-swap-onto-a-full-login)) |
| A stop signal | `signal` | the step ends |
| The process that started the step exits | `session ended` | the step ends |

A login-change wait takes only `login changed`, `credit pointer`,
`login full`, `signal` and `session ended`: no capacity reading ends it
([Login-change wait](./profile-command.md#login-change-wait)). A login
change, or another login's room, seen in the same pass as the credit pointer
names the end; `credit pointer` comes before `login full`, so a step is
moved to the credit login rather than made to wait for a full one. A step
whose attempt already ran on the credit pointer and met a limit there is not
ended `credit pointer` by the same pointer.

One rotator write can both change the login and record room. Such a write
ends the wait `rotator capacity`. Before a wait that reads capacity ends
`login changed`, it reads the rotator's capacity again, so the end does not
depend on when the rotator's write lands during the wait's reads.

On a host with no rotator and no other stored login, nothing ends such a wait
by itself. A person who wants the step to run again makes an event:

- **`amplihack profile switch <profile>`**, for a step on `$HOME/.claude`.
  It moves the profile's login into `~/.claude` and writes a `switched`
  record to the rotate ledger. That record counts as room unless it says
  `live_room: false`, so it ends a capacity wait as `rotator capacity`; a
  login-change wait ends as `login changed`. See
  [Rotate switch](./profile-command.md#rotate-switch).
- **Logging the step's own config directory in to another account.** The
  login changes, and the wait ends as `login changed`. On a `$HOME/.claude`
  step with a rotator, that change is held to the rotator's room reading
  ([Waking only on room](./profile-command.md#waking-only-on-room)), so use
  `profile switch` there.
- **A stop signal** (Ctrl-C, `SIGTERM`, `SIGHUP`). It ends the step. The
  limit was already reported to the recipe runner for this step, and a run
  stopped by a signal stays resumable, so the same command launched again
  resumes at the step.

## Other logins

### Moving to another login before a wait

Whenever an attempt of an auto-switch step meets a usage limit, the step
first moves to another stored login by the ordinary
[candidate selection](./profile-command.md#candidate-selection), whether or
not it has already waited. Each move adds a login to the step’s tried set.
When no candidate remains, the step waits. A step with auto-switch off, or on
`~/.claude`, does not move itself.

Once it waits, nothing is predicted from a usage reading. Another login
whose window resets is seen through the wait's existing checks: a reading
with room, or a rotator cycle with capacity. A login-change wait is never
shortened.

### The login a wait names

`account=` in the recipe log names the login the failed attempt ran on: the
profile the supervisor launched it under, else the inherited profile, else,
for a `$HOME/.claude` step, the rotator's live login. `unknown` is left for a
host with no profile store, a `CLAUDE_CONFIG_DIR` step, and a live login
whose name cannot be read. After a swap onto a full login, the wait that
follows names the login the rotator moved in.

### A swap onto a full login

On one host a step waited on login A's session limit, about two hours
from its reset, while the rotator moved the shared `~/.claude` login from A
to B, which read 95% (above `--session-at`), and then to a credit-backed
overflow login. The wait wrote nothing for 13 minutes and started no wait for
either login.

Two changes follow.

**The rotator records an overflow login's room from this cycle's limits.** A
cycle that leaves a marked overflow profile live (its `last_cycle.overflow`
is `in` or `on`) writes `live_room: true` unless that profile met a limit in
the same cycle. This is the test the swap record uses for
`overflow.spend_block`, a field name its readers keep; it is never a
stored mark. A credit profile in use often reads 100% of its plan week, so
its plan figures say nothing about room. A wait therefore ends, and the step
runs again, when the rotator moves onto an overflow login or stays on one
that met no limit in that cycle.

When the rotator successfully reads a plan login with a valid sign-in and
no limit event in the cycle, it records `live_room: true` if session use is
below `--session-at` and week use is below 100%. For other cases, see
[Plan room in the ledger](profile-command.md#plan-room-in-the-ledger).

**A swap onto a full login starts that login's own wait.** The room gate
still holds such a swap back from running the step again. When a wait for a
step on `$HOME/.claude`, or the check made before a wait starts, sees the
login change to a login the rotate ledger records with no room (its
`live_room` is `false` or absent, or the cycle is not one with capacity):

1. It reads the rotator's capacity once more. If the ledger now records room,
   the wait ends `rotator capacity` and the step runs again.
2. Otherwise the wait ends `end reason=login full`, which earns no retry and
   claims nothing about the login, and a wait for the new login starts at
   once. That wait's recipe-log `account=` is the new login, and its `limit=`
   comes from the rotator's swap record (`<rotate dir>/swap.json`) for that
   login: `spend` for an overflow login that met a limit in the cycle that
   moved onto it, `weekly` when
   the week read 100% or more, otherwise `session`, and `unknown` when no swap
   record names that login.
3. Its deadline is the replaced wait's own deadline, and there is none when
   that wait had none. No timer is added.
4. It ends when the rotator records room for the login now live
   (`rotator capacity`), when the login changes again to one with room
   (`login changed`), at its deadline, on a stop signal or at the end of the
   session. At the deadline it kept from the replaced wait it ends
   `inherited deadline`. Nothing
   recorded room on the new login, so the step runs again once, and a limit
   on that retry is not logged `reentered`. A further change to another full
   login repeats these steps.

A capacity reading counts for the new wait if it was taken after the step met
its limit, as it would have for the wait it replaced.

The rule is closed. A rotate ledger that cannot be read, or one whose live
login is the one already waited on, is not a full login: the wait goes on.
The room gate does not apply to a login-change wait (a spend limit), to a step
under an inherited profile or an explicit `CLAUDE_CONFIG_DIR`, or on a host
with no rotate ledger.

## What a start line says it waits for

Every `start` line ends with two fields in both sinks.

| Field | Values | Meaning |
|-------|--------|---------|
| `limit=` | `session`, `weekly`, `spend`, `credits`, `unknown` | The limit the wait is for, as the limit message named it. A login-change wait is always `spend`. A wait for a limit read from the auto-switch readings, or a bare `429`, is `unknown`. A wait started for a full login takes the kind the swap record read |
| `ends_on=` | `reset_or_room`, `room`, `login_change` | What may end the wait. `reset_or_room`: its deadline, or before it a login with room or a change to one. `room`: no deadline; only a login with room or a change to one. `login_change`: a login-change wait, ended by the login changing |

Both are closed sets; no text from the harness reaches either. The fields are
appended after `bound=`, so a reader that matched the line up to `bound=`
still matches it:

```
amplihack.recipe.usage_limit_wait start reason=usage_limit harness=claude reset=2026-10-18 08:30:00 -07:00 until=2026-10-18 08:32:00 -07:00 bound=reset+margin limit=session ends_on=reset_or_room
```

In the recipe log `account=<login>` takes the place of `harness=`.

## The timed parts that remain

| Part | What it is | What it does not do |
|------|------------|---------------------|
| The reset deadline | A wait whose limit stated a reset still ahead ends at that reset plus 120 s (`bound=reset+margin`), the reset held to its kind's window. The reset passing is a limit event: the failed login has recovered. | It never applies to a wait whose limit stated no usable reset. |
| The progress line | The wait wakes once a minute to write `progress remaining=<n>s`, or `progress remaining=none` for a wait with no deadline. | It reads no file, checks no account, launches nothing and ends nothing. |

Nothing else in a wait is timed. Where no file event can be had, the wait
reads nothing on a timer
([A wait with no file events](#a-wait-with-no-file-events)). The one-second
spacing between reads ([How a wait wakes](#how-a-wait-wakes)) starts only
from a write, so it reads nothing on its own.

## A wait has no length setting

No setting says how long a wait lasts. A wait for a stated reset ends at that
reset; a wait whose limit stated no usable reset ends when a login has room
or the login changes. A length setting would be a timer that runs the step's
agent again on a login that may still be spent.

`recipe.usage_limit_max_wait_secs` is absent from the config schema. A
config file that still sets it gets an `unknown key` warning when it loads,
and the rest of the file applies:

```
warning: /home/alice/.amplihack/config.toml: recipe.usage_limit_max_wait_secs: unknown key
```

`amplihack config set recipe.usage_limit_max_wait_secs ...` is refused as an
unknown key (exit code `2`). Delete the line from the file to clear the
warning.

`AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS` is no longer read. While the wait is
on, a step that finds it exported with a value prints:

```
warning: AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS is no longer read. A usage-limit wait has no timed bound: one whose limit stated a reset ends at that reset, and one whose limit stated none ends when a login has room or the login changes (`amplihack profile switch` makes that change). Set recipe.usage_limit_wait = false (AMPLIHACK_USAGE_LIMIT_WAIT=0) to stop steps waiting
```

The one setting is
[recipe.usage_limit_wait](./user-config.md#recipeusage_limit_wait)
(`AMPLIHACK_USAGE_LIMIT_WAIT`). `false` or `0` turns the wait off, and a
Claude step's limit is passed up at once as `skipped reason=disabled`, with exit
status `83` and a reason line
([A launch that was turned away](#a-launch-that-was-turned-away),
[Turning the wait off](#turning-the-wait-off)).

## Codex limit messages

Codex prints these limit lines. Each is classed
`usage_limit`. A reset that follows one is not read, so each starts a capacity
wait.
`credit balance is too low`, the Anthropic API message, still classes
`environmental`.

| Line | Kind | Failure class signal |
|------|------|----------------------|
| `Your workspace is out of credits. Add credits to continue.` | `credits` | `your workspace is out of credits` |
| `Your workspace is out of credits. Ask your workspace owner to refill in order to continue.` | `credits` | `your workspace is out of credits` |
| `Usage limit reached. You've reached your usage limit. Increase your limits to continue using codex.` | `session` | `usage limit` |
| `You've hit your usage limit.` and what follows it | `session` | `usage limit` |
| `agent step failed: Codex exec failed with status exit status: 1: service rate limit; retry later or check account quota` | `session` | `retry later or check account quota` |

| Reader | Rule |
|--------|------|
| The recipe runner's failure class | The signal anywhere in a failed step's evidence, in any case. |
| The usage-limit wait | The line must be a whole standard-error line, or the last non-empty standard-output line. It may start with one log level, `ERROR: `, `WARN: ` or `WARNING: `, in capitals and followed by one space. The credits and usage-limit phrases must then open the line and be followed by a delimiter or nothing. The service rate-limit phrase must open the line, or end a line that opens with `Codex exec failed with status ` or `agent step failed: Codex exec failed with status `. Prose that mentions a phrase does not start a wait. |
| A recipe step's change of Codex account | The error that ends the Codex run: the last `ERROR: ` line of its standard error, with only `tokens used` and the count after it. It must open with a credits or usage-limit phrase. No other line and no standard output is read. |

A Codex step launched directly with `amplihack codex` does not wait at a limit.
A recipe’s
Codex step whose `CODEX_HOME` is an account under the Codex profiles root goes
on under another account there when one has room
([how-to](../howto/install-codex-plugin.md#go-on-under-another-account-at-a-usage-limit)).
It uses each account at most once, and fails with the limit when none has room.
With `RUST_LOG=info`, `debug` or `trace`, Codex writes log lines after its
closing error, so the step is not moved. The example command in the how-to needs a
repository with an `origin` remote.

## Removed endings

A wait has no retry budget or step-timeout exit. A missing reset starts a
capacity wait, and a spend limit without a reset starts a login-change wait.

The `waiting_for_capacity` line identifies the cause with `reason=reset_too_far`,
`reason=no_reset` or `reason=spend_limit`.

## Harness overflow

With [`agent.overflow_harnesses`](./user-config.md#agentoverflow_harnesses)
or `AMPLIHACK_OVERFLOW_HARNESSES` set, a step that would wait for capacity runs
on another harness instead. It is off by default. With the list unset no
overflow line, record or state file is written, and every step waits or fails
as this page describes.

A recipe step that names `agent_binary` or `stand_ins` does not overflow: the
pinned recipe runner sets `AMPLIHACK_OVERFLOW_HARNESSES=off` for each of its
turns, so that only the recipe decides who takes the step.

```toml
[agent]
overflow_harnesses = ["codex"]
```

Profile overflow moves a Claude step to another Claude login. Harness overflow
changes which CLI runs the step.

### When a step overflows

A step runs on an overflow harness in two cases:

| Case | When | `reason=` |
|------|------|-----------|
| No login with room | The step would start a capacity or login-change wait: the line before it would be `waiting_for_capacity`. | the `waiting_for_capacity` reason, such as `spend_limit` or `no_reset` |
| Rejected login | The step failed with no limit message, and the harness reported the rejected login itself (see below). | `login_rejected` |

The harness reports a rejected login on one line, read where a usage-limit
message is read: any line of stderr, or the last non-empty line of stdout.
In `-p` mode stdout is the model's answer, so text earlier in the answer is
never read. The line must have the harness's own shape, ignoring case:

- it opens with one of the not-logged-in phrases of the
  [profile command](./profile-command.md), after at most one log-level prefix
  such as `ERROR: `, and the phrase is followed by nothing or by
  punctuation (`Not logged in · Please run /login`); or
- it contains Claude's middle dot (`·`) and ends with `run /login`
  (`API Error: 401 … · Please run /login`).

An answer that mentions a login inside a sentence, as in "a user who is not
logged in is sent to /login", or quotes the harness's line before its last
line, does not count. This matters because an overflow attempt reruns the
whole step, so anything the step had already done would be done twice. An
answer whose last line is itself in one of these shapes still counts.

A reset wait within five hours does not overflow; the step waits for that
reset. When the login changed to one with room while the step was failing,
the step retries on its own harness first, as it does without overflow. With
the wait turned off (`recipe.usage_limit_wait = false`) a step that meets a
limit does not overflow, because there is no wait to replace. With the wait off
the list is still read for a step with an inherited profile and auto-switch on:
such a step overflows on a rejected login, and starts on the overflow harness
when an earlier step of the run left Claude.

For one usage limit a step is moved at most once. A move to another login of
the same program comes first, then harness overflow, then the wait, or exit
status `83` with the wait off. A step for which overflow has started an attempt
never ends with `83`: it ends with that attempt's result, or, when that attempt
met a limit or a rejected sign-in of its own, as this page describes under
[A limit on the overflow harness](#a-limit-on-the-overflow-harness). A caller
that names its own stand-ins sets `AMPLIHACK_OVERFLOW_HARNESSES=off`. An
overflow attempt that finds no program it can run writes no
`amplihack.launch.turned_away` line, and the step goes on as after a limit on
that harness (`overflow_ended reason=program_unavailable`).

The overflow attempt is a new run of the whole step: the same prompt, the
same tier and the same working directory, on the other harness. A step never
changes harness part way through. For Codex the step's system prompt and task
are given as the recipe runner gives them to a Codex step, and a tier word
such as `fast` is mapped by Codex's own column of the
[model tiers](./model-tiers.md). A concrete Claude model name is dropped. The
step's output is Codex's final message, and its exit code is Codex's.

A Codex attempt that exits 0 must leave a final message. If the message is
empty, missing or unreadable (a symlink in its place, over 64 MiB, a read
error), the step fails with exit code 1 and empty output. It never passes as
a success with nothing in it. The supervisor writes
`no_final_message harness=codex reason=<empty|missing|unreadable>`. A
missing or unreadable message is reported in the same way after a failed
attempt, which keeps its own exit code.

These steps never overflow:

- A step whose harness was chosen explicitly. The explicit sources are an
  `AMPLIHACK_AGENT_BINARY` you set (untagged, or with a tag amplihack does not
  recognise, or tagged for another binary), a value tagged as your own
  `agent.binary` (`user_config:<binary>`), and a configured `agent.binary`. A
  recipe step that sets its own harness does so through
  `AMPLIHACK_AGENT_BINARY` and counts as explicit. A value tagged
  `session:`, `tmux_server:` or `default:`, and no value at all, are not
  choices ([Active Agent Binary](./active-agent-binary.md#explicit-choices-and-harness-overflow)).
- A direct `amplihack claude -p` with no recipe run. Its harness was typed.
- A recipe step with no run folder (`AMPLIHACK_RUN_DIR`).
- A step not in the recipe runner's Claude form: `--system-prompt-file` with
  a bare `-p` and the task on stdin. A prompt in the arguments, an
  `--input-format` stream, or a system prompt file that cannot be read keeps
  the step on Claude.
- A Codex or Copilot step. Neither waits or overflows. A Codex step can move
  to another Codex account ([Codex limit messages](#codex-limit-messages)).

An explicit choice writes `skipped reason=explicit_choice`, a step not in
the runner's form `skipped reason=launch_form`, and a recipe step with no run
folder `skipped reason=no_run_dir`, once per step.

### Which harness runs it

The step runs on the first listed harness that:

1. has an overflow adapter. Codex is the one harness with one; `claude` and
   `copilot` are skipped as `no_adapter`;
2. is not the step's own harness (`primary`);
3. is installed where amplihack looks for it: `AMPLIHACK_CODEX_BINARY_PATH`,
   `CODEX_BINARY_PATH`, then `PATH` and the install folders. Nothing is
   started to check;
4. is logged in: Codex has `auth.json` in `$CODEX_HOME`, or in `~/.codex`
   when `CODEX_HOME` is unset.

Each entry passed over writes one `skipped harness=<name> reason=<why>` line
per step. With no harness left, the step waits, or fails, as it does without
overflow.

### Later steps of the run

When a step leaves Claude, the supervisor writes the run's overflow state,
`harness-overflow.json`, in the run folder. It contains what the Claude wait
would have waited for: its deadline, a digest of the login fingerprint (no
login value), and when the step left. Each later step reads it once as it
starts:

| Event | `returned reason=` |
|-------|--------------------|
| The wait's deadline has passed. | `reset` |
| The login fingerprint differs: the rotator swapped the login, `amplihack profile switch` ran, or the login was changed by hand. | `login_changed` |
| A login of Claude has shown room since the step left: the rotator recorded room on the login in `~/.claude`, or, with auto-switch on, another stored login has room. | `login_room` |

On any of these the step removes the state and runs on Claude. Otherwise it
starts on the overflow harness without launching Claude. A rejected login
returns on a login change only. Nothing watches the state between steps, and
no timer reads it.

### A limit on the overflow harness

When the overflow attempt meets a usage limit or a rejected login of its own,
the supervisor removes the state, writes `overflow_ended`, and the step goes
on as it would have without overflow: after a limit it starts the Claude wait
with its usual lines; after a rejected login it fails as it would have. It
tries no second harness. A step that started on the overflow harness runs on
Claude next. An overflow attempt that finds no program it can run ends the same
way, with `reason=program_unavailable`.

### What is recorded

Every line has the prefix `amplihack.recipe.agent_harness` and is written to
the step's stderr and to the recipe log (`AMPLIHACK_RECIPE_LOG`):

```
amplihack.recipe.agent_harness overflow from=claude to=codex reason=spend_limit
amplihack.recipe.agent_harness step harness=codex overflow_from=claude overflow_reason=spend_limit
amplihack.recipe.agent_harness returned to=claude reason=login_changed
amplihack.recipe.agent_harness step harness=claude
amplihack.recipe.agent_harness skipped harness=codex reason=not_logged_in
amplihack.recipe.agent_harness overflow_ended harness=codex reason=usage_limit
amplihack.recipe.agent_harness no_final_message harness=codex reason=empty
```

The `overflow` line takes the place of the `waiting_for_capacity` and `start`
lines of the wait the step did not make.

Each supervised step also appends one record to `agent-harness.jsonl` in the
run folder:

| Field | Value |
|-------|-------|
| `v` | `1` |
| `seq` | The record's position in the file, from 1. |
| `harness` | The harness the step's result came from: `claude`, `codex` or `copilot`. |
| `overflow_from` | The step's own harness, present only when `harness` is another. |
| `overflow_reason` | Why, present only with `overflow_from`: a `waiting_for_capacity` reason or `login_rejected`. |

The run summary prints an `Agent harnesses:` section after `Model tiers:`,
one line per record. It labels each line with its step id when the records
and the steps that ran line up, as the tier section does, and by record
number otherwise. The lines, the record and the state contain no harness
output, login, host or path.

## Limits of this behaviour

- A Codex step launched directly does not wait.
- `amplihack codex`, `copilot`, `gemini` and `agy` launches do not report a
  limit, a rate limit or a rejected sign-in by exit status `83`. They report
  only `program_unavailable`.
- A forged `session` or `weekly` line can keep a step waiting for up to five
  hours or seven days, and a forged `spend` line until its stated reset,
  within 62 days. It keeps
  the login out of rotation for one rotate cycle.
- No line reports how long a step has waited in total.
- A piped prompt is kept in memory for the life of the step and is not
  capped; a cap would be a budget that ends a step on a limit.
- A wait whose limit stated no usable reset, on a host with no rotator and no
  other stored login, waits until a person changes the login or stops the
  run. Nothing ends it on its own
  ([A wait with no deadline](#a-wait-with-no-deadline)).
- Where no file event can be had, the wait cannot see a login gain room or
  the login change. It ends at its reset, on a stop signal or when its
  session ends ([A wait with no file events](#a-wait-with-no-file-events)).
