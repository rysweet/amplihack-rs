### Recipe runs pause on an event and resume ([#3931](https://github.com/rysweet/amplihack-rs/issues/3931))

#### Added

- `amplihack recipe await` writes a pause record and exits 86, so a paused run
  leaves no process behind. `amplihack recipe resume` starts the same run
  again once its event has happened. A resumed drive always runs with
  `no_merge=true`, so a drive that pauses once ends at the merge-ready
  hand-off; merging then takes a new drive.
- `amplihack recipe close-run` is the merge-cleanup stage of a drive. It
  removes what the run owns after a merge or close, keeps any worktree with
  uncommitted or unpushed work, and records the outcome in `run.json`.

#### Changed

- A drive whose goal loop ends with its pull request open, or whose step fails
  while the pull request is open, pauses on a `question` for the operator.
- When `close-run` fails, the goal loop records `close_failed` in
  `loop-end.json`, the report's `stop_reason` is `close_failed`, and the run
  pauses for the operator (or ends non-zero) instead of ending as a success.
- An open-PR end that does not pause records why in `loop-end.json`:
  `pause_failed` when `recipe await` fails, `guidance_waiting` (with the
  answer) when an answer came that no turn read. The report's `stop_reason`
  names it, and the run does not end 0.

See [docs/reference/await-answer.md](../docs/reference/await-answer.md).

Fixes [#3931](https://github.com/rysweet/amplihack-rs/issues/3931).
