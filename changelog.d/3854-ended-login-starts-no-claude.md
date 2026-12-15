### Start no `claude` for a login whose sign-in has ended

#### Fixed

- `profile usage`, the rotator's sign-in-end read, its accepted-call and
  model calls, and the `--spend` probe no longer start a `claude` for a
  login whose refresh token is past its
  recorded `refreshTokenExpiresAt`, whatever time its access token has left.
  Such a `claude` tried a refresh of its own once its access token was due,
  failed, and emptied the login file. In every mode the row comes from the
  direct read instead, and the login file is left as it was.
  - When the access token has expired, or the usage endpoint refused it with
    401, the row is `not signed in (sign-in ended)`.
  - When the access token has not expired, usage is read with it. A read
    that fails gives the direct read's own error, not `not_logged_in`.
- A refresh the token server rejects with 400 or 401 is final, with no
  `claude` fallback, when the access token has expired or the usage endpoint
  refused it. When the access token has not expired (it was only inside the
  refresh margin), usage is read with it instead: a 401 for that token makes
  the rejection final, and any other failure is an error row with no
  `claude` fallback. When the login file holds a different access token by
  the time the rejection arrives (another writer renewed it while the
  request was out), the newer token is read.
- The usage read never sends a refresh token past its recorded time limit,
  whether the access token is inside the refresh margin or the usage
  endpoint answered 401.
- A refresh records `refreshTokenExpiresAt` from the answer's
  `refresh_token_expires_in`. When the answer replaces the refresh token
  without a lifetime, the old limit is removed rather than kept against the
  new token.

Fixes [#3854](https://github.com/rysweet/amplihack-rs/issues/3854).
