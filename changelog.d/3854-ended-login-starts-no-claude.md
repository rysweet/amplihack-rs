### Start no `claude` for a login whose sign-in has ended

#### Fixed

- `profile usage` and the rotator's sign-in-end read no longer start a
  `claude` for a login whose refresh token is past its recorded
  `refreshTokenExpiresAt` while `claude` would have to refresh it. Such a
  `claude` tried a refresh of its own, failed, and emptied the login file.
  - When the access token has expired, the row is
    `not signed in (sign-in ended)`.
  - When the access token is within the 60-second refresh margin of its
    expiry, or the usage endpoint refused it with 401, the row is a direct
    error: the direct read's own failure, or `sign-in ending` when no direct
    read ran. The access token may still work, so the row is not
    `not_logged_in`.
  - In every case the login file is left as it was.
- An access token with longer to run reads as before in every mode, since
  neither the direct read nor `claude` refreshes it. A login whose access
  token has not expired is never reported as not signed in.
- A refresh the token server rejects with 400 or 401 is final, with no
  `claude` fallback, when the access token has expired or the usage endpoint
  refused it. When the access token has not expired (it was only inside the
  refresh margin), usage is read with it instead. When the login file holds
  a different access token by the time the rejection arrives (another
  writer renewed it while the request was out), the newer token is read.
- A refresh token past its recorded time limit is never sent, whether the
  access token is inside the refresh margin or the usage endpoint answered
  401.
- A refresh records `refreshTokenExpiresAt` from the answer's
  `refresh_token_expires_in`. When the answer replaces the refresh token
  without a lifetime, the old limit is removed rather than kept against the
  new token.

Fixes [#3854](https://github.com/rysweet/amplihack-rs/issues/3854).
