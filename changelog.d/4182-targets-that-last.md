### The rotator prefers logins whose session lasts

Fixes [#4182](https://github.com/rysweet/amplihack-rs/issues/4182).

#### Fixed

- On a due swap, `profile rotate` ranks a login whose session would reach
  `--session-at` at the measured rate of use after those that last. Within each
  group the login whose all-models week renews soonest still goes first. When no
  login lasts, or no rate is known, the order is unchanged.
- When the live login is at or above `--session-at` and the chosen target proves
  to have no room, the rotator reads the next candidate in the same cycle.
  Before, it stayed on the live login until the next cycle.
