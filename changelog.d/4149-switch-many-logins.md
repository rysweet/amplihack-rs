### `profile switch` works on a host with many logins

#### Fixed

- `amplihack profile switch <name>` is no longer refused with `identity read
  budget used up` when the host has many stored logins. The 30-second identity
  read allowance does not apply to it, with or without a record for `<name>`.
  Each read keeps its 5-second timeout, and the switch can take longer. The
  rotator's optional swaps keep the allowance
  ([#4149](https://github.com/rysweet/amplihack-rs/issues/4149)).
