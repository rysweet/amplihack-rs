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
holds what was found. Otherwise the step exits 86 and the run pauses.

```yaml
- id: "wait-for-dependency"
  type: "recipe"
  recipe: "await-answer"
  context:
    event_kind: "pr-merge"
    event_params: '{"repo":"owner/name","pr":412}'
    owner: "the maintainer"
```

## Event kinds

Each check runs once per call. A check that cannot run (a bad parameter, `gh`
failing) is an error, never "not yet".

| Kind | Parameters | Happened when | `await_result` |
| --- | --- | --- | --- |
| `question` | `question`, `owner`, `target` (all optional) | A guidance entry newer than the recorded guidance mark is in the run's guidance folder or, when `target` is a pull request URL, that pull request's guidance folder | `{"kind":"question","entry":<name>}` |
| `answer` | `path` (absolute) | The file exists, is a regular file owned by this user and is not a symlink. A symlink, another user's file or a non-regular file is refused. | `{"kind":"answer","path","text"}`, text capped at 16 KiB |
| `answer` | `comment_on` (pull request URL), `after` (comment id or RFC 3339 time, optional) | A comment on that pull request has an id above `after`, or was created after it. With no `after`, any comment counts. | `{"kind":"answer","comment_id","author","url","text"}` |
| `pr-merge` | `repo` (`owner/name`), `pr` (number) | `gh pr view` reports `MERGED` or `CLOSED` | `{"kind":"pr-merge","outcome":"merged"\|"closed","repo","pr"}` |
| `check` | `repo`, `ref` (branch or SHA), `name` (optional) | Every check run on the ref (or every run with that name) has status `completed`, and there is at least one | `{"kind":"check","ref","checks":[{"name","conclusion"}]}` |

A `question` answered by guidance is the usual pause of a drive. The answer is
written with `amplihack recipe guide <run_id | PR URL>`, and the resumed run
reads it as any guidance entry.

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
  [--autodrive-state-dir PATH] [--guidance-mark ENTRY]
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

It checks the event once. When the event has happened, it prints
`{"event":"occurred","result":...}` and exits 0. Otherwise it writes the
pause record, prints `{"event":"paused","kind","run_id","record","exit":86}`
and exits 86. A run folder that is missing or relative, an unknown kind, or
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

`paused_at` is for display. Nothing compares it with the clock.

A record is read only when it is a regular file owned by this user, not a
symlink, readable and writable by no one else, at most 64 KiB, of version 1,
with kind `paused`, a valid run id, and no unknown field. Anything else is
refused with a reason.

## Exit 86

Exit 86 means "paused". Codes 75, 79 and 81 already have meanings. Every layer
passes 86 up as a pause, not a failure:

- `recipe await` exits 86 after writing the record.
- The step that ran it fails with 86. `recipe run` sees the record in its run
  folder, does not classify or retry the failure, starts no further step,
  closes `run.json` with outcome `paused` and no end time, removes its
  `procs/` record and exits 86.
- The drive goal loop ends at once with end word `paused` and exit 86.

A step that ends in exit 79 or 75 keeps that code even when it left a record.

## amplihack recipe resume

```bash
amplihack recipe resume <RUN_ID | RECORD_PATH> [--json]
```

`RECORD_PATH` is the absolute path of an `await.json`. The command:

1. Reads the record with every check above and refuses a record whose
   `run_id` is not its folder's name.
2. Refuses while an attempt of the run is alive: a live `procs/` record, or an
   unfinished `run.json` whose process still has its recorded start ticks.
3. Checks the event once. Not yet: prints that the run is still paused, exits
   86, leaves the record as it is and starts nothing.
4. Happened: starts the recorded recipe through the normal `recipe run` path,
   in the recorded working folder and in the same run folder, so under the
   same run id. The context is the saved context plus
   `await_result=<result>`. The run's completed steps replay through durable
   recovery, and a drive's goal loop continues from its state folder.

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

With `--json` the event check is printed as one object:
`{"event":"not-yet",...,"exit":86}` or
`{"event":"occurred","run_id","kind","result","recipe"}`.

| Exit | Meaning |
| --- | --- |
| `0` | The resumed run finished |
| `86` | The event has not happened, or the resumed run paused again |
| `1` | The record or run was refused, the check failed, or the resumed run failed |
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
| `handoff`, `stopped`, `failed`, `usage_limit` | A `question` pause for the named owner, with the turn's decision or question | 86 |
| `refused` (79), `orphaned` (75) | A `question` record is written; the code is kept | 79 or 75 |
| A `wait-owner` turn | A `question` pause instead of the blocking guidance wait | 86 |
| `paused` (a step returned 86) | Passed up | 86 |
| `merged`, `closed` or the hand-off, when `close-run` fails | `close_failed` is recorded and a `question` pause is written for the operator (see below) | 86, else non-zero |
| An open-PR end whose `recipe await` fails | `pause_failed` is recorded; no pause record exists | the loop's own, or 1 for 0 |
| An open-PR end whose question has an answer already | `guidance_waiting` is recorded with the answer; no pause record exists | the loop's own, or 1 for 0 |

### When an open-PR end does not pause

An end that leaves the pull request open and does not pause is not a
success, and `loop-end.json` says why:

- `recipe await` failed (it could not write the pause record, say). The loop
  adds `pause_failed`: `{"end": "handoff", "exit": 3, "stderr_tail": "..."}`,
  where `stderr_tail` is the last 300 bytes of its standard error.
  `recipe waiting` lists nothing for the run, because no record exists.
- An answer came after the loop's last reading, so `recipe await` found the
  event had already happened, and no turn has read the answer. The loop adds
  `guidance_waiting`: `{"end", "owner", "question", "result"}`, where `result`
  is the answer `recipe await` returned. No pause record is written, so
  `recipe resume` does not apply: the operator reads the answer there and
  starts a new drive for the pull request.

In both cases the end word stays, the run ends with the loop's own code (1 in
place of 0), and the report's `stop_reason` is `pause_failed` or
`guidance_waiting`, with a note. A `close_failed` end that cannot pause also
gets `pause_failed`; its `stop_reason` stays `close_failed`.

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
- Where the run cannot pause (the conditions below), or `recipe await` fails
  or already has an answer, the loop ends with its own non-zero code, or 1 in
  place of 0. A failed `recipe await` also adds `pause_failed`.

`close-run` may have removed some of what the run owns before it failed: its
standard error says what. The run record stays open, and any worktree or
branch it did not reach is still there.

The pause applies when the run can be resumed: the goal is the drive goal,
`AMPLIHACK_RUN_DIR` is a private folder whose `run.json` names the recipe, and
`resume-context.json` is in it. Otherwise the loop ends and waits as before,
so a bare call or a test of the loop keeps its old behaviour. The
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

`recipe resume` starts the same run again once the operator has answered.
Durable recovery replays the steps that completed and runs the failed step
again. This covers, for example, `autodrive-build.yaml#step-03-resolve-pr`
and `auto-drive-light.yaml#light-resolve-pr`.

## Known limits

- A drive that fails before it names any pull request ends as a failure. No
  pull request is left open by it.
- The turn agent of a drive has no `await` action of its own. It pauses through
  `wait-owner` or an end. `pr-merge`, `check` and `answer` pauses come from a
  recipe step or a direct `recipe await` call.
- `wait-checks`, the CI wait inside a turn, is unchanged. It is not a run end.
- `recipe resume` has no `--detach` flag.
- A resumed drive never merges. `recipe resume` always passes
  `no_merge=true` and has no flag that grants merge authority again, so a
  drive with merging on that pauses once ends at the merge-ready hand-off,
  not at merge and cleanup. Merging then takes a new drive with merging on.
  A resume flag gated on the captured invocation's authority is an open
  decision, left out of this change on purpose: stored context must never
  carry merge authority.

## Related

- [Recipe CLI Reference](./recipe-cli-reference.md)
- [Auto-drive Goal Loop](./autodrive-goal-loop.md)
- [Auto Drive To Merge Reference](./auto-drive-to-merge.md)
- [Auto-Drive-Light Recipe](./auto-drive-light.md)
- [User Configuration](./user-config.md)
