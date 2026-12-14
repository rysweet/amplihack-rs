### Start no `claude` for a login whose sign-in has ended

#### Fixed

- `profile usage` and the rotator's sign-in-end read no longer start a
  `claude` for a login whose refresh token is past its recorded
  `refreshTokenExpiresAt` while its access token is expired or within
  `REFRESH_MARGIN_SECS` of expiry. Such a `claude` tried a refresh of its
  own, failed, and emptied the login file. The row is now
  `not signed in (sign-in ended)`, and the login file is left as it was.
  A login whose access token has longer to run reads as before in every
  mode.
- A refresh the token server rejects with 400 or 401 is final, with no
  `claude` fallback, unless the login file holds a different access token
  by then (another writer renewed it while the request was out). In that
  case the newer token is read.
- A refresh token past its recorded time limit is never sent. A direct read
  whose access token is still valid but inside the refresh margin uses it as
  it is.
- A refresh records `refreshTokenExpiresAt` from the answer's
  `refresh_token_expires_in`. When the answer replaces the refresh token
  without a lifetime, the old limit is removed rather than kept against the
  new token.

Fixes [#3854](https://github.com/rysweet/amplihack-rs/issues/3854).
