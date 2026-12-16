### Paused and killed recipe runs resume as documented ([#3951](https://github.com/rysweet/amplihack-rs/issues/3951))

#### Fixed

- `recipe resume` starts a run again after `SIGKILL`. The context file the
  dead attempt left in its runtime folder no longer fails the new attempt.
- Each await-answer step waits for its own event. A recipe with two pauses
  finishes once each event has happened, and one answer is counted once. The
  answers are kept in `answered.json` in the run folder until the run ends.
- A run started from a recipe file resumes from that file. When the file is
  gone, `recipe resume` names it, exits 1 and starts nothing.

#### Changed

- A run that exits 86 reads as paused: the table says `Paused`, and the final
  log pointer has `status` `paused` and `exit_code` 86.
- The printed `Run ID:` and `run_id` in the JSON and YAML results are the run
  folder id, which `recipe resume`, `recipe waiting` and `recipe guide` take.
  The attempt's correlation id, which `recipe stop` takes, is
  `log_pointer.run_id`. A script that read `run_id` to match log lines must
  read `log_pointer.run_id`.

See [docs/reference/await-answer.md](../docs/reference/await-answer.md).

Fixes [#3951](https://github.com/rysweet/amplihack-rs/issues/3951).
