### No default time limit on the recipe runner or an auto-mode turn

#### Changed

- `amplihack recipe run` no longer stops the recipe runner after six hours
  by default. With `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` unset, the run
  ends when the runner exits, on `amplihack recipe stop` or on a signal
  ([#2022](https://github.com/rysweet/amplihack-rs/issues/2022)).
- A positive whole number of seconds in
  `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` still sets a limit, and a run that
  reaches it fails with the same `recipe-runner-rs timed out after` message
  as before.
- `0` or an empty value sets no limit. A value that is not a whole number of
  seconds (for example `6h` or `1.5`) is an error naming the variable, and
  the run does not start.
- Auto mode (`amplihack <cli> --auto`) no longer kills an agent turn after a
  fixed 30 minutes. A turn ends when the agent exits; `--max-turns` bounds
  the session and a signal stops it.
- Other agent-call limits were checked and stay. The wait for a login with
  room after a usage limit (relaunch and limit resume) keeps its fixed
  seven-day bound (`rotator_status::MAX_WAIT`), which has no setting; it
  covers an idle wait, not active work. The Copilot `DEFAULT_CLI_TIMEOUT` is
  an idle window (no output for 300 seconds), not total elapsed time.
