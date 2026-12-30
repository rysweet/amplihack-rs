# Await-Answer: Pausing a Run on an Event

A recipe run can pause until an event happens: an owner's answer, an answer
file or comment, another pull request's merge, or a check result (issue
#3931). A paused run leaves a record in its run folder and no process behind,
so it spends no tokens and no CPU while it waits. `amplihack recipe resume`
starts the same run again, under the same run id and with its saved context,
once the event has happened.

Nothing in the pause or resume path sleeps, sets a timer or polls. Waking a
paused run is the job of whatever calls `recipe resume`: an operator, a
supervisor reacting to a run-end event, a hook, or a configured source's own
notifier.

## Contents

- [The await-answer recipe](#the-await-answer-recipe)
- [Event kinds](#event-kinds)
- [Configured event sources](#configured-event-sources)
- [amplihack recipe await](#amplihack-recipe-await)
- [The pause record](#the-pause-record)
- [Exit 86](#exit-86)
- [amplihack recipe resume](#amplihack-recipe-resume)
- [amplihack recipe close-run](#amplihack-recipe-close-run)
- [How the drive recipes use it](#how-the-drive-recipes-use-it)
- [A step that fails before the goal loop ends](#a-step-that-fails-before-the-goal-loop-ends)
- [Known limits](#known-limits)
- [Related](#related)

## The await-answer recipe

`amplifier-bundle/recipes/await-answer.yaml` has one bash step,
`await-event`, which runs `amplihack recipe await` once. A recipe pauses by
running it as a sub-recipe.

| Context key | Meaning | Default |
| --- | --- | --- |
| `event_kind` | `question`, `answer`, `pr-merge`, `check`, or the name of a configured source | `question` |
| `event_params` | The event's parameters, one JSON object | `{}` |
| `question` | The question asked, for a `question` and for the listing | empty |
| `owner` | Who answers | empty |
| `target` | The pull request URL the pause is about | empty |
| `pr_number` | With no `target`, a pull request number in the checkout's GitHub `origin` | empty |
| `resume_step` | The step that resumes the work, recorded as `step` | empty |
| `autodrive_state_dir` | The drive's state folder, recorded for the resumed run | empty |

When the event has already happened, the step succeeds and `await_result`
holds what was found, in the shape given under [Event kinds](#event-kinds).
Otherwise the step exits 86 and the run pauses.

A recipe may use it more than once. Each step waits for its own event: see
[The answered-pause record](#the-answered-pause-record). Give each such step
its own `resume_step`. A step with a `resume_step` is named by its kind and
that step, so its question or parameters may differ from one attempt to the
next.

```yaml
- id: "wait-for-dependency"
  type: "recipe"
  recipe: "await-answer"
  context:
    event_kind: "pr-merge"
    event_params: '{"repo":"owner/name","pr":412}'
    resume_step: "wait-for-dependency"
    owner: "the maintainer"
```

## Event kinds

Each check runs once per call. A check that cannot run (a bad parameter, `gh`
failing) is an error, not "not yet". The exceptions are in the check
`recipe await` makes before it pauses: an unread [`pr_end`](#event-kinds) pull
request, and a read stopped by [GitHub's spent
allowance](#a-spent-github-allowance).

A step that reads `await_result` sees one JSON object, not the bare result:

```json
{
  "event": "occurred",
  "kind": "pr-merge",
  "result": {"kind": "pr-merge", "outcome": "merged", "repo": "owner/name", "pr": 412},
  "for": {"kind": "pr-merge", "step": "wait-for-dependency"}
}
```

`result` is what the last column of the table shows. `for` names the pause the
value answers. With a `--step` it is `{"kind", "step"}`: the kind and that
step alone. Without one it is `{"kind", "params"}`: the kind and the
parameters as the step gave them. The `question`, `owner` and `target` text is
never part of it, so a question worded differently in a later attempt is still
the same pause.

| Kind | Parameters | Happened when | `result` |
| --- | --- | --- | --- |
| `question` | `question`, `owner`, `target`, `pr_end` (all optional) | A guidance entry newer than the recorded guidance mark is in the run's guidance folder or, when `target` is a pull request URL, that pull request's guidance folder. With `pr_end` (a pull request URL), also when `gh pr view` reports that pull request `MERGED` or `CLOSED`; guidance is read first. A `pr_end` that is not a pull request URL is refused at pause time. | `{"kind":"question","entry":<name>}` (with `pr_end` and `pr` added when the pull request is already merged or closed), or `{"kind":"question","pr_end":"merged"\|"closed","pr":<url>}` |
| `answer` | `path` (absolute) | The file exists, is a regular file owned by this user and is not a symlink. A symlink, another user's file or a non-regular file is refused. | `{"kind":"answer","path","text"}`, text capped at 16 KiB |
| `answer` | `comment_on` (pull request URL), `after` (comment id or RFC 3339 time, optional), `author` (GitHub login, optional) | A comment on that pull request has an id above `after`, or was created after it, and, with `author`, was written by that login (case-insensitive). With no `after`, `recipe await` sets it to the newest comment id on the pull request when the run pauses (0 when there is none; the time of the pause when [GitHub's allowance is spent](#a-spent-github-allowance) and so stops the read for this missing mark, while a given or successfully read mark stays), so no comment already there answers it, the run's own and bot comments among them. A later comment counts whoever wrote it, unless `author` names a login. An `after` that is not a comment id or an RFC 3339 time, or an `author` that is not a login, is refused at pause time. | `{"kind":"answer","comment_id","author","url","text"}` |
| `pr-merge` | `repo` (`owner/name`), `pr` (number) | `gh pr view` reports `MERGED` or `CLOSED` | `{"kind":"pr-merge","outcome":"merged"\|"closed","repo","pr"}` |
| `check` | `repo`, `ref` (branch or SHA), `name` (optional) | Every check run on the ref (or every run with that name) has status `completed`, or has both a conclusion and a completion time, and there is at least one | `{"kind":"check","ref","checks":[{"name","conclusion"}]}` |

A `question` answered by guidance is the usual pause of a drive. The answer is
written with `amplihack recipe guide <run_id | PR URL>`, and the resumed run
reads it as any guidance entry.

A drive's question names its pull request in `pr_end`, so the owner may also
answer it by merging or closing the pull request by hand. This holds for the
goal loop's pauses, the pause `recipe run` writes for a failed step, and the
`light-eligibility` fault. The question written when `close-run` fails has no
`pr_end`: that pull request is already merged or closed, so only the
operator's answer wakes it.

When `recipe await` cannot read a `pr_end` pull request (`gh` fails), it
treats that as not yet, says so on standard error and writes the record, so
the run still pauses. In `recipe resume` the same failure is an error: the
run stays paused and nothing starts.

### A spent GitHub allowance

The check `recipe await` makes before it pauses also treats a read for `check`,
`pr-merge` or `answer` on a comment as not yet when GitHub's allowance is spent:
`gh` exits 75, or it fails and its standard error says `rate limit exceeded`,
`rate limit already exceeded`, `secondary rate limit`, `abuse detection` or
`HTTP 429`. The run says on standard error that the state could not be read and
pauses. Any other failure ends `recipe await` with exit 1 at once, for example
an unknown commit, a repository that does not exist, a failed sign-in or a
plain HTTP 403. `recipe resume` is not affected: there the limit is an error
and the run stays paused.

When the limit stops the read that gives an `answer` its comment mark, the run
pauses without reading the comments again. The record's params hold the time of
the pause, taken after that read, in `after`, equal to `paused_at`, and
`"mark_missing": true`. A comment created after that time answers, if it also
matches `author` when one is given. GitHub gives a comment's time to the second,
so a comment written in the same second as the pause does not count. The time is
the host's clock, which is expected to be synchronised.

## Configured event sources

A deployment adds its own event source, for example a chat channel or a
service, in the user configuration file alone. Product code ships only the
four kinds above.

```toml
# ~/.amplihack/config.toml
[await.sources.chat]
command = ["/usr/local/bin/chat-answer", "--channel", "ops"]
```

- The table is read only from the user file. In a project file it is ignored
  with a diagnostic, because a project file arrives with a repository someone
  else wrote.
- `command` is an argument list. Its first element must be an absolute path.
  No shell runs it. At most 64 arguments.
- A source name is lowercase letters, digits, `-` and `_`, starts with a
  letter, and cannot be a built-in kind.
- The command runs once per check, with the event params as JSON on stdin.
  Exit 0: the event happened, and stdout (one JSON value, or nothing) is the
  result. Exit 1: not yet. Any other exit is an error. Stdout is read up to
  1 MiB.

A step pauses on it with `event_kind: "chat"`. The name is checked against the
configuration when the run pauses, so a missing source fails at once instead
of pausing for ever.

## amplihack recipe await

```bash
amplihack recipe await --kind KIND [--params JSON] [--run-dir PATH]
  [--recipe RECIPE] [--step STEP] [--target URL] [--owner OWNER]
  [--question TEXT] [--context-file PATH] [--working-dir PATH]
  [--autodrive-state-dir PATH] [--guidance-mark ENTRY] [--pause-if-answered]
  [--answered JSON]
```

| Option | Meaning | Default |
| --- | --- | --- |
| `--kind` | The event kind | required |
| `--params` | The event's parameters, one JSON object, at most 32 KiB | `{}` |
| `--run-dir` | The run folder. Its name is the run id. | `AMPLIHACK_RUN_DIR` |
| `--recipe` | The recipe `recipe resume` starts again | the recipe in `run.json` |
| `--step` | The step that resumes the work | empty |
| `--target`, `--owner`, `--question` | Shown by `recipe waiting`. For a `question`, also filled into the params when the params lack them. | empty |
| `--context-file` | A file holding the recipe context to save, one JSON object | `resume-context.json` in the run folder |
| `--working-dir` | The folder `recipe resume` starts the recipe in | the `cwd` in `run.json` |
| `--autodrive-state-dir` | The drive's state folder | empty |
| `--guidance-mark` | The guidance entry a `question`'s answer must be newer than | the newest entry now |
| `--pause-if-answered` | Pause even when the event has already happened, so `recipe resume` starts the run again at once with the answer | off |
| `--answered` | The `await_result` a resumed run was given. The step first looks for its own answer and, when it has one, prints it and exits 0 without checking the event. See [The answered-pause record](#the-answered-pause-record). | none |

It checks the event once. When the event has happened, it prints
`{"event":"occurred","kind","result","for"}` and exits 0. Otherwise it writes
the pause record, prints
`{"event":"paused","kind","run_id","record","occurred":false,"exit":86}` and
exits 86. With `--pause-if-answered`, an event that has already happened is
also recorded and exits 86, with `"occurred":true`: the record keeps the same
mark, so `recipe resume` finds the event at once. A run folder that is missing or relative, an unknown kind, or
params that do not suit the kind, exit 1 with nothing written.

`recipe run` saves the run's operator inputs as `resume-context.json` in the
run folder when it starts, so a step that pauses does not have to pass them.

## The pause record

`<run folder>/await.json`, written atomically with mode 0600 and never
through a symlink. The saved context is `<run folder>/await-context.json`,
also 0600. Keys that name a secret (`TOKEN`, `SECRET`, `PASSWORD`,
`CREDENTIAL`, `API_KEY` and similar) are left out of the saved context.

```json
{
  "version": 1,
  "kind": "paused",
  "run_id": "5b9d0f6e-77a2-4f0b-b1c4-0e3a9d2c6f81",
  "recipe": "auto-drive-to-merge",
  "step": "goal-loop",
  "event": {"kind": "question", "params": {"question": "Merge now?", "owner": "the maintainer"}},
  "resume": {
    "recipe": "auto-drive-to-merge",
    "context_file": "await-context.json",
    "working_dir": "/home/me/src/project",
    "autodrive_state_dir": "/home/me/.amplihack/runs/5b9d.../autodrive",
    "guidance_mark": "20261215T190318.751609721Z-967971-0.md"
  },
  "target": "https://github.com/owner/name/pull/412",
  "owner": "the maintainer",
  "question": "Merge now?",
  "paused_at": "2026-12-15T19:03:20Z"
}
```

`paused_at` is for display: `recipe waiting` shows the pause's age from it. It
decides nothing. When the limit stops the read that gives an `answer` its
missing comment mark, the same time is also copied to `after`, and `recipe
resume` compares each comment's creation time with that value. A given or
successfully read mark stays (see
[A spent GitHub allowance](#a-spent-github-allowance)).

A record is read only when it is a regular file owned by this user, not a
symlink, readable and writable by no one else, at most 64 KiB, of version 1,
with kind `paused`, a valid run id, and no unknown field. Anything else is
refused with a reason.

### The answered-pause record

`<run folder>/answered.json`, private and written like the pause record,
keeps the answers of a run that pauses more than once. When `recipe resume`
finds the event of a pause, it adds one entry once the new attempt has started
(it is in `run.json`): `for`, the pause's name as above, and `value`, the
`await_result` it gives the resumed run. A start that fails adds nothing, and
an entry the same as one already there is not added again. When the entry
cannot be written, the attempt ends there, starts no step and leaves the pause
record, so the run can be resumed again.

A step called with `--answered` (the await-answer recipe passes it in every
resumed run) then does the following, in order:

1. It takes the entry whose `for` is its own and that this attempt has not
   used yet, prints its `value` and exits 0. The
   entry is marked used, so one answer is counted once in an attempt.
2. When the file has no entry for it, it accepts the `--answered` value only
   when that value's `for` is its own.
3. Otherwise it checks its event as usual, and pauses when it has not
   happened.

Without `--answered` the file is not read. `recipe run` removes it when the
run ends other than paused. A run whose process died adds no entry, because
no event was found.

## Exit 86

Exit 86 means "paused". Codes 75, 79 and 81 already have meanings. Every layer
passes 86 up as a pause, not a failure:

- `recipe await` exits 86 after writing the record.
- The step that ran it fails with 86. `recipe run` sees the record in its run
  folder, does not classify or retry the failure, starts no further step,
  closes `run.json` with outcome `paused`, removes its `procs/` record and
  exits 86. The table says `Status: ⏸ Paused`, and the final
  [log pointer](./recipe-run-correlation.md#final-statuses) has `status`
  `paused` and `exit_code` 86. The step itself is still listed as failed. The
  printed `Run ID:` is the run folder id, which `recipe resume`,
  `recipe waiting` and `recipe guide` take, and `run_folder_id` in the JSON
  and YAML results. Their `run_id` is the attempt's correlation id. `ended_at` is set to when this
  attempt stopped, so nothing reads the attempt as alive or as a process that died. A paused run has not
  ended, though: every reader that asks whether the run ended checks the
  outcome first. Cleanup treats a `paused` run as active and removes nothing
  it owns, and the `recipe guidance` listing gives an entry of a paused run
  no `run_ended`.
- The drive goal loop ends at once with end word `paused` and exit 86.

A step that ends in exit 79 or 75 keeps that code even when it left a record.

## amplihack recipe resume

```bash
amplihack recipe resume <RUN_ID | RECORD_PATH> [--json]
```

`RECORD_PATH` is the absolute path of an `await.json`. For a run with a
pause record, the command:

1. Claims the run: it takes an exclusive, non-blocking lock on
   `resume.lock` in the run folder and holds it until its process exits, so
   through every check below and the whole resumed attempt. When another
   `recipe resume` of the same run holds it, the command prints that the run
   is already being resumed, starts nothing and exits 1. It reads the record
   only after the claim, so a record a finished resume consumed is never
   acted on.
2. Reads the record with every check above and refuses a record whose
   `run_id` is not its folder's name.
3. Refuses while an attempt of the run is alive: `recovery/owner.lock` is
   held (a `recipe run` holds it until its process exits, so this covers a
   pausing attempt that has written `paused` and not yet exited), a live
   `procs/` record, or an unfinished `run.json` whose process still has its
   recorded start ticks. A lock that cannot be probed, or a `/proc` that
   cannot tell, counts as alive. Cleanup keeps everything a run owns while
   its `await.json` exists, whatever its `run.json` says.
4. Checks the event once. Not yet: prints that the run is still paused, exits
   86, leaves the record as it is and starts nothing.
5. Happened: starts the recorded
   recipe ([which file](#which-recipe-is-started)) through the normal
   `recipe run` path, in the recorded working folder and in the same run
   folder, so under the same run id. Once the new attempt is in `run.json`,
   the answer is added to the
   [answered-pause record](#the-answered-pause-record). The context is the saved context plus
   `await_result`, in the shape given under [Event kinds](#event-kinds). The
   recipe starts again from its first step; steps that completed in an earlier attempt run again (see
   [Steps run again on resume](#steps-run-again-on-resume)). A drive's goal
   loop continues from its state folder.

The run folder is pinned inside the `resume` process only. No environment
variable or context key can pin it, so nothing else can start a run in
another run's folder.

The pause record and saved context are removed once the new attempt is in
`run.json`, before any step can pause again. If the resumed attempt pauses
again, a new record is written.

Stored context never grants merge authority. Keys the runner writes for
itself (`autodrive_*`, `AMPLIHACK_*`, removed keys) and `no_merge` are left
out, and a resumed drive recipe is always started with `no_merge=true`. A dry
run stays a dry run.

So a drive started with merging on that pauses even once cannot merge after
it resumes. Its `ready` end becomes the merge-ready hand-off (`close-run
handoff`), and the merge and merge-cleanup stage is not reached in that run.
To merge, the operator starts a new drive with merging on for the same pull
request once the resumed run has handed off. `recipe resume` has no flag that
grants merge authority again (see [Known limits](#known-limits)).

### Which recipe is started

A run started by recipe name resumes by name, so it follows an upgrade of the
installed bundle. A run started from a recipe file resumes from that file,
wherever it is: `recipe run` saves the path as `resume-recipe` in the run
folder. It also saves the path when the name given is not the recipe's own
`name:`, because that name would not be found again.

When the saved file no longer exists, `recipe resume` names it, exits 1 and
starts nothing. It never runs another recipe of the same name instead. The run
stays as it was, so it can be resumed once the file is back. An edited file is
not detected: the run starts from the file as it is now.

A step that gave `recipe await --recipe` another recipe than the run's own
resumes that one, and the saved file is not used.

### A run whose process died

A run whose process was killed mid-step (out of memory, `SIGKILL`, a reboot)
never paused, so it has no `await.json`. `recipe resume <RUN_ID>` starts it
again too, when all of these hold:

- `run.json` names the run and has no end time. A run that ended, whatever
  its outcome, is refused: there is nothing to resume.
- No attempt of the run is alive (step 3 above). A process that has exited
  and is not yet reaped counts as dead.
- The run folder still holds `resume-context.json`, which `recipe run` writes
  when it starts and removes only when the run ends without a pause. It must
  be a private regular file of this user.

No event is checked; the claim of step 1 is still taken first. The recipe is
the one the run was started with ([which file](#which-recipe-is-started)), in
the working folder `run.json` records, in the same run folder and under the
same run id. The dead attempt leaves its runtime folder behind, with its
context file in it, or the `context.json.tmp` of a write the kill cut short. The
new attempt uses that folder again and removes both first; a `context` that is a symlink or not a folder of this user
is refused. The context is the saved inputs plus `await_result`, whose `kind`
is `process-died` and whose `result` is
`{"kind":"process-died","pid","started_at"}`, with the same rules as above: no
stored key grants merge authority, and a drive is started with `no_merge=true`. The recipe starts again from its first step, as
above.

A supervisor that sees a run end without a record can therefore always call
`amplihack recipe resume <RUN_ID>`: it resumes a paused run once its event
has happened, resumes a dead run at once, and refuses a live or ended one.
Several wakers, or a notifier that delivers more than once, may all call it:
the claim lets exactly one of them start the run, and the rest exit 1.

With `--json` the event check is printed as one object:
`{"event":"not-yet",...,"exit":86}`,
`{"event":"occurred","run_id","kind","result","recipe"}`, or, for a run
whose process died, `{"event":"process-died","run_id","result","recipe"}`.

| Exit | Meaning |
| --- | --- |
| `0` | The resumed run finished |
| `86` | The event has not happened, or the resumed run paused again |
| `1` | The record or run was refused, another `recipe resume` of the run holds its claim, the check failed, or the resumed run failed |
| other | The resumed run's own exit code |

To run the resumed attempt in the background, start `recipe resume` in a
detached tmux session the way any long command is started.

## amplihack recipe close-run

```bash
amplihack recipe close-run <RUN_ID> --outcome merged|closed|handoff
  [--pr URL | --pr NUMBER --repo OWNER/REPO] [--json]
```

The merge-cleanup stage of a drive. The goal loop calls it from inside the
run; an operator can call it for a paused or ended run.

- `merged` and `closed` remove what the run owns, from the run's
  `owned-paths`: each worktree that names a branch, then that local branch.
  The remote head branch is deleted only when `--pr` is given and `gh`
  verifies that pull request is in that state, from this repository, with that
  head branch. A worktree with uncommitted changes, or with commits on no
  remote that are not the verified pull request head, is kept, and the reason
  recorded. Untracked session files under `.claude/runtime/` do not count as
  changes when they are the only ones.
- `handoff` removes nothing.

Every outcome appends one entry with a `closed` object (`outcome`,
`closed_at`, `repo`, `pr`) to `cleanup-record.json` in the run folder, and
removes the pause record. When the calling run then ends, `recipe run` keeps
the recorded outcome in `run.json` (`merged`, `closed` or `handoff`). For a
run with no live attempt, `close-run` closes `run.json` itself. Another live
attempt of the run is refused.

Merge itself stays under the drive's merge authority (`no_merge`, the
captured authorisation). `close-run` never merges.

## How the drive recipes use it

`auto-drive-to-merge` and `auto-drive-light` run the goal loop
(`autodrive_goal_loop.sh`). Its pause helper, `autodrive_goal_pause.sh`, maps
each end of the loop:

| Goal-loop end | What happens | Exit |
| --- | --- | --- |
| `merged`, `closed` | `close-run` with that outcome: worktree, branch and run record closed | the loop's own |
| `ready` with merging off or no merge action | `close-run handoff`: the merge-ready hand-off, nothing removed | the loop's own |
| `handoff`, `failed`, `usage_limit` | A `question` pause for the named owner, with the turn's decision or question | 86 |
| `refused` (79) | A `question` record is written; the code is kept | 79 |
| `stopped` by the agent's `stop` action (exit 0) | A `question` pause for the named owner, as for `handoff` | 86 |
| `stopped` by a signal (exit 129, 130 or 143), `orphaned` (75) | No record is written: a run stopped by a signal is not listed by `recipe waiting`, and an orphaned run resumes by the dead-run path | the loop's own |
| A `wait-owner` turn | A `question` pause instead of the blocking guidance wait | 86 |
| `paused` (a step returned 86) | Passed up | 86 |
| `merged`, `closed` or the hand-off, when `close-run` fails | `close_failed` is recorded and a `question` pause is written for the operator (see below) | 86, else non-zero |
| An open-PR end whose question has an answer already | A `question` pause all the same (`--pause-if-answered`); `paused.answered` is `true`, and `recipe resume` starts the run again at once with the answer | 86 |
| A pull request the build stage reads already merged (`merged_before_run`), as on a resume after the owner merged it by hand | The loop is skipped, and the recipe's own step runs `close-run merged` with the build stage's `pr_url` | 0, or close-run's exit |
| A resumed run whose `await_result` says its pull request is closed and unmerged (`pr_end` is `closed`), as after the owner closed it by hand | The recipe's first steps (`autodrive-pr-entry` and `autodrive-close-closed`, or `light-pr-entry` and `light-close-closed`) run `close-run closed`, and every later agent, build and goal-loop step is skipped, so no second pull request is opened | 1 (a closed pull request is not a completed drive), or close-run's exit |
| An open-PR end of a drive whose run folder cannot pause | `pause_failed` is recorded, with `exit: null` and the reason; no pause record exists | the loop's own, or 1 for 0 |
| An open-PR end whose `recipe await` fails | `pause_failed` is recorded; no pause record exists | the loop's own, or 1 for 0 |

The pull request a pause or `close-run` names (`target`, `pr_end`, `--pr`) is
the ending turn's reading's. When that turn has none (the first final reading
of a new loop process has no turn folder), it is the last reading in the state
folder that names one.

### When an open-PR end does not pause

An end that leaves the pull request open and does not pause is not a
success, and `loop-end.json` says why:

- `recipe await` failed (it could not write the pause record, say). The loop
  adds `pause_failed`: `{"end": "handoff", "exit": 3, "stderr_tail": "..."}`,
  where `stderr_tail` is the last 300 bytes of its standard error.
  `recipe waiting` lists nothing for the run, because no record exists.
- The goal is the drive goal, but its run folder cannot pause (no
  `resume-context.json`, because `recipe run` could not save the inputs, say).
  `recipe await` is not run. The loop adds `pause_failed` with `exit: null`
  and the reason in `stderr_tail`.
- `recipe await` exited 0 on an answer that was already there. The loop
  passes `--pause-if-answered`, so only an `amplihack` that does not pause on
  it gets here. The loop adds `guidance_waiting`:
  `{"end", "owner", "question", "result"}`, where `result` is the answer.

In each case the end word stays, the run ends with the loop's own code (1 in
place of 0), and the report's `stop_reason` is `pause_failed` or
`guidance_waiting`, with a note. A `close_failed` end that cannot pause also
gets `pause_failed`; its `stop_reason` stays `close_failed`. When this
evidence (or `paused`, `closed` or `close_failed`) cannot be written to
`loop-end.json`, the loop says so on standard error, naming the key and the
evidence it would have held.

An answer that came after the loop's last reading no longer ends the run: the
end pauses as usual, and `recipe resume` finds the answer at once and starts
the same run again with it, so the run keeps its context.

### When close-run fails

A `merged`, `closed` or hand-off end has not been reached until `close-run`
has closed the run. When `close-run` exits non-zero:

- The loop adds `close_failed` to `loop-end.json`:
  `{"outcome": "merged", "exit": 1, "stderr_tail": "..."}`. `stderr_tail` is
  the last 300 bytes of its standard error, which hold the reason. There is
  no `closed` entry.
- The report's `stop_reason` is `close_failed`, not `completed`, so
  `recipe run` does not report the run as a success.
- The run pauses on a `question` for the operator, naming the outcome and the
  command that closes the run once the cause is fixed
  (`amplihack recipe close-run <RUN_ID> --outcome <outcome>`). The run exits
  86 and `run.json` records `paused`. Running `close-run` by hand removes the
  pause record and closes `run.json` with the outcome.
- Where the run cannot pause (the conditions below), or `recipe await` fails,
  the loop ends with its own non-zero code, or 1 in place of 0, and adds
  `pause_failed`. An answer already there pauses all the same, as above.

`close-run` may have removed some of what the run owns before it failed: its
standard error says what. The run record stays open, and any worktree or
branch it did not reach is still there.

The pause applies when the run can be resumed: the goal is the drive goal,
`AMPLIHACK_RUN_DIR` is a private folder whose `run.json` names the recipe, and
`resume-context.json` is in it. For the drive goal, an end that cannot pause
is recorded as `pause_failed` and never ends 0. A goal loop with no run
folder at all (a bare call, a test of the loop) closes nothing. The
`default-workflow` build loop shares the driver and keeps its own ends.

In `auto-drive-light`, a fault in `light-eligibility` after the pull request is
known pauses on a `question` for the operator instead of failing the step.

### A step that fails before the goal loop ends

The recipe runner starts no step after a failed one, so a drive recipe cannot
route the failure of one of its own steps. `recipe run` does it instead, once
the last attempt of a top-level drive (`auto-drive-to-merge` or
`auto-drive-light`) has ended:

- The run failed, did not pause, and the goal loop left no end of its own in
  the run's state folder. An end of the goal loop is routed by the table
  above.
- The run names a pull request. `recipe run` looks, in order, at the
  operator's `pr_url` or `pr_number`, the `pr.json` of a build in the run
  folder (`build-goal/build.*/pr.json`), the `build_result`, `light_pr_url`
  and `build_preflight` outputs, and the goal loop's last reading.
- `gh pr view` does not report that pull request `MERGED` or `CLOSED`. A
  state that cannot be read counts as open.

Then the run pauses on a `question` for the operator. The question names the
failed step, the pull request and the start of the failure. The run exits 86,
and `run.json` records `paused`. When a step ended in exit 79 or 75, the record
is written and the code is kept. A dry run never pauses this way.

The failure keeps its classification. The run-level failure-class marker is
still written to standard error, and a failure classified as a usage limit
still finishes the recovery admission as `usage_limit`, as an unpaused one
would. The question goes to a person all the same: the pull request is open,
and a usage limit that outlasted the step's own usage-limit wait is not something
the run can settle by itself. Any other failed-drive pause leaves the
admission open, like a pause from `recipe await`.

`recipe resume` starts the same run again once the operator has answered.
The drive starts from its first step, so the steps that completed before the
failure run again, and then the failed step. This covers, for example,
`autodrive-build.yaml#step-03-resolve-pr` and
`auto-drive-light.yaml#light-resolve-pr`.

### Steps run again on resume

A resumed run starts from its first step. An earlier await-answer step runs
again too, but it does not pause again: it returns the answer recorded for it
in the [answered-pause record](#the-answered-pause-record), even when its event
could no longer be seen (an answer file since removed, say). So a recipe with
two pauses finishes once each event has happened.

The recipe runner's durable recovery carries completed steps into a new
attempt only when the recipe declares a version 1 `recovery` policy, the step
asks to reuse its result, and every context key the step uses is in the
policy's `persist.context`. The drive recipes (`auto-drive-to-merge`,
`auto-drive-light`) declare no `recovery` policy, so none of their own steps is
replayed. This holds for every pause: one from `recipe await`, a failed-drive
pause for any failure (a usage limit included), and a process that died. The
added `await_result` key would also be outside any persisted context. A
resumed run's first lines on standard error include `recipe recovery: fresh`
for the drive itself, and every drive step runs again.

Child recipes are a separate case. `recipe resume` launches without
`--fresh`, and a child recipe that declares its own policy is judged by that
policy, as [Recipe recovery](recipe-recovery.md) describes. The build stage
reaches `default-workflow`, `workflow-prep` and `workflow-design`, which all
declare one. When such a child runs again in a resumed drive, it may restore
those of its completed steps that its policy allows to be reused, and run the
rest. Whether it does depends on that child's policy and saved state, not on
the pause. The tests of this repository do not yet pin which child steps a
resumed drive restores (issue #3944).

The drive recipes are written for this. With `pr_url` or `pr_number` in the
saved context, the build stage adopts that pull request and its branch
instead of opening another, and the goal loop reads its state folder. A
recipe of your own that pauses must make the steps before its pause safe to
run twice, or put them after it. The usage-limit classification that a
failed-drive pause keeps affects only the admission record and the
failure-class marker. It does not make the resume replay steps. The tests of
this repository pin the `usage_limit` admission of that pause but do not yet
run a resume after it (issue #3944).

## Known limits

- A drive that fails before it names any pull request ends as a failure. No
  pull request is left open by it.
- The turn agent of a drive has no `await` action of its own. It pauses through
  `wait-owner` or an end. `pr-merge`, `check` and `answer` pauses come from a
  recipe step or a direct `recipe await` call. The shared turn-agent `await`
  action promised in the design comment on #3931 is left to a follow-up.
- A hand-off that waits on another pull request does not pause on
  `pr-merge` by itself; it pauses on a `question` for the operator. Routing it
  to a `pr-merge` pause is left to the same follow-up.
- `wait-checks`, the CI wait inside a turn, is unchanged. It is not a run end.
- `recipe resume` has no `--detach` flag.
- Two await-answer steps with the same kind and the same `resume_step`, or
  with no `resume_step` and the same kind and parameters, are one pause by
  name. Recorded answers go to them in the
  order the steps run, one each. The second step has no event of its own,
  though: an `answer` file that satisfied the first also satisfies it when it
  is checked. An answer the same as one already recorded for that name is
  not recorded again. Give each step its own `resume_step` and its own event.
- A resumed drive never merges, so issue #3931 outcome 2 (merge, then
  cleanup, as the last stage with merging on) is not met for a drive that
  has paused. `recipe resume` always passes `no_merge=true` and has no flag
  that grants merge authority again, so such a drive ends at the merge-ready
  hand-off. Merging then takes a new drive with merging on for the same pull
  request.
  This needs a maintainer decision, which is not yet recorded. The way to
  build it, if the decision is to build it, is to have the pause record name
  the captured invocation record (`invocation.json` and its
  `policy_provenance` hash) rather than any context, and to grant merge on
  resume only when that record is intact, says `no_merge: false`, and was
  captured for this run id. Stored context must never carry merge authority.

## Related

- [Recipe CLI Reference](./recipe-cli-reference.md)
- [Auto-drive Goal Loop](./autodrive-goal-loop.md)
- [Auto Drive To Merge Reference](./auto-drive-to-merge.md)
- [Auto-Drive-Light Recipe](./auto-drive-light.md)
- [User Configuration](./user-config.md)
