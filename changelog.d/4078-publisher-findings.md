### Publishing keeps mentions quiet and reports the creation failure

Part of [#4078](https://github.com/rysweet/amplihack-rs/issues/4078).

#### Fixed

- A backtick run with no closing run in an issue title no longer lets a later
  `@name` in the pull request body notify anyone.
- A created pull request number is reported without leading zeros.
- A failure to remove a temporary file no longer hides why `gh pr create`
  failed.
