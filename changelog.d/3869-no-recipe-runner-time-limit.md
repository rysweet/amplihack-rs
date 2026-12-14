### No time limit on any recipe run

#### Changed

- `amplihack recipe run` applies no time limit to the recipe runner. A run
  ends when the runner exits, on `amplihack recipe stop` or on a signal
  ([#3869](https://github.com/rysweet/amplihack-rs/issues/3869)).
- `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect from the release that
  contains this entry. The last release in which it set a limit is 1.2.378 or
  earlier. When it is set, `recipe run` prints one warning line on stderr at
  start and the run goes on.
- A malformed value, such as `6h` or `1.5`, no longer stops the run from
  starting.
