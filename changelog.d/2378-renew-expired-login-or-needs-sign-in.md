### Renew an expired login before its identity read, and report a login that cannot be renewed as needing sign-in

#### Fixed

- In a rotate cycle, a stored login whose access token is at or past its
  `expiresAt` is refreshed once before its identity is read. The refresh is
  the one the usage read uses, under the login's `.oauth_refresh.lock` and
  within the same identity budget, and the identity is then read once. A
  refresh that succeeds is not charged to the identity budget, and one that
  fails is charged at most one identity read's time limit, so a slow or
  failing token server cannot leave the unexpired logins unread. A later
  snapshot in the same cycle sends no second refresh. `profile switch`
  takes the same locked prelude, so it renews an expired candidate login
  the same way, and alerts on one that needs sign-in, before it decides
  whether to move. A `--dry-run` cycle refreshes nothing, and a local-only
  login is not refreshed.
- A login whose refresh the token server rejects, which includes a login
  past its time limit, a login with an expired access token and no refresh
  token, and a login with no access token are skipped as `needs sign-in`.
  They are not counted as unknown and do not hold a move onto overflow. The
  candidates part of the no-target and no-capacity lines gives their number
  as `N needs sign-in`, apart from the unknown, failed and not read counts.
- Each such login gets one alert per cycle, which gives the profile, the
  check that failed with its reason and the `expiresAt` the login's own
  record shows, in UTC, or `none recorded`. A refresh the server rejected
  now reads `refresh rejected (http 400)` or `refresh rejected (http 401)`,
  here and in `profile usage`, in place of `refresh rejected`. No token and
  nothing of the server's answer but its status is printed. A login with
  no access token keeps its single alert when the token goes missing. A
  login the server rejected is tried once in each cycle.
- A refresh of an expired access token with no refresh token on file ends
  as `no refresh token`, and no request is sent. Every expiry check
  compares epoch milliseconds, which are UTC, on both sides
  ([#2378](https://github.com/rysweet/amplihack-rs/issues/2378)).
