### The recipe runner has no default time limit

#### Changed

- `amplihack recipe run` no longer stops the recipe runner after six hours
  by default. With `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` unset, the run
  ends when the runner exits, on `amplihack recipe stop` or on a signal
  ([#2022](https://github.com/rysweet/amplihack-rs/issues/2022)).
- A positive whole number of seconds in
  `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` still sets a limit, and a run that
  reaches it fails with the same `recipe-runner-rs timed out after` message
  as before.
- `0`, an empty value, or a value that is not a whole number of seconds sets
  no limit. A value that is not a whole number also prints one warning.
