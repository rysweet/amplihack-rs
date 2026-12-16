### Paused and killed recipe runs resume as documented ([#3951](https://github.com/rysweet/amplihack-rs/issues/3951))

#### Fixed

- `recipe resume` starts a run again after `SIGKILL`. The context file the
  dead attempt left in its runtime folder no longer fails the new attempt.
- `recipe resume` starts a run again when the kill came while the context file
  was being written, and left `context.json.tmp`.
- Each await-answer step waits for its own event. A step with a `resume_step`
  is named by its kind and that step, so a question worded differently in a
  later attempt is still answered. A recipe with two pauses finishes once each
  event has happened, and one answer is counted once. The answers are kept in
  `answered.json` in the run folder until the run ends. An answer is recorded
  only once the resumed attempt has started, and only once.
- A run started from a recipe file resumes from that file. When the file is
  gone, `recipe resume` names it, exits 1 and starts nothing.

#### Changed

- A run that exits 86 reads as paused: the table says `Paused`, and the final
  log pointer has `status` `paused` and `exit_code` 86.
- The printed `Run ID:` is the run folder id, which `recipe resume`,
  `recipe waiting` and `recipe guide` take. The JSON and YAML results hold it
  in a new field, `run_folder_id`. Their `run_id` is unchanged: the attempt's
  correlation id, which `recipe stop` takes.

See [docs/reference/await-answer.md](../docs/reference/await-answer.md).

Fixes [#3951](https://github.com/rysweet/amplihack-rs/issues/3951).
