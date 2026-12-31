### The rotator checks the shared live logins once more before it swaps

Fixes [#4185](https://github.com/rysweet/amplihack-rs/issues/4185).

#### Fixed

- With `--shared-live-dir` set, `profile rotate` lists the other rotators'
  records once more under the rotate lock, directly before a swap. If the
  target has become live elsewhere since the previous listing, the rotator
  prefers another eligible login with room confirmed in the same cycle.
  If none qualifies, the rotator stays on the current login for an upgrade
  and keeps the original target for any other move. The check adds no
  usage read.
