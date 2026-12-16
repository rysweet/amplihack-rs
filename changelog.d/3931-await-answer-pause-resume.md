### Recipe runs pause on an event and resume ([#3931](https://github.com/rysweet/amplihack-rs/issues/3931))

#### Added

- `amplihack recipe await` writes a pause record and exits 86, so a paused run
  leaves no process behind. `amplihack recipe resume` starts the same run
  again once its event has happened. A resumed drive always runs with
  `no_merge=true`, so a drive that pauses once ends at the merge-ready
  hand-off; merging then takes a new drive. `recipe resume` also starts again
  a run whose process died mid-step with no pause record, when its `run.json`
  is unfinished and it still holds `resume-context.json`.
- `recipe await --pause-if-answered` pauses even when the answer is already
  there, so `recipe resume` goes on at once.
- `amplihack recipe close-run` is the merge-cleanup stage of a drive. It
  removes what the run owns after a merge or close, keeps any worktree with
  uncommitted or unpushed work, and records the outcome in `run.json`.

#### Changed

- A drive whose goal loop ends with its pull request open, or whose step fails
  while the pull request is open, pauses on a `question` for the operator.
  Merging or closing that pull request by hand also wakes the run, and a
  resumed run whose pull request is closed and unmerged at entry (woken on
  that end, or read once with `gh pr view` for any other resume, a dead run's
  included) closes the run as `closed` before any agent step, so a resumed run
  opens no second pull request. The agent's `stop` action pauses too; only a signal stop writes no
  record.
- When `close-run` fails, the goal loop records `close_failed` in
  `loop-end.json`, the report's `stop_reason` is `close_failed`, and the run
  pauses for the operator (or ends non-zero) instead of ending as a success.
- An open-PR end whose answer is already there pauses all the same, so the
  run keeps its context. An open-PR end that does not pause records why in
  `loop-end.json`: `pause_failed` when `recipe await` fails or the drive's run
  folder cannot pause. The report's `stop_reason` names it, the run does not
  end 0, and a failed write of that evidence is said on standard error.
- An `answer` pause on a pull request comment with no `after` is marked at
  the newest comment when the run pauses, and takes an optional `author`. A
  malformed `after` is refused at pause time.
- `recipe resume` claims the run (an exclusive lock on `resume.lock` in the
  run folder) before it reads anything, and holds it through the resumed
  attempt, so two wakers resuming one run start it once; the other exits 1.
- A resumed run starts from its first step: durable recovery replays nothing
  from a paused or dead attempt. A drive that fails on a usage limit and then
  pauses keeps its usage-limit classification, and the `recipe guidance`
  listing no longer reports a paused run as ended.

See [docs/reference/await-answer.md](../docs/reference/await-answer.md).

Fixes [#3931](https://github.com/rysweet/amplihack-rs/issues/3931).
