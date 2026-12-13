### `profile usage` reads an excluded login's usage with its stored token

#### Changed

- `profile usage` now shows the session and week figures of a profile in
  the auto-switch `exclude` list. It reads them with the access token
  stored for the login, by one usage request, and makes no token refresh,
  no identity request, no spend probe and no `claude` start. The row keeps
  the state `excluded`. When the stored token has expired or there is none,
  nothing is requested and the row shows `excluded (<cause>; not
  refreshed)`; the JSON outputs carry the cause in a new `not_refreshed`
  key. A failed read shows `excluded (direct read: <reason>)`.
- Naming an excluded profile is no longer refused: the row is read in the
  same way and the exit status is `0`.
- The rotator, the capacity writers and auto-switch candidate selection
  still never read or count an excluded login, and nothing read for one is
  recorded. An unreadable `.auto-switch` still leaves every row
  `excluded (not probed)` with nothing read
  ([#3813](https://github.com/rysweet/amplihack-rs/issues/3813)).
