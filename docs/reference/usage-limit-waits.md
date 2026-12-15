# Usage-limit waits and limit records

A supervised recipe agent step that meets a usage, spend or credit limit does
not end because of it. It records the limit for the login it ran under, waits,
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
another stored login under the auto-switch threshold, and when it does wait,
the wait also ends when a limit block recorded on another login it could move
to ends, whether or not it has run there ([Other logins](#other-logins)).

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
    - [The earliest-reset deadline](#the-earliest-reset-deadline)
    - [The login a wait names](#the-login-a-wait-names)
    - [A swap onto a full login](#a-swap-onto-a-full-login)
- [What a start line says it waits for](#what-a-start-line-says-it-waits-for)
- [The timed parts that remain](#the-timed-parts-that-remain)
- [A wait has no length setting](#a-wait-has-no-length-setting)
- [Codex credit exhaustion](#codex-credit-exhaustion)
- [Removed endings](#removed-endings)
- [Harness overflow](#harness-overflow)
    - [When a step overflows](#when-a-step-overflows)
    - [Which harness runs it](#which-harness-runs-it)
    - [Later steps of the run](#later-steps-of-the-run)
    - [A limit on the overflow harness](#a-limit-on-the-overflow-harness)
    - [What is recorded](#what-is-recorded)
- [Limits of this behaviour](#limits-of-this-behaviour)

## What ends a step and what does not

A limit never ends a supervised step. These end a step that has met one:

| Ending | Reason |
|--------|--------|
| A stop signal | Returns at once, also during a wait. |
| The session ends | Nothing is left to continue. |
| `recipe.usage_limit_wait = false` or `AMPLIHACK_USAGE_LIMIT_WAIT=0` | The operator turned the wait off, so the limit result is passed up at once (`skipped reason=disabled`). This is intended ([below](#turning-the-wait-off)). |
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
key or its variable; only an operator does.

`CI` does not turn the wait off. It used to, by default, and wrote
`skipped reason=ci`. A step under `CI=true` now waits like any other
([#2911](https://github.com/rysweet/amplihack-rs/issues/2911)), because `CI`
is exported by tools that only mean to suppress prompts. The delegation
layer in amplihack sets it for every delegated `claude -p`, so a recipe run
started from one ended at its first limit.

### A step that is not supervised

When the supervisor cannot start (Docker or auto mode, no profile store, no
private scratch directory, no stop-signal handler, or a first attempt that
never spawned), the step writes `skipped reason=not_supervised` and runs once
as a plain launch, which waits for nothing. The stop-signal handlers and the
socket they write to, which wakes a wait on a stop signal, are made together,
so a supervisor that cannot make the socket stands down in the same way
(`warning: the usage-limit wait cannot supervise this step (cannot catch stop
signals: ...); running it once`, with `auto-switch` in place of `the
usage-limit wait` when auto-switch is on). The conditions are listed in the
[profile reference](./profile-command.md#stdin-handling).

### The step timeout does not cut a wait

`AMPLIHACK_STEP_TIMEOUT` (`--step-timeout`, `recipe.step_timeout`) does not end
a limit wait. The setting has no effect at all
([#3869](https://github.com/rysweet/amplihack-rs/issues/3869)), and a wait
that ended at the step timeout used to be the only code that turned the
variable into an ending, for steps waiting on a limit alone
([#3037](https://github.com/rysweet/amplihack-rs/issues/3037)). It used to write
`failed reason=step_timeout`; it no longer does. A step's own YAML `timeout:`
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
reports every limit to the recipe runner as `Outcome::UsageLimit`
([#2334](https://github.com/rysweet/amplihack-rs/pull/2334)); the runner writes
it into the run's result as `failure_cause`
(`{"class":"usage_limit","origin":{...}}`), the run is classed `usage_limit`
and recorded as resumable, and the same command launched again resumes at the
step with its whole prompt. `issue_2911_prompt_loss_resumes` runs that path on
the pinned runner. No amplihack code relaunches a run by itself; whatever
started it does (auto-drive stops a drive as `USAGE_LIMIT`,
[auto-drive](./auto-drive-to-merge.md#usage-limits-are-not-stuck-or-hand-off)).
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

Every limit the supervisor sees is written to the rotator's ledger, for the
login the attempt ran under, before the wait is planned
(`note_limit_block` in `crates/amplihack-cli/src/commands/profile/rotate/step_block.rs`).
It returns nothing, so the record can never delay, refuse or end a step.

Two limits write no record, each with one `note:` line on stderr and in the
rotate log:

- a limit met on a credit login, an entry of the overflow order that is not
  an API-key profile. The rotator's own probe of that login decides whether
  it can serve. When the settings or the profile kinds cannot be read, the
  record is written as before;
- a limit on one model, a message about the Fable, Opus or Sonnet
  limit. The login can still serve every other model. The step records the
  limit for the login and model instead, and the rotator reads the login as
  having no room for that model while the record stands (issue #3706; see
  [A limit on one model](./profile-command.md#a-limit-on-one-model)).

A stop in a session that no step supervises reaches the same writers
through the `limit-resume` hook, which hands a limit stop on the rotator's
live login of a `~/.claude` session to `amplihack profile note-limit`
(issue #3392). It does so for a repeat delivery of a stop it has already
seen and for a print-mode session too, which it then leaves without a wait
(issue #3896). A record or block that already stands is kept as it is. See
[Resume decision](./profile-command.md#resume-decision).

A supervised step is left to the supervisor alone. Each supervised attempt
starts Claude with `AMPLIHACK_STEP_SUPERVISED` set to the attempt launch's
own process id, and the hook hands no print-mode stop on from a session
whose Claude process is a child of that launch. The supervisor knows
the step's `--model` and the hook does not, so only the supervisor can
apply the step's own rules: a spend limit that names no model, met on a
plan login by a step on one model, is recorded as a limit on that model
with no block (issue #3817), and a spend limit that states a window writes
a block of that window's kind (issue #3702). `note-limit` would write a
spend block for either, and the rotator would move off a login that still
serves every other model. An `amplihack` launch that is not itself a
supervised attempt removes the variable, so a step nested inside a
supervised one does not inherit it. A `claude` started directly from inside
a supervised step (by a tool call, or by a program that runs `claude`
itself) does inherit it, but its parent is a shell, Claude Code or that
program, not the launch the variable names. The supervisor never sees that
session's output, so the hook is its one witness and hands its print-mode
stop on.

A launch whose `claude` is a wrapper that starts Claude Code as a child,
rather than replacing itself with it, puts the wrapper between the launch
and Claude Code. The hook then does not count the session as the attempt,
and hands its print-mode stop on as well as the supervisor recording it.

```json
"overflow_blocked": {
  "work": { "at": 1792826100, "until": 1792843200, "reason": "spend_limit", "kind": "session_limit" }
}
```

| Field | Meaning |
|-------|---------|
| `at` | Epoch second the limit was met. |
| `until` | The stated reset, on the real clock, held to the kind's window (rule 3). |
| `reason` | Always `spend_limit`, the one value every version of the rotator accepts. |
| `kind` | The limit met: `session_limit`, `week_limit`, `spend_limit` or `credit_limit`. Every reader of a block ignores a field it does not know, so an older rotator still loads the record. |

Rules the writer keeps:

1. The ledger must already exist; a host with no rotator gains no file.
   A credit login is then asked about, before the reset is read.
2. The span must satisfy the ledger's rule (`until` after `at`, at most 62
   days), or nothing is written (`stated reset out of range`).
3. A `session` record ends at most five hours after `at` and a `weekly`
   record at most seven days after it. A genuine reset always lies inside its
   window. `spend` and `credits` keep the stated reset, within rule 2.
4. It waits at most 10 seconds for the ledger's lock. If the rotator still
   holds it, the step hands the block to the rotator, which applies it under
   the lock at its next cycle by these rules. Only a hand-off that cannot be
   written is reported as `rotator busy`.
5. An active block is not extended and raises no second alert.
6. At most 256 blocks are kept; expired ones are pruned first.
7. The write is atomic and keeps the ledger's owner-only permissions.

A `spend` limit stating no reset is recorded until the rotator's own spend
reset (00:00 UTC on the 1st of the next month). A `session`, `weekly` or
`credits` limit stating no reset writes no record (`no stated reset`).

A `session_limit` or `week_limit` record ends before its `until` as soon as
the rotator reads that login after `at` and the reading shows the window has
reset: that window resets more than five hours (session) or seven days (week)
after `at`, and both its figure and the reading's figure for it are below
100%. The cycle then treats the login by the ordinary rules and removes the
record, writing one `unblock:` line in the rotate log.

On a plan login, a record of any of the four kinds also ends as soon as a
reading of that login taken after `at` shows both its session and its week
below 100%, and the probe saw no spend limit: a plan login spends credit
only once a window is full, so with room in both no spend limit can reject
it. The cycle removes it with one `unblock:` line. Auto-switch applies the
same test to the login's entry in `usage.json`, read-only, so its takeover
check, its selection and the earliest-reset deadline below treat the record
as ended even on a host with no running rotator; there the record stays in
the ledger until its `until`. A record without `kind` stands until its
`until`. A rotator from an older binary that saves the ledger drops `kind`,
and the record then stands until its `until`. See
[A spend limit blocks the login the step ran under](./profile-command.md#a-spend-limit-blocks-the-login-the-step-ran-under).

```
2026-11-21T18:05:00Z ALERT: login work hit its weekly limit; blocked until 2026-11-23T00:00:00Z
```

## Which wait a limit starts

| Limit | Wait | Ends on | Deadline (`bound=`) |
|-------|------|---------|---------------------|
| Reset within five hours | reset wait | the reset plus 120 s, a login with room, or a login change | the reset plus 120 s (`reset+margin`) |
| Reset more than five hours away | capacity wait | the reset plus 120 s, held to the kind's window, a login with room, or a login change | the held reset plus 120 s (`reset+margin`) |
| Reset not readable | capacity wait | a login with room, or a login change | none (`none`) |
| Reset already behind the clock | capacity wait | a login with room, or a login change | none (`none`) |
| A bare `429` that another login could take over | capacity wait | a login with room, or a login change | none (`none`) |
| Spend limit stating no reset | login-change wait | the login in `~/.claude` changing | none (`none`) |
| Spend limit met on a credit login by a step on `~/.claude` that writes a block there, whatever reset it states | login-change wait | the login in `~/.claude` changing, or the block on the credit login no longer standing | none (`none`) |
| Spend limit met by a step under an inherited profile that is a credit login, that writes a block there, whatever reset it states, while a rotator is running for the profile root | login-change wait | the block on the credit login no longer standing | none (`none`) |
| Credits (Codex) reaching the Claude supervisor | capacity wait | a login with room, or a login change | none (`none`) |

Every wait also ends on a stop signal or the end of the step's session, which
end the step rather than retry it.

The `start` line of each wait names the limit and the events in this table:
see [What a start line says it waits for](#what-a-start-line-says-it-waits-for).

The rows above the credit-login row are for a step whose attempt started on a
plan login, and they are unchanged for plan logins. A credit login is an
entry of the `overflow=` order that is not an API-key profile. A spend limit
met on one is that login's own limit (a member's individual spend limit, for
example), and other logins go on answering calls while it stands, so a step on
`~/.claude` waits for the rotator to move another login in
([#3627](https://github.com/rysweet/amplihack-rs/issues/3627)). It does not
wait for the date in the message, and a reading that shows room does not end
the wait, because logins that answer calls can read 100%. The limit writes a
block on the credit login, which keeps the rotator off it until a call on it
is accepted. The rotator makes that call on each cycle while the block
stands, and when it is accepted it lifts the block. The wait reads the block
after each write to the rotate ledger, by the rule the rotator itself uses
(a block stands until its end), and it ends when the block it read standing
no longer stands:

- `block lifted` when it stopped standing before its own end, so a step
  whose login stayed live runs again once that login answers calls;
- `block ended` when it reached its own end with no call on the login
  accepted. The rotator calls a login only while its block stands, so it
  makes no more calls for this one, and the wait does not outlive the block.
  The rotator's next write to the ledger wakes the wait; no timer is set.

A block the step handed to a busy rotator, because the rotator held the
state lock, is the wait's baseline from the moment it is handed on, so a
cycle that applies it and lifts it before the wait next reads still ends the
wait. On a host with no other login to move to, no accepted call and a block
that has not reached its end, nothing ends the wait except
`amplihack profile switch` or a stop signal: no other timed bound is added,
for the reason given in [A wait with no deadline](#a-wait-with-no-deadline).
The step is attributed to the login it started on, and only when that login
did not move while the attempt ran (issue #3783). When a swap record was
written during the attempt, or the live login at the limit differs or cannot
be read, the limit is attributed to no login and the step takes the wait for
an unknown login, so a credit login's limit never starts a wait keyed on a
plan login moved in while the attempt ran.

The credit-login wait exists because of the block, so a spend limit that
writes no block on the credit login never takes it: nothing would end a wait
for a block that is never written. Whether the limit writes one is read from
the message, by the rules the block write applies, and never from the ledger
the step has just written to. Three spend limits write none, and each takes
the plan-login rows above, on `~/.claude` and under an inherited profile
alike:

- a limit on one model, such as the Fable limit, which leaves the login free
  for every other model: a reset wait, or a capacity wait to the stated
  reset held to the 62-day span (`reset_too_far`). The record it writes for
  the login and model adds an end to that wait and holds back a login
  change; see
  [A limit on one model on a credit login](#a-limit-on-one-model-on-a-credit-login);
- a stated reset already behind the clock: a capacity wait with no deadline
  (`passed_reset`), which a login with room or a login change ends;
- a stated reset more than 62 days away, beyond the span a block may cover: a
  capacity wait held to 62 days (`reset_too_far`), which a login with room
  also ends.

A step under an inherited profile that is a credit login takes the
credit-login wait as well. It keeps its login whatever the rotator does,
because the rotator swaps logins into `~/.claude` and no other directory, so
for that step the end of the block is the one end of the wait. It does not
wait for the date in the message either. The wait also watches the rotate
ledger, where the block is kept. Such a step takes the wait only while a
rotator will make the calls that lift the block, which is read from the
rotator's own state and never from the block the step has just written: a
rotator is running for the profile root, the settings file does not turn
rotation off, and the rotate ledger exists. The step's own
`AMPLIHACK_CLAUDE_AUTO_SWITCH` is not read for this, because it says whether
the step moves to another profile, not whether the rotator runs its cycles.
With no rotator running, or one the settings file leaves idle, nothing would
lift the block, and a spend limit met there takes the plan-login rows above
even though the step's block stands: a stated reset is waited for, held to
the spend span, and a login with room ends the wait. A step under an
explicit `CLAUDE_CONFIG_DIR` takes the plan-login rows too.

A stated reset is held to its kind's window, as the limit record holds it:
five hours for `session`, seven days for `weekly`, and the 62-day span for
`spend`. A weekly limit days away is therefore waited for once, to its reset,
and the agent runs again there. The step cannot tell the harness's message
from a model that printed one, and the hold bounds how long a forged message
can hold it.

A login-change wait is never ended by a capacity reading, because a reading
reports session and weekly windows and never organisation credit.

A bare `429` rate-limit envelope is not a limit. With another login that
could take over it becomes a capacity wait with `reset=none`; without one the
step writes no wait line and hands the `429` back to the recipe runner.

No wait is planned with a deadline of now. A reset already behind the clock
becomes a capacity wait with no deadline, so the retry does not meet the same
limit in a loop.

## A limit on one model on a credit login

A step whose attempt started on a credit login and met a limit on one model,
such as the Fable limit, keeps the wait the rows above give it: a reset wait
to the stated reset, or a capacity wait. It writes no block. It records the
limit for the login and the model in the rotate ledger, with `credit` set, and
that record ends at the reset the message stated, which can be up to a month
away ([#3768](https://github.com/rysweet/amplihack-rs/issues/3768); see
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
  wait keeps the gate it had before #3768.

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
| `spend_limit` | A spend limit stating no reset, or a spend limit met on a credit login that writes a block there. | `none` |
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
and a spend limit stating no reset or met on a credit login that writes a
block there (the login-change wait). Nothing records when such a limit
lifts, so the wait waits for the events it can see: a login with room, a
login change, or, for a credit login, the end of its block. It does not end
on a timer.

This follows the rule in
[#2911](https://github.com/rysweet/amplihack-rs/issues/2911): "When nothing
can be known about when room returns, it still waits, and says plainly in its
log and its run status that it is waiting for capacity and why, so an
operator can see it; it does not end."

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
| The block on the credit login the step started on ends before its own end: the rotator lifted it after a call on the login was accepted, or a person ran `amplihack profile overflow clear` (a credit login's spend-limit wait only) | `block lifted` | the step runs again on the login now live, or under its inherited profile |
| The block on the credit login the step started on reaches its own end with no call on the login accepted, read at the rotator's next write to the ledger (a credit login's spend-limit wait only) | `block ended` | the step runs again on the login now live, or under its inherited profile |
| The rotator points new launches at an in-use credit login through the default pointer, and the pointer did not name that login when the step's attempt was launched (a step on `$HOME/.claude`; see [#3733](https://github.com/rysweet/amplihack-rs/issues/3733)) | `credit pointer` | the step runs again on that credit login, since the retry resolves its launch again; the login in `~/.claude` stays as it was |
| The login in `~/.claude` changes to a login the rotator records with no room (a step on `$HOME/.claude` with a rotate ledger) | `login full` | no retry: a wait for that login starts at once ([A swap onto a full login](#a-swap-onto-a-full-login)) |
| A stop signal | `signal` | the step ends |
| The process that started the step exits | `session ended` | the step ends |

A login-change wait takes only `login changed`, `block lifted`,
`block ended`, `credit pointer`, `login full`, `signal` and
`session ended`: no capacity reading ends it
([Login-change wait](./profile-command.md#login-change-wait)). Of those,
`block lifted` and `block ended` end only a credit login's spend-limit wait.
A login change in the same write as the block's end names the end
`login changed`. A login change, or another login's room, seen in the same
pass as the credit pointer names the end too; `credit pointer` comes before
`login full`, so a step is moved to the credit login rather than made to
wait for a full one. A step whose attempt already ran on the credit pointer
and met a limit there is not ended `credit pointer` by the same pointer. A retry after `block ended` does not claim the login takes
calls again, because no call on it was accepted.

One rotator write can both change the login and record room. Such a write
ends the wait `rotator capacity`. Before a wait that reads capacity ends
`login changed`, it reads the rotator's capacity again, so the end does not
depend on when the rotator's write lands during the wait's reads
([#3124](https://github.com/rysweet/amplihack-rs/issues/3124)).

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

On 21 November 2026 a recipe step logged
`start reason=usage_limit account=unknown ... bound=reset+margin` and waited
nearly two hours for its own login's reset while other stored logins could
have run it ([#2967](https://github.com/rysweet/amplihack-rs/issues/2967)).
None of the rules below adds a timer, a polling loop, a count or a gate.

### Moving to another login before a wait

Whenever an attempt of an auto-switch step meets a usage limit, the step
first moves to another stored login by the ordinary
[candidate selection](./profile-command.md#candidate-selection), whether or
not it has already waited. Before #2967 a step that had waited once was
never moved again. The moves end because each one adds a login to the step's
tried set; then the step waits. A step with auto-switch off, or on
`~/.claude`, does not move itself.

### The earliest-reset deadline

Every limit a step meets records a block on its login in the rotate ledger,
ending at the reset the message stated
([The limit record](#the-limit-record)), and the rotator records blocks of
its own. The rotator wakes when a block ends. While auto-switch is on, a
step's wait also ends at the earliest block end recorded on any other login
the step could move to, plus 120 s, when that comes before its own deadline
or it has none. Its start line then says `bound=earliest_reset+margin`, and
its `reset=` field is still the step's own limit's reset. The retry runs on
that login.

The logins whose blocks count are:

- every login the step has run on, each of which the
  [candidate selection](./profile-command.md#candidate-selection) chose for
  it;
- every other stored login the candidate selection could move the step onto
  once its block ends, whether or not the step has run there: a plan login
  (never an overflow or API-key profile, whose spend the overflow gate
  decides), not excluded, not holding another account's login nor leased to
  another directory, and holding its own login.

A step's record on a plan login that the login's stored reading shows has
ended ([The limit record](#the-limit-record)) is not read here: the login can
take the step now, through the selection, so its block does not time a wait.

The inherited login is never one: its own reset already times the wait. In
the reported run the step had run on one login of 23, so the second list is
the one that ends its wait.

```
amplihack.recipe.usage_limit_wait start reason=usage_limit harness=claude reset=2026-11-21 23:50:00 -08:00 until=2026-11-21 22:32:00 -08:00 bound=earliest_reset+margin limit=session ends_on=reset_or_room
amplihack.recipe.usage_limit_wait end reason=reset reached
amplihack.recipe.usage_limit_wait resume attempt=2
amplihack: the earliest recorded reset among this step's logins has passed; rerunning this step under profile "lab" (auto-switch)
```

The retry is not checked first: no reading is taken after the block ends,
and none is required. That has a cost when the block's end is wrong about
the login, for example when its weekly window is still used up. The retry
then spends one whole attempt, with the prompt's tokens, before it meets the
limit. That limit is recorded like any other, the login joins the step's
tried set, its new block times the next wait, and the step goes back to the
move-or-wait loop. A block that has ended cannot end a second wait.

Nothing is predicted from a usage reading. A host the rotator has never run
on has no rotate ledger and records no block, so its waits end at their own
reset. With auto-switch off the step may not move, so no other login's block
ends its wait. Another login whose window resets is still seen through the
wait's existing checks: a reading with room, or a rotator cycle with
capacity. A login-change wait is never shortened.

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
either login ([#3754](https://github.com/rysweet/amplihack-rs/issues/3754)).

Two changes follow.

**The rotator records an overflow login's room from its spend block.** A
cycle that leaves a marked overflow profile live (its `last_cycle.overflow`
is `in` or `on`) writes `live_room: true` unless a spend block stands on that
profile: its own block, or the API-key block for the API-key profile. This is
the test the swap record already used for `overflow.spend_block` (#3484). A
credit profile in use often reads 100% of its plan week, so its plan figures
say nothing about room. Every other login keeps the plan rule: its session
below `--session-at` and its week below 100%. A wait therefore ends, and the
step runs again, when the rotator moves onto an overflow login or stays on one
with no block standing.

**A swap onto a full login starts that login's own wait.** The room gate
still holds such a swap back from running the step again. When a wait for a
step on `$HOME/.claude`, or the check made before a wait starts, sees the
login change to a login the rotate ledger records with no room (its
`live_room` is `false` or absent, or the cycle is not one with capacity):

1. It reads the rotator's capacity once more. If the ledger now records room,
   the wait ends `rotator capacity` and the step runs again, as before.
2. Otherwise the wait ends `end reason=login full`, which earns no retry and
   claims nothing about the login, and a wait for the new login starts at
   once. That wait's recipe-log `account=` is the new login, and its `limit=`
   comes from the rotator's swap record (`<rotate dir>/swap.json`) for that
   login: `spend` for an overflow login a spend block stood on, `weekly` when
   the week read 100% or more, otherwise `session`, and `unknown` when no swap
   record names that login.
3. Its deadline is the earlier of the reset the rotate ledger records for a
   block on the new login and the replaced wait's own deadline, and there is
   none when neither exists. No timer is added.
4. It ends when the rotator records room for the login now live
   (`rotator capacity`), when the login changes again to one with room
   (`login changed`), at its deadline, on a stop signal or at the end of the
   session. At a deadline from the reset the rotate ledger records for a
   block on the new login it ends `reset reached`. At the deadline it kept
   from the replaced wait it ends `inherited deadline`
   ([#3757](https://github.com/rysweet/amplihack-rs/issues/3757)): nothing
   recorded room on the new login, so the step runs again once, and a limit
   on that retry is not logged `reentered`. Two kept deadlines still end
   `reset reached`: one equal to the new login's own recorded reset plus the
   margin, which is taken as that login's, and one with
   `bound=earliest_reset+margin`, the recorded end of another login's block,
   where the retry moves to that login and a limit on it is logged
   `reentered`. A further change to another full login repeats these steps.

A capacity reading counts for the new wait if it was taken after the step met
its limit, as it would have for the wait it replaced.

The rule is closed. A rotate ledger that cannot be read, or one whose live
login is the one already waited on, is not a full login: the wait goes on as
before. A login-change wait (a spend limit) is not held to the room gate, and
a step under an inherited profile or an explicit `CLAUDE_CONFIG_DIR`, or on a
host with no rotate ledger, is unchanged.

## What a start line says it waits for

Every `start` line ends with two fields, in both sinks
([#3754](https://github.com/rysweet/amplihack-rs/issues/3754)):

| Field | Values | Meaning |
|-------|--------|---------|
| `limit=` | `session`, `weekly`, `spend`, `credits`, `unknown` | The limit the wait is for, as the limit message named it. A login-change wait is always `spend`. A wait for a limit read from the auto-switch readings, or a bare `429`, is `unknown`. A wait started for a full login takes the kind the swap record read |
| `ends_on=` | `reset_or_room`, `room`, `login_change` | What may end the wait. `reset_or_room`: its deadline, or before it a login with room or a change to one. `room`: no deadline; only a login with room or a change to one. `login_change`: a login-change wait, ended by the login changing or, on a credit login, by the end of its block |

Both are closed sets; no text from the harness reaches either. The fields are
appended after `bound=`, so a reader that matched the line up to `bound=`
still matches it:

```
amplihack.recipe.usage_limit_wait start reason=usage_limit harness=claude reset=2026-10-18 08:30:00 -07:00 until=2026-10-18 08:32:00 -07:00 bound=reset+margin limit=session ends_on=reset_or_room
```

In the recipe log `account=<login>` takes the place of `harness=`, as before.

## The timed parts that remain

| Part | What it is | What it does not do |
|------|------------|---------------------|
| The reset deadline | A wait whose limit stated a reset still ahead ends at that reset plus 120 s (`bound=reset+margin`), the reset held to its kind's window. The reset passing is a limit event: the failed login has recovered. | It never applies to a wait whose limit stated no usable reset. |
| The earliest reset of another login | With auto-switch on, a wait ends at the earliest end of a limit block recorded on another login the step could move to, plus 120 s, when that comes first (`bound=earliest_reset+margin`), and the retry runs on that login ([The earliest-reset deadline](#the-earliest-reset-deadline)). | It never applies to a login-change wait, and it never makes a deadline later. |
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
agent again on a login that may still be spent, which
[#2911](https://github.com/rysweet/amplihack-rs/issues/2911) rules out: "No
retry counts and no wall-clock budget that ends a run; remove the paths above
rather than raising their numbers."

`recipe.usage_limit_max_wait_secs` has been removed from the config schema. A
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
(`AMPLIHACK_USAGE_LIMIT_WAIT`). `false` or `0` turns the wait off, and the
limit is passed up at once as `skipped reason=disabled`
([Turning the wait off](#turning-the-wait-off)).

## Codex limit messages

Codex prints these limit lines (#2911, #2952). Each is classed `usage_limit`,
and none states a reset, so each starts a capacity wait.
`credit balance is too low`, the Anthropic API message, still classes
`environmental`.

| Line | Kind | Failure class signal |
|------|------|----------------------|
| `Your workspace is out of credits. Add credits to continue.` | `credits` | `your workspace is out of credits` |
| `Your workspace is out of credits. Ask your workspace owner to refill in order to continue.` | `credits` | `your workspace is out of credits` |
| `Usage limit reached. You've reached your usage limit. Increase your limits to continue using codex.` | `session` | `usage limit` |
| `agent step failed: Codex exec failed with status exit status: 1: service rate limit; retry later or check account quota` | `session` | `retry later or check account quota` |

| Reader | Rule |
|--------|------|
| The recipe runner's failure class | The signal anywhere in a failed step's evidence, in any case. |
| The usage-limit wait | The line must be a whole standard-error line, or the last non-empty standard-output line. It may start with one log level, `ERROR: `, `WARN: ` or `WARNING: `, in capitals and followed by one space. The credits and usage-limit phrases must then open the line and be followed by a delimiter or nothing. The service rate-limit phrase must open the line, or end a line that opens with `Codex exec failed with status ` or `agent step failed: Codex exec failed with status `. Prose that mentions a phrase does not start a wait. |

A Codex step launched directly with `amplihack codex` is not supervised, so
its credit exhaustion is classed but does not wait
([#2949](https://github.com/rysweet/amplihack-rs/issues/2949)).

## Removed endings

| Was | Now |
|-----|-----|
| `skipped reason=reset_too_far` | a capacity wait that ends at the reset |
| `skipped reason=no_reset` | capacity wait |
| `skipped reason=spend_limit` (no stated reset) | login-change wait |
| `skipped reason=already_waited`, `failed reason=already_waited` | not written; the step waits again |
| `failed reason=capacity_expired`, `end reason=capacity expired` | not written; a capacity wait with no usable reset has no deadline ([A wait with no deadline](#a-wait-with-no-deadline)) |
| `failed reason=spend_limit`, `end reason=max reached` | not written; a login-change wait has no deadline |
| `bound=max_wait`, `recipe.usage_limit_max_wait_secs`, `AMPLIHACK_USAGE_LIMIT_MAX_WAIT_SECS` | `bound=none` and `until=none`; the key is an unknown key and the variable is not read ([A wait has no length setting](#a-wait-has-no-length-setting)) |
| `no_file_events` followed by a read of the files at each progress line, or a sleep in one-second slices | the wait reads nothing on a timer ([A wait with no file events](#a-wait-with-no-file-events)) |
| `failed reason=step_timeout`, `bound=step_timeout` | not written ([#3037](https://github.com/rysweet/amplihack-rs/issues/3037)) |
| `skipped reason=ci`, the wait off by default under `CI` | not written; the step waits ([Turning the wait off](#turning-the-wait-off)) |
| `skipped reason=piped_prompt` | the copy is kept in memory and replayed; a step whose copy cannot be set up is not run; a prompt cut short is `failed reason=prompt_cut_short` ([#3036](https://github.com/rysweet/amplihack-rs/issues/3036)) |

`reset_too_far`, `no_reset` and `spend_limit` remain as the `reason=` of a
`waiting_for_capacity` line.

## Harness overflow

With [`agent.overflow_harnesses`](./user-config.md#agentoverflow_harnesses)
or `AMPLIHACK_OVERFLOW_HARNESSES` set, a step that would wait for capacity runs
on another harness instead. It is off by default. With the list unset no
overflow line, record or state file is written, and every step waits or fails
as this page describes.

```toml
[agent]
overflow_harnesses = ["codex"]
```

Harness overflow is not the profile overflow of
[#1606](https://github.com/rysweet/amplihack-rs/issues/1606), which moves a
Claude step to another Claude login.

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
limit ends as it does without overflow, because there is no wait to replace.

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
- A Codex or Copilot step. Neither is supervised, so neither waits or
  overflows ([#2005](https://github.com/rysweet/amplihack-rs/issues/2005)).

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
Claude next.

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

- A Codex step launched directly is not supervised and does not wait
  ([#2949](https://github.com/rysweet/amplihack-rs/issues/2949)).
- A forged `session` or `weekly` line can keep a login out of rotation, and a
  step waiting, for up to five hours or seven days, and a forged `spend` line
  until its stated reset, within 62 days
  ([#3005](https://github.com/rysweet/amplihack-rs/issues/3005)).
- No line reports how long a step has waited in total
  ([#3003](https://github.com/rysweet/amplihack-rs/issues/3003)).
- A piped prompt is kept in memory for the life of the step and is not
  capped; a cap would be a budget that ends a step on a limit.
- A wait whose limit stated no usable reset, on a host with no rotator and no
  other stored login, waits until a person changes the login or stops the
  run. Nothing ends it on its own
  ([A wait with no deadline](#a-wait-with-no-deadline)).
- Where no file event can be had, the wait cannot see a login gain room or
  the login change. It ends at its reset, on a stop signal or when its
  session ends ([A wait with no file events](#a-wait-with-no-file-events)).
- On a host the rotator has never run on, no block is recorded, so a wait
  ends at its own reset or on a reading with room, not at another login's
  reset.
- The retry after an earliest-reset wait takes no reading first. A block end
  that was wrong about its login costs one attempt
  ([The earliest-reset deadline](#the-earliest-reset-deadline)).
