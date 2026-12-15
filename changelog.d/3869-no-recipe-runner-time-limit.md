### `amplihack recipe run` sets no time limit on a run or a step

#### Changed

- `amplihack recipe run` sets no time limit on a run or a step. A run ends
  when the runner exits, on `amplihack recipe stop` or on a signal
  ([#3869](https://github.com/rysweet/amplihack-rs/issues/3869)).
- The runner is started with `--timeout-action report`: a step's own
  `timeout:` prints one line when the step passes it, and nothing is killed.
  For an agent step run by Codex, the runner prints one notice when the step
  starts instead.
- `recipe run --detach` waits for the run to start until the run starts,
  fails to start, is stopped, or the pane's own process has gone, including
  on a host that keeps dead panes with `remain-on-exit`. The 15-second limit
  and `AMPLIHACK_TEST_DETACH_START_SECS` are gone.
- A run whose runner has exited is recorded by the runner's result, even
  when another process still holds the runner's output open. It is no longer
  recorded as failed after 5 seconds.
- `--step-timeout`, `AMPLIHACK_STEP_TIMEOUT` and `recipe.step_timeout` have
  no effect. When any is set, `recipe run` prints one warning line.
- `AMPLIHACK_RECIPE_RUNNER_TIMEOUT_SECS` has no effect since the release
  that contains #3869. When it is set, `recipe run` prints one warning line
  on stderr at start and the run goes on.
- A malformed value, such as `6h` or `1.5`, no longer stops the run from
  starting.
